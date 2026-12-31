//! Structured consolidation is validated in full before any Vault file changes.
use crate::*;
use aura_domain_common::{
    ContentHash, ContentHashAlgorithm, MemoryId, UtcTimestamp, WorkspacePath,
};
use std::sync::Arc;

struct PreparedScope {
    vault: Arc<Vault>,
    writes: Vec<MemoryWrite>,
}

pub fn validate_maintenance_output(output: &MemoryMaintenanceOutput) -> MemoryResult<()> {
    if !(1..=MEMORY_MAINTENANCE_OUTPUT_VERSION).contains(&output.schema_version)
        || output.candidates.len() > 20
        || output.events.len() > 20
    {
        return Err(MemoryError::Invalid("maintenance schema version or candidate bound"));
    }
    let wire =
        serde_json::to_string(output).map_err(|_| MemoryError::Invalid("maintenance contract"))?;
    if wire.len() > 512 * 1024 {
        return Err(MemoryError::Invalid("maintenance output exceeds 512 KiB"));
    }
    let mut ordinary = output.clone();
    for content in ordinary.candidates.iter_mut().filter_map(MemoryCandidate::content_mut) {
        if content.structured_evidence.take().is_some() && output.schema_version == 1 {
            return Err(MemoryError::Invalid(
                "structure proposals require maintenance schema version 2",
            ));
        }
    }
    // Optional structure is screened item by item before it can join the note.
    let ordinary = serde_json::to_string(&ordinary)
        .map_err(|_| MemoryError::Invalid("maintenance contract"))?;
    if let Some(kind) = aura_secret_scanner::detect_text(&ordinary) {
        return Err(MemoryError::Secret { kind });
    }
    for candidate in &output.candidates {
        if let Some(content) = candidate.content() {
            if content.body.is_empty()
                || content.body.len() > 64 * 1024
                || content.basis.trim().is_empty()
                || content.basis.len() > 2000
                || content.tags.len() > 32
            {
                return Err(MemoryError::Invalid("maintenance content or basis bound"));
            }
            let note = make_note(candidate.scope(), content, &WriteActor::default());
            crate::render(&note)?;
        } else if let MemoryCandidate::Ignore { basis, .. } = candidate
            && (basis.trim().is_empty() || basis.len() > 2000)
        {
            return Err(MemoryError::Invalid("ignore basis"));
        }
        if let MemoryCandidate::Update { expected_hash, .. }
        | MemoryCandidate::Supersede { expected_hash, .. }
        | MemoryCandidate::Conflict { expected_hash, .. } = candidate
        {
            ContentHash::new(ContentHashAlgorithm::Blake3, expected_hash.clone())
                .map_err(|_| MemoryError::Invalid("maintenance expected_hash"))?;
        }
    }
    for event in &output.events {
        if event.title.trim().is_empty()
            || event.title.chars().count() > 200
            || event.title.contains(['\r', '\n'])
            || event.summary.trim().is_empty()
            || event.summary.len() > 8000
            || event.basis.trim().is_empty()
            || event.basis.len() > 2000
        {
            return Err(MemoryError::Invalid("maintenance event or basis bound"));
        }
    }
    Ok(())
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum AppliedMemoryKind {
    Created,
    Updated,
    Superseded,
    Conflicted,
    Event,
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct AppliedMemoryItem {
    pub kind: AppliedMemoryKind,
    pub scope: MemoryScope,
    pub title: String,
    pub path: Option<String>,
    pub summary: String,
}

fn note_title(body: &str, path: &WorkspacePath) -> String {
    if let Some(heading) = body
        .lines()
        .map(str::trim)
        .find_map(|line| line.strip_prefix("# ").map(str::trim))
        .filter(|s| !s.is_empty())
    {
        return heading.chars().take(120).collect();
    }
    path.as_str().rsplit('/').next().unwrap_or(path.as_str()).trim_end_matches(".md").to_owned()
}

fn brief_summary(text: &str) -> String {
    let trimmed = text.trim();
    let mut chars = trimmed.chars();
    let head: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

impl MemoryService {
    pub fn apply_maintenance(
        &self,
        output: &MemoryMaintenanceOutput,
        workspace: &MemoryWorkspace,
        actor: &WriteActor,
        run_id: &str,
        retention_days: u32,
        may_write: impl Fn() -> bool,
    ) -> MemoryResult<MemoryMaintenanceResult> {
        let (result, _) = self.apply_maintenance_with_items(
            output,
            workspace,
            actor,
            run_id,
            retention_days,
            may_write,
        )?;
        Ok(result)
    }

    pub fn apply_maintenance_with_items(
        &self,
        output: &MemoryMaintenanceOutput,
        workspace: &MemoryWorkspace,
        actor: &WriteActor,
        run_id: &str,
        retention_days: u32,
        may_write: impl Fn() -> bool,
    ) -> MemoryResult<(MemoryMaintenanceResult, Vec<AppliedMemoryItem>)> {
        validate_maintenance_output(output)?;
        if !(1..=3650).contains(&retention_days) {
            return Err(MemoryError::Invalid("event retention bound"));
        }
        let mut result = MemoryMaintenanceResult::default();
        let mut items = Vec::new();
        let mut prepared = vec![];
        for scope in [MemoryScope::Global, MemoryScope::Project] {
            let candidates =
                output.candidates.iter().filter(|c| c.scope() == scope).collect::<Vec<_>>();
            if candidates.is_empty() {
                continue;
            }
            let vault = self.vault(scope, workspace)?;
            let mut writes: Vec<MemoryWrite> = vec![];
            for candidate in candidates {
                let Some(content) = candidate.content() else {
                    result.ignored += 1;
                    continue;
                };
                match candidate {
                    MemoryCandidate::Create { path, .. } => {
                        if duplicate(&vault, content, &writes)? {
                            result.ignored += 1;
                            continue;
                        }
                        let chosen_path = free_path(&vault, path, None, &writes)?;
                        items.push(AppliedMemoryItem {
                            kind: AppliedMemoryKind::Created,
                            scope,
                            title: note_title(&content.body, &chosen_path),
                            path: Some(chosen_path.as_str().to_owned()),
                            summary: brief_summary(&content.basis),
                        });
                        writes.push(MemoryWrite {
                            path: chosen_path,
                            note: structure(
                                make_note(scope, content, actor),
                                &vault,
                                content,
                                run_id,
                                &mut result,
                            ),
                            expected_hash: None,
                        });
                        result.created += 1;
                    }
                    MemoryCandidate::Update { target, expected_hash, .. } => {
                        let mut old = checked(&vault, *target, expected_hash)?;
                        if old.note.body == content.body
                            && old.note.metadata.category == content.category
                            && content.confidence.is_none()
                            && content.importance.is_none()
                            && old.note.metadata.tags == content.tags
                        {
                            result.ignored += 1;
                            continue;
                        }
                        patch(&mut old.note, content, actor);
                        items.push(AppliedMemoryItem {
                            kind: AppliedMemoryKind::Updated,
                            scope,
                            title: note_title(&content.body, &old.path),
                            path: Some(old.path.as_str().to_owned()),
                            summary: brief_summary(&content.basis),
                        });
                        writes.push(MemoryWrite {
                            path: old.path,
                            note: structure(old.note, &vault, content, run_id, &mut result),
                            expected_hash: Some(old.hash),
                        });
                        result.updated += 1;
                    }
                    MemoryCandidate::Supersede { target, expected_hash, path, .. }
                    | MemoryCandidate::Conflict { target, expected_hash, path, .. } => {
                        let mut old = checked(&vault, *target, expected_hash)?;
                        let path = free_path(&vault, path, Some(&old.path), &writes)?;
                        let is_supersede = matches!(candidate, MemoryCandidate::Supersede { .. });
                        items.push(AppliedMemoryItem {
                            kind: if is_supersede {
                                AppliedMemoryKind::Superseded
                            } else {
                                AppliedMemoryKind::Conflicted
                            },
                            scope,
                            title: note_title(&content.body, &path),
                            path: Some(path.as_str().to_owned()),
                            summary: brief_summary(&content.basis),
                        });
                        let mut note = structure(
                            make_note(scope, content, actor),
                            &vault,
                            content,
                            run_id,
                            &mut result,
                        );
                        if is_supersede {
                            note.metadata.supersedes_ids.push(*target);
                            old.note.metadata.status = MemoryStatus::Superseded;
                        } else {
                            note.metadata.status = MemoryStatus::Conflicted;
                            note.metadata.conflicts_with_ids.push(*target);
                            old.note.metadata.status = MemoryStatus::Conflicted;
                            old.note.metadata.conflicts_with_ids.push(note.metadata.id);
                        }
                        old.note.metadata.updated_at = UtcTimestamp::now();
                        actor.stamp(&mut old.note);
                        writes.push(MemoryWrite {
                            path: old.path,
                            note: old.note,
                            expected_hash: Some(old.hash),
                        });
                        writes.push(MemoryWrite { path, note, expected_hash: None });
                        result.created += 1;
                        result.updated += 1;
                    }
                    MemoryCandidate::Ignore { .. } => unreachable!(),
                }
            }
            if !writes.is_empty() {
                prepared.push(PreparedScope { vault, writes });
            }
        }
        // Apply retention even when this response contains no new event. An
        // absent recent file with no events remains absent.
        {
            let events = output
                .events
                .iter()
                .enumerate()
                .map(|(i, event)| crate::events::ProjectEvent {
                    id: blake3::hash(format!("{run_id}:{i}").as_bytes()).to_hex().to_string(),
                    at: UtcTimestamp::now(),
                    title: event.title.clone(),
                    summary: event.summary.clone(),
                    session_id: actor.session_id,
                })
                .collect::<Vec<_>>();
            let vault = self.vault(MemoryScope::Project, workspace)?;
            let writes = vault.prepare_events(&events, retention_days, actor)?;
            if let Some(project) =
                prepared.iter_mut().find(|p| p.vault.scope().scope() == MemoryScope::Project)
            {
                project.writes.extend(writes);
            } else if !writes.is_empty() {
                prepared.push(PreparedScope { vault, writes });
            }
            for event in &output.events {
                items.push(AppliedMemoryItem {
                    kind: AppliedMemoryKind::Event,
                    scope: MemoryScope::Project,
                    title: event.title.clone(),
                    path: None,
                    summary: brief_summary(&event.summary),
                });
            }
            result.events = events.len() as u32;
        }
        for scope in &prepared {
            scope.vault.validate_writes(&scope.writes, actor)?;
        }
        for scope in prepared {
            if !may_write() {
                return Err(MemoryError::Invalid("只读会话未整理"));
            }
            scope.vault.write(&scope.writes, actor)?;
        }
        Ok((result, items))
    }
}

fn structure(
    mut note: MemoryDocument,
    vault: &Vault,
    content: &MemoryCandidateContent,
    run_id: &str,
    result: &mut MemoryMaintenanceResult,
) -> MemoryDocument {
    if let Some(proposal) = &content.structured_evidence {
        result.structured_evidence_issues.extend(note.apply_structure_proposal(
            vault.scope(),
            proposal,
            Some(run_id),
        ));
    }
    note
}

fn checked(vault: &Vault, id: MemoryId, expected_hash: &str) -> MemoryResult<MemoryRead> {
    let old = vault.read_id(id)?;
    if old.hash != expected_hash {
        return Err(MemoryError::Conflict { current_hash: old.hash });
    }
    Ok(old)
}
/// Reserve the paths of files on disk and earlier writes in the batch before allocating a suffix.
fn free_path(
    vault: &Vault,
    wanted: &WorkspacePath,
    kept: Option<&WorkspacePath>,
    pending: &[MemoryWrite],
) -> MemoryResult<WorkspacePath> {
    if !crate::writer::writable_note_path(wanted) {
        return Err(MemoryError::Invalid("Vault path or scope"));
    }
    let taken = |path: &WorkspacePath| {
        let normalized = path.as_str().to_lowercase();
        let same = |other: &WorkspacePath| other.as_str().to_lowercase() == normalized;
        kept.is_some_and(same)
            || pending.iter().any(|write| same(&write.path))
            || !matches!(
                vault.read_path(path),
                Err(MemoryError::File(aura_fs_tools::vault::VaultFileError::Io(error)))
                    if error.kind() == std::io::ErrorKind::NotFound
            )
    };
    if !taken(wanted) {
        return Ok(wanted.clone());
    }
    let (stem, _) = wanted.as_str().rsplit_once('.').expect("validated Markdown extension");
    (2..100)
        .filter_map(|n| WorkspacePath::parse(format!("{stem}-{n}.md")).ok())
        .find(|path| !taken(path))
        .ok_or(MemoryError::Invalid("no free path for the new note"))
}
fn duplicate(
    vault: &Vault,
    content: &MemoryCandidateContent,
    pending: &[MemoryWrite],
) -> MemoryResult<bool> {
    use aura_persistence_v2::memory::body_hash;
    let hash = body_hash(&content.body);
    if pending.iter().any(|write| body_hash(&write.note.body) == hash) {
        return Ok(true);
    }
    vault.contains_active_body(&hash)
}
fn make_note(
    scope: MemoryScope,
    content: &MemoryCandidateContent,
    actor: &WriteActor,
) -> MemoryDocument {
    let mut note = MemoryDocument {
        metadata: MemoryMetadata::new(scope, content.category.clone()),
        body: content.body.clone(),
    };
    patch(&mut note, content, actor);
    note
}
fn patch(note: &mut MemoryDocument, content: &MemoryCandidateContent, actor: &WriteActor) {
    note.body = content.body.clone();
    note.metadata.category = content.category.clone();
    note.metadata.tags = content.tags.clone();
    // A value outside its range is not used: one stray field must not discard the whole
    // organization.
    if let Some(v) = content.confidence.filter(|v| v.is_finite() && (0.0..=1.0).contains(v)) {
        note.metadata.confidence = v;
    }
    if let Some(v) = content.importance.filter(|v| (1..=5).contains(v)) {
        note.metadata.importance = v;
    }
    note.metadata.updated_at = UtcTimestamp::now();
    actor.stamp(note);
}

#[cfg(test)]
mod apply_items_tests {
    use super::*;
    use aura_domain_common::WorkspaceId;

    #[test]
    fn apply_maintenance_with_items_reports_exact_created_and_event_items() {
        let temp = tempfile::tempdir().expect("temp");
        let service = MemoryService::new(VaultRoots::new(
            temp.path().join("global"),
            temp.path().join("cache"),
        ));
        let workspace_root = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace_root).expect("workspace");
        let workspace = MemoryWorkspace { workspace_id: WorkspaceId::new(), root: workspace_root };
        let output = MemoryMaintenanceOutput {
            schema_version: MEMORY_MAINTENANCE_OUTPUT_VERSION,
            candidates: vec![
                MemoryCandidate::Create {
                    scope: MemoryScope::Project,
                    path: WorkspacePath::parse("notes/testing.md").expect("path"),
                    content: MemoryCandidateContent {
                        category: "convention".into(),
                        body: "# 测试约定\n使用 cargo xtask test。\n".into(),
                        basis: "用户在本轮确认了测试命令".into(),
                        structured_evidence: None,
                        tags: vec!["test".into()],
                        confidence: Some(0.9),
                        importance: Some(4),
                    },
                },
                MemoryCandidate::Ignore {
                    scope: MemoryScope::Project,
                    basis: "临时调试输出无需长期记录".into(),
                },
            ],
            events: vec![MemoryEventCandidate {
                title: "切换压缩阈值".into(),
                summary: "默认改为 85%".into(),
                basis: "用户在本轮明确要求".into(),
            }],
        };
        let (result, items) = service
            .apply_maintenance_with_items(
                &output,
                &workspace,
                &WriteActor::default(),
                "run-1",
                30,
                || true,
            )
            .expect("apply");
        assert_eq!(result.created, 1);
        assert_eq!(result.updated, 0);
        assert_eq!(result.events, 1);
        assert_eq!(result.ignored, 1);
        assert_eq!(items.len(), 2);
        assert_eq!(items[0].kind, AppliedMemoryKind::Created);
        assert_eq!(items[0].scope, MemoryScope::Project);
        assert_eq!(items[0].title, "测试约定");
        assert_eq!(items[0].path.as_deref(), Some("notes/testing.md"));
        assert_eq!(items[1].kind, AppliedMemoryKind::Event);
        assert_eq!(items[1].title, "切换压缩阈值");
        assert!(items[1].path.is_none());
    }

    #[test]
    fn maintenance_update_persists_upgraded_importance_on_native_created_note() {
        let temp = tempfile::tempdir().expect("temp");
        let service = MemoryService::new(VaultRoots::new(
            temp.path().join("global"),
            temp.path().join("cache"),
        ));
        let workspace_root = temp.path().join("workspace");
        std::fs::create_dir_all(&workspace_root).expect("workspace");
        let workspace =
            MemoryWorkspace { workspace_id: WorkspaceId::new(), root: workspace_root.clone() };
        let vault = service.vault(MemoryScope::Project, &workspace).expect("vault");
        let path = WorkspacePath::parse("experience/format-rule.md").expect("path");
        let metadata = MemoryMetadata::new(MemoryScope::Project, "experience".into());
        let id = metadata.id;
        let body = "# 格式约定\n\n- 严禁使用 Markdown 表格。\n".to_owned();
        let hash = vault
            .write_native(
                MemoryWrite {
                    path: path.clone(),
                    note: MemoryDocument { metadata, body: body.clone() },
                    expected_hash: None,
                },
                &WriteActor { kind: "model_tool".into(), ..Default::default() },
                None,
            )
            .expect("native write");
        let raw_before =
            std::fs::read_to_string(workspace_root.join(".memories").join(path.as_str()))
                .expect("raw before");
        assert!(!raw_before.contains("importance:"), "native write omits importance");

        let output = MemoryMaintenanceOutput {
            schema_version: MEMORY_MAINTENANCE_OUTPUT_VERSION,
            candidates: vec![MemoryCandidate::Update {
                scope: MemoryScope::Project,
                target: id,
                expected_hash: hash,
                content: MemoryCandidateContent {
                    category: "conventions".into(),
                    body,
                    basis: "升级为高优先级约定".into(),
                    structured_evidence: None,
                    tags: vec!["format".into()],
                    confidence: None,
                    importance: Some(5),
                },
            }],
            events: vec![],
        };
        let (result, _) = service
            .apply_maintenance_with_items(
                &output,
                &workspace,
                &WriteActor::default(),
                "run-upgrade",
                30,
                || true,
            )
            .expect("apply upgrade");
        assert_eq!(result.updated, 1);

        let raw_after =
            std::fs::read_to_string(workspace_root.join(".memories").join(path.as_str()))
                .expect("raw after");
        assert!(raw_after.contains("importance: 5"), "missing importance: 5 in:\n{raw_after}");
        assert!(
            raw_after.contains("category: \"conventions\""),
            "missing conventions category in:\n{raw_after}"
        );
        let prefs = vault.high_priority_preferences(6).expect("prefs");
        assert!(
            prefs.iter().any(|p| p.id == id && p.importance == 5),
            "upgraded note missing from high_priority_preferences: {prefs:?}"
        );
    }
}

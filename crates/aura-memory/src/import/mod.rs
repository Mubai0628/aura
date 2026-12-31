mod note;
mod receipt;
mod scan;
mod source;
pub(crate) use scan::ImportState;
#[cfg(test)]
mod tests;

use crate::{
    canvas::persistence,
    index::MAX_USER_NOTES,
    native_tools::similar::{LiteralMatches, import_body_hash},
    writer::placement::{native_path_in, used_filenames_in},
    *,
};
use aura_domain_common::{ArtifactId, MemoryId, UtcTimestamp};
use aura_fs_tools::vault::VaultFileError;
use serde::{Deserialize, Serialize};
use source::{Contents, Sources};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

const PAGE: usize = 48;
const BATCH: usize = 16;
const SOURCE_CHANGED: &str = "来源已变化，请重新预览。";
const EXISTING_TITLES_LIMIT: usize = 100;

/// One validated, model-organized note ready to be written into a Vault during `OtherAgent` import.
#[derive(Clone, Debug)]
pub struct StagedImportDocument {
    pub title: String,
    pub body: String,
    pub category: String,
    pub tags: Vec<String>,
    pub importance: u8,
    pub standing: bool,
}

/// The next pending source file for model-organized import.
#[derive(Debug)]
pub enum NextModelImportItem {
    AlreadyDone(MemoryImportSnapshot),
    Item {
        index: u32,
        filename: String,
        target_scope: MemoryScope,
        content: String,
        created_at: Option<UtcTimestamp>,
        existing_titles: Vec<String>,
    },
}

/// Terminal outcome of organizing one `OtherAgent` source file.
#[derive(Clone, Debug)]
pub enum ModelImportItemOutcome {
    Notes(Vec<StagedImportDocument>),
    Skipped { reason: String },
    TransientError { message: String },
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    entry: MemoryImportEntry,
    path: PathBuf,
    id: MemoryId,
    raw_hash: String,
    body_hash: String,
    imported: bool,
}

#[derive(Clone, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: ArtifactId,
    owner: VaultScope,
    #[serde(default)]
    mode: MemoryImportMode,
    timestamp: UtcTimestamp,
    phase: MemoryImportPhase,
    #[serde(skip)]
    checked: usize,
    #[serde(default)]
    notes_created: u32,
    #[serde(default)]
    last_error: Option<String>,
    candidates: Vec<Candidate>,
}

impl Task {
    fn view(&self, after: Option<u32>) -> MemoryImportSnapshot {
        let offset = after.map_or(0, |n| n as usize).min(self.candidates.len());
        let mut page = self
            .candidates
            .iter()
            .filter(|c| {
                matches!(self.phase, MemoryImportPhase::Preview | MemoryImportPhase::Scanning)
                    || (c.entry.selected && c.entry.issue.is_some())
            })
            .skip(offset)
            .take(PAGE + 1);
        let scanning = self.phase == MemoryImportPhase::Scanning;
        let checked_limit = if scanning { self.checked } else { self.candidates.len() };
        let entries = page
            .by_ref()
            .take(PAGE)
            .map(|c| {
                if scanning && c.entry.index as usize >= self.checked {
                    MemoryImportEntry {
                        index: c.entry.index,
                        name: c.entry.name.clone(),
                        title: String::new(),
                        similar: false,
                        duplicate: false,
                        credentials: false,
                        selected: false,
                        issue: None,
                        created_at: None,
                        time_unknown: false,
                        review: None,
                        suggest_model_organize: false,
                    }
                } else {
                    c.entry.clone()
                }
            })
            .collect();
        let non_standard_count = self
            .candidates
            .iter()
            .take(checked_limit)
            .filter(|c| c.entry.suggest_model_organize)
            .count() as u32;
        MemoryImportSnapshot {
            task: Some(MemoryImportView {
                task_id: self.id,
                mode: self.mode,
                phase: self.phase,
                checked: scanning.then_some(self.checked as u32),
                vault_checked: None,
                vault_total: None,
                total: self.candidates.len() as u32,
                selected: self
                    .candidates
                    .iter()
                    .take(checked_limit)
                    .filter(|c| c.entry.selected)
                    .count() as u32,
                imported: self.candidates.iter().filter(|c| c.imported).count() as u32,
                non_standard_count,
                notes_created: (self.mode == MemoryImportMode::OtherAgent
                    || self.notes_created > 0)
                    .then_some(self.notes_created),
                last_error: self.last_error.clone(),
                next_after: page.next().map(|_| (offset + PAGE) as u32),
                entries,
            }),
        }
    }
}

impl MemoryService {
    pub fn peek_import_mode(
        &self,
        vault: &Vault,
        id: ArtifactId,
    ) -> MemoryResult<MemoryImportMode> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        Ok(vault.import_task(id)?.mode)
    }

    pub fn advance_import(
        &self,
        vault: &Vault,
        id: ArtifactId,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = vault.import_task(id)?;
        if matches!(task.phase, MemoryImportPhase::Complete | MemoryImportPhase::Cancelled) {
            return Ok(task.view(None));
        }
        if task.phase != MemoryImportPhase::Running || task.mode != MemoryImportMode::AuraNative {
            return Err(MemoryError::ImportState);
        }
        let sources = Sources::new(&self.roots().global)?;
        let mut used_by_cat: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
        let mut writes = Vec::new();
        let mut origins = Vec::new();
        let mut committed = Vec::new();
        for candidate in task.candidates.iter_mut().filter(|row| row.pending()).take(BATCH) {
            let origin = candidate.origin(task.id);
            if candidate.already_written(vault, &origin)? {
                candidate.imported = true;
                continue;
            }
            let bytes = match sources.read(&candidate.path, task.mode) {
                Ok(Contents::Bytes(bytes))
                    if blake3::hash(&bytes).to_hex().as_str() == candidate.raw_hash =>
                {
                    bytes
                }
                _ => {
                    candidate.issue(SOURCE_CHANGED);
                    continue;
                }
            };
            let Ok(parsed) = note::parse_aura_native(&bytes) else {
                candidate.issue(SOURCE_CHANGED);
                continue;
            };
            let note = note::normalize_aura_native(
                parsed,
                &candidate.path,
                vault.scope().scope(),
                candidate.id,
            );
            let category = note.metadata.category.clone();
            let used = match used_by_cat.entry(category.clone()) {
                std::collections::btree_map::Entry::Occupied(entry) => entry.into_mut(),
                std::collections::btree_map::Entry::Vacant(entry) => {
                    entry.insert(used_filenames_in(vault, &category)?)
                }
            };
            let (name, path) = native_path_in(&category, safe_title(&note.title()), used)?;
            used.insert(name);
            writes.push(MemoryWrite { path, note, expected_hash: None });
            origins.push(origin);
            committed.push(candidate);
        }
        if !writes.is_empty() {
            let created = writes.len() as u32;
            vault.write_imported(&writes, &origins)?;
            self.record_content_weight_day();
            task.notes_created = task.notes_created.saturating_add(created);
            for candidate in committed {
                candidate.imported = true;
            }
        }
        task.last_error = None;
        if !task.candidates.iter().any(Candidate::pending) {
            task.phase = MemoryImportPhase::Complete;
        }
        vault.save_import(&task)?;
        Ok(task.view(None))
    }

    pub fn next_model_import_item(
        &self,
        vault: &Vault,
        id: ArtifactId,
    ) -> MemoryResult<NextModelImportItem> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = vault.import_task(id)?;
        if matches!(task.phase, MemoryImportPhase::Complete | MemoryImportPhase::Cancelled) {
            return Ok(NextModelImportItem::AlreadyDone(task.view(None)));
        }
        if task.phase != MemoryImportPhase::Running || task.mode != MemoryImportMode::OtherAgent {
            return Err(MemoryError::ImportState);
        }
        let sources = Sources::new(&self.roots().global)?;
        let mut dirty = false;
        let mut next_item = None;
        for candidate in task.candidates.iter_mut().filter(|row| row.pending()) {
            let origin = candidate.origin(task.id);
            if candidate.already_written(vault, &origin)? {
                candidate.imported = true;
                dirty = true;
                continue;
            }
            let bytes = match sources.read(&candidate.path, MemoryImportMode::OtherAgent) {
                Ok(Contents::Bytes(bytes))
                    if blake3::hash(&bytes).to_hex().as_str() == candidate.raw_hash =>
                {
                    bytes
                }
                _ => {
                    candidate.issue(SOURCE_CHANGED);
                    dirty = true;
                    continue;
                }
            };
            let Ok(source) = note::inspect_other_agent(&bytes) else {
                candidate.issue(SOURCE_CHANGED);
                dirty = true;
                continue;
            };
            let existing_titles = existing_titles(vault, EXISTING_TITLES_LIMIT)?;
            next_item = Some(NextModelImportItem::Item {
                index: candidate.entry.index,
                filename: candidate.entry.name.clone(),
                target_scope: vault.scope().scope(),
                content: source.body.to_owned(),
                created_at: source.created_at,
                existing_titles,
            });
            break;
        }
        if let Some(item) = next_item {
            if dirty {
                vault.save_import(&task)?;
            }
            return Ok(item);
        }
        task.last_error = None;
        if !task.candidates.iter().any(Candidate::pending) {
            task.phase = MemoryImportPhase::Complete;
        }
        vault.save_import(&task)?;
        Ok(NextModelImportItem::AlreadyDone(task.view(None)))
    }

    pub fn commit_model_import_item(
        &self,
        vault: &Vault,
        id: ArtifactId,
        index: u32,
        outcome: ModelImportItemOutcome,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = vault.import_task(id)?;
        if matches!(task.phase, MemoryImportPhase::Complete | MemoryImportPhase::Cancelled) {
            return Ok(task.view(None));
        }
        if task.phase != MemoryImportPhase::Running || task.mode != MemoryImportMode::OtherAgent {
            return Err(MemoryError::ImportState);
        }
        let target_scope = vault.scope().scope();
        let timestamp = task.timestamp;
        let Some(candidate) = task.candidates.iter_mut().find(|c| c.entry.index == index) else {
            return Err(MemoryError::ImportState);
        };
        match outcome {
            ModelImportItemOutcome::TransientError { message } => {
                task.last_error = Some(message);
                vault.save_import(&task)?;
                return Ok(task.view(None));
            }
            ModelImportItemOutcome::Skipped { reason } => {
                candidate.issue(&reason);
                task.last_error = None;
            }
            ModelImportItemOutcome::Notes(staged) => {
                let origin = candidate.origin(task.id);
                if candidate.already_written(vault, &origin)? {
                    candidate.imported = true;
                } else {
                    if staged.is_empty() {
                        candidate.issue("模型未提取出可保存的长期记忆，已跳过。");
                    } else {
                        let available = vault.import_capacity()?;
                        if staged.len() > available {
                            task.last_error =
                                Some("此 Vault 可用容量不足，请移出部分笔记后继续导入。".into());
                            vault.save_import(&task)?;
                            return Ok(task.view(None));
                        }
                        let mut used_by_cat: BTreeMap<String, BTreeSet<String>> = BTreeMap::new();
                        let mut writes = Vec::with_capacity(staged.len());
                        let mut origins = Vec::with_capacity(staged.len());
                        let first_id = candidate.id;
                        for (pos, item) in staged.into_iter().enumerate() {
                            if aura_secret_scanner::detect_text(&item.title).is_some()
                                || aura_secret_scanner::detect_text(&item.body).is_some()
                            {
                                continue;
                            }
                            let mut metadata =
                                MemoryMetadata::new(target_scope, item.category.clone());
                            metadata.id = if pos == 0 { first_id } else { MemoryId::new() };
                            metadata.importance = item.importance.clamp(1, 5);
                            metadata.confidence = 0.9;
                            metadata.tags = item.tags;
                            metadata.created_at = candidate.entry.created_at.unwrap_or(timestamp);
                            metadata.updated_at = metadata.created_at;
                            if item.standing {
                                metadata.user_properties.push("aura_standing: true".into());
                            }
                            let title_clean = item.title.replace(['\r', '\n'], " ");
                            let title_trimmed = title_clean.trim();
                            let body = if item.body.trim_start().starts_with("# ") {
                                item.body
                            } else {
                                format!("# {title_trimmed}\n\n{}", item.body.trim_start())
                            };
                            let doc = MemoryDocument { metadata, body };
                            if doc.metadata.validate().is_err() {
                                continue;
                            }
                            let mut check = doc.clone();
                            let actor =
                                WriteActor { kind: "settings_import".into(), ..Default::default() };
                            provenance::stamp(&mut check, None, &actor, timestamp)?;
                            if render_with_weights(
                                &check,
                                check.metadata.importance != 3,
                                (check.metadata.recall_weight - 1.0).abs() > f64::EPSILON,
                            )
                            .is_err()
                            {
                                continue;
                            }
                            let category = doc.metadata.category.clone();
                            let used = match used_by_cat.entry(category.clone()) {
                                std::collections::btree_map::Entry::Occupied(entry) => {
                                    entry.into_mut()
                                }
                                std::collections::btree_map::Entry::Vacant(entry) => {
                                    entry.insert(used_filenames_in(vault, &category)?)
                                }
                            };
                            let (name, path) =
                                native_path_in(&category, safe_title(&doc.title()), used)?;
                            used.insert(name);
                            writes.push(MemoryWrite { path, note: doc, expected_hash: None });
                            origins.push(origin.clone());
                        }
                        if writes.is_empty() {
                            candidate.issue(
                                "提取的记忆未通过安全或格式校验（可能含有敏感凭据），已跳过。",
                            );
                        } else {
                            let created = writes.len() as u32;
                            vault.write_imported(&writes, &origins)?;
                            self.record_content_weight_day();
                            task.notes_created = task.notes_created.saturating_add(created);
                            candidate.imported = true;
                        }
                    }
                }
                task.last_error = None;
            }
        }
        if !task.candidates.iter().any(Candidate::pending) {
            task.phase = MemoryImportPhase::Complete;
        }
        vault.save_import(&task)?;
        Ok(task.view(None))
    }
}

fn existing_titles(vault: &Vault, limit: usize) -> MemoryResult<Vec<String>> {
    let entries = vault.lock().index.active_catalog(limit)?;
    Ok(entries.into_iter().map(|note| note.title).collect())
}

impl Vault {
    fn import_path(&self) -> PathBuf {
        let stem = self.cache.file_stem().expect("Vault cache stem").to_string_lossy();
        self.cache
            .parent()
            .expect("Vault cache directory")
            .with_file_name("memory-association-control")
            .join("imports-v1")
            .join(format!("{stem}.json"))
    }

    fn import_task(&self, id: ArtifactId) -> MemoryResult<Task> {
        self.read_import()?.filter(|task| task.id == id).ok_or(MemoryError::ImportState)
    }

    pub fn import_status(&self, after: Option<u32>) -> MemoryResult<MemoryImportSnapshot> {
        self.require_available()?;
        if let Some(view) =
            self.import_lock.lock().unwrap_or_else(|e| e.into_inner()).current(after)
        {
            return Ok(view);
        }
        let task = self.read_import()?;
        Ok(task.map_or(MemoryImportSnapshot { task: None }, |task| task.view(after)))
    }

    pub fn confirm_import(
        &self,
        request: &MemoryImportConfirm,
    ) -> MemoryResult<MemoryImportSnapshot> {
        self.check_import_index()?;
        let mut state = self.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = self.import_task(request.task_id)?;
        if task.phase != MemoryImportPhase::Preview {
            return Err(MemoryError::ImportState);
        }
        if !state.matches(self, task.id) {
            return state.recheck(self, task);
        }
        let include = request.include.iter().copied().collect::<BTreeSet<_>>();
        let exclude = request.exclude.iter().copied().collect::<BTreeSet<_>>();
        if !include.is_disjoint(&exclude)
            || include.union(&exclude).any(|&index| index as usize >= task.candidates.len())
        {
            return Err(MemoryError::ImportState);
        }
        for c in &mut task.candidates {
            if exclude.contains(&c.entry.index) {
                c.entry.selected = false;
            } else if include.contains(&c.entry.index) {
                if c.entry.issue.is_some() {
                    return Err(MemoryError::ImportState);
                }
                c.entry.selected = true;
            }
        }
        let count = task.candidates.iter().filter(|c| c.entry.selected).count();
        if count == 0 {
            return Err(MemoryError::ImportState);
        }
        if count > self.import_capacity()? {
            return Err(MemoryError::Capacity);
        }
        task.phase = MemoryImportPhase::Running;
        self.save_import(&task)?;
        Ok(task.view(None))
    }

    pub fn cancel_import(&self, id: ArtifactId) -> MemoryResult<MemoryImportSnapshot> {
        let mut state = self.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = self.import_task(id)?;
        if task.phase == MemoryImportPhase::Running {
            // A lost progress receipt can be at most one writer batch behind the journal.
            for candidate in task.candidates.iter_mut().filter(|c| c.pending()).take(BATCH) {
                candidate.imported = candidate.already_written(self, &candidate.origin(id))?;
            }
        }
        if matches!(
            task.phase,
            MemoryImportPhase::Scanning | MemoryImportPhase::Preview | MemoryImportPhase::Running
        ) {
            task.phase = MemoryImportPhase::Cancelled;
            self.save_import(&task)?;
            state.stop();
        }
        Ok(task.view(None))
    }

    fn import_capacity(&self) -> MemoryResult<usize> {
        match self.fs.list_markdown_stamps(MAX_USER_NOTES) {
            Ok(paths) => Ok(MAX_USER_NOTES - paths.len()),
            Err(VaultFileError::NoteLimit { .. }) => Ok(0),
            Err(err) => Err(err.into()),
        }
    }
}

impl Candidate {
    fn pending(&self) -> bool {
        self.entry.selected && !self.imported && self.entry.issue.is_none()
    }

    fn origin(&self, task_id: ArtifactId) -> MemoryImportOrigin {
        MemoryImportOrigin {
            task_id,
            filename: self.entry.name.clone(),
            content_hash: self.body_hash.clone(),
        }
    }

    fn already_written(&self, vault: &Vault, origin: &MemoryImportOrigin) -> MemoryResult<bool> {
        // The creation event commits with the file and survives a later move or deletion.
        match vault.lock().index.creation_history(&self.id.to_string())? {
            Some(event) if event.import_source.as_ref() == Some(origin) => Ok(true),
            Some(_) => Err(MemoryError::ImportState),
            None => Ok(false),
        }
    }

    fn new(index: u32, path: PathBuf) -> Self {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("来源文件");
        Self {
            entry: MemoryImportEntry {
                index,
                name: safe_title(name).chars().take(255).collect(),
                title: String::new(),
                similar: false,
                duplicate: false,
                credentials: false,
                selected: false,
                issue: None,
                created_at: None,
                time_unknown: false,
                review: None,
                suggest_model_organize: false,
            },
            path,
            id: MemoryId::new(),
            raw_hash: String::new(),
            body_hash: String::new(),
            imported: false,
        }
    }

    fn issue(&mut self, message: &str) {
        self.entry.issue = Some(message.into());
        self.entry.suggest_model_organize = false;
    }

    fn issue_with_hint(&mut self, message: &str, suggest_model_organize: bool) {
        self.entry.issue = Some(message.into());
        self.entry.suggest_model_organize = suggest_model_organize;
    }

    fn inspect(
        &mut self,
        bytes: &[u8],
        mode: MemoryImportMode,
        scope: MemoryScope,
        timestamp: UtcTimestamp,
        similar: &mut LiteralMatches,
        slots: &mut usize,
    ) -> MemoryResult<()> {
        let (document, unknown) = match mode {
            MemoryImportMode::AuraNative => match note::parse_aura_native(bytes) {
                Ok(doc) => (note::normalize_aura_native(doc, &self.path, scope, self.id), false),
                Err(issue) => {
                    self.issue_with_hint(issue.message, issue.suggest_model_organize);
                    return Ok(());
                }
            },
            MemoryImportMode::OtherAgent => match note::inspect_other_agent(bytes) {
                Ok(parsed) => {
                    let unknown = parsed.created_at.is_none();
                    (note::document(parsed, &self.path, scope, self.id, timestamp), unknown)
                }
                Err(message) => {
                    self.issue(message);
                    return Ok(());
                }
            },
        };
        let mut check_doc = document.clone();
        let actor = WriteActor { kind: "settings_import".into(), ..Default::default() };
        provenance::stamp(&mut check_doc, None, &actor, timestamp)?;
        let rendered = match render_with_weights(
            &check_doc,
            check_doc.metadata.importance != 3,
            (check_doc.metadata.recall_weight - 1.0).abs() > f64::EPSILON,
        ) {
            Ok(bytes) => bytes,
            Err(MemoryFormatError::TooLarge) => {
                self.issue(note::TOO_LARGE_MSG);
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        self.entry.credentials =
            [&rendered, std::str::from_utf8(bytes).expect("source encoding was verified")]
                .into_iter()
                .any(|s| aura_secret_scanner::detect_text(s).is_some())
                || self
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| aura_secret_scanner::detect_text(s).is_some());
        self.raw_hash = blake3::hash(bytes).to_hex().to_string();
        self.body_hash = import_body_hash(&document.body);
        let title = document.title();
        (self.entry.similar, self.entry.duplicate) = similar.compare_and_insert(
            self.body_hash.clone(),
            &title,
            &document.body,
            !self.entry.credentials,
        );
        self.entry.title = safe_title(&title).to_owned();
        self.entry.created_at = Some(document.metadata.created_at);
        self.entry.time_unknown = unknown;
        if *slots == 0 {
            self.issue("此 Vault 已无可用容量。请移出部分笔记后重新预览。");
        } else if !self.entry.credentials && !self.entry.duplicate {
            self.entry.selected = true;
            *slots -= 1;
        }
        Ok(())
    }
}

pub(crate) fn safe_title(value: &str) -> &str {
    if aura_secret_scanner::detect_text(value).is_some() {
        "疑似含凭据的导入文件"
    } else {
        value
    }
}

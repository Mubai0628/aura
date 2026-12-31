use super::staging::{
    EXPANDED_FULL_BODY_CHARS, EXPANDED_PREVIEW_CHARS, RefRegistry, truncate_chars,
};
use super::*;
use aura_memory::{
    OrganizedTurn, Vault,
    recall::{MaintenanceCatalogEntry, MaintenanceNoteSnapshot},
};
use aura_persistence_core::{Connection, StoreResult};
use std::collections::BTreeSet;

const MAX_EXPANDED_NOTES: usize = 15;
const PROJECT_CATALOG_LIMIT: usize = 120;
const GLOBAL_CATALOG_LIMIT: usize = 60;
const RECENT_PROJECT_BOOST: usize = 5;

pub struct Pending {
    pub(super) model: ModelInput,
    pub(super) query: String,
    pub(super) code_query: String,
    pub(super) session_id: SessionId,
    pub(super) turns: Vec<OrganizedTurn>,
    pub(super) record: MemoryMaintenanceRun,
    pub(super) manual: bool,
}

#[derive(Clone)]
pub struct ModelInput {
    pub run: AgentRunId,
    pub turn: TurnTask,
    pub workspace: MemoryWorkspace,
    pub registry: aura_tool_contract::ToolRegistrySnapshotRef,
    pub bundle: PromptBundleSnapshotId,
    pub input: serde_json::Value,
}

pub(super) struct PreparedRecall {
    pub(super) refs: RefRegistry,
    pub(super) existing_memories: Vec<serde_json::Value>,
    pub(super) memory_catalog: Vec<serde_json::Value>,
}

struct Material {
    fingerprint: OrganizedTurn,
    request: String,
    answer: String,
}

impl AgentApplication {
    pub async fn memory_facts(
        self: &Arc<Self>,
        run: AgentRunId,
    ) -> anyhow::Result<Option<Pending>> {
        self.build_memory_facts(run, false).await
    }

    pub(super) async fn memory_facts_for_retry(
        self: &Arc<Self>,
        run: AgentRunId,
    ) -> anyhow::Result<Option<Pending>> {
        self.build_memory_facts(run, true).await
    }

    async fn build_memory_facts(
        self: &Arc<Self>,
        run: AgentRunId,
        manual: bool,
    ) -> anyhow::Result<Option<Pending>> {
        let session_id = self
            .store
            .read(StoreStep::run(run, "memory.source_session"), move |db| {
                let source = turns::load_run(db, run)?;
                if source.parent_agent_run_id.is_some()
                    || !store::purpose(db, run)?.is_conversation()
                {
                    return Ok(None);
                }
                Ok(Some(turns::load(db, source.turn_task_id)?.session_id))
            })
            .await?;
        let Some(session_id) = session_id else {
            return Ok(None);
        };
        let permission = self.freeze_permission(session_id).await?;
        let app = Arc::clone(self);
        let loaded = self
            .store
            .read_snapshot(StoreStep::run(run, "memory.sources"), move |db| -> anyhow::Result<_> {
                completed_work(&app, db, run, &permission)
            })
            .await?;
        let Some(CompletedWork { turn, registry, bundle, input, material, code_query }) = loaded
        else {
            return Ok(None);
        };
        let workspace = self.memory_workspace(turn.workspace_id)?;
        let run_seed =
            if manual { format!("{run}:retry:{}", EventId::new()) } else { run.to_string() };
        let record = self.new_memory_run(
            turn.session_id,
            Some(turn.turn_task_id),
            ContentHash::blake3(run_seed.as_bytes()).hex,
        );
        let id = record.run_id.clone();
        let turn_id = material.fingerprint.turn_id;
        let session = record.session_id;
        let runtime = self.execution.runtime;
        if self
            .with_project_vault(&workspace, move |vault| {
                if manual {
                    Ok(vault.known_organized_turns(session, runtime)?.contains(&turn_id))
                } else {
                    Ok(vault.maintenance_run(&id)?.is_some()
                        || vault.organized_turns(session)?.contains_key(&turn_id))
                }
            })
            .await?
        {
            return Ok(None);
        }
        let query = build_recall_query(&material.request, &material.answer);
        Ok(Some(Pending {
            model: ModelInput { run, turn, workspace, registry, bundle, input },
            query,
            code_query,
            session_id,
            turns: vec![material.fingerprint],
            record,
            manual,
        }))
    }

    pub(super) fn memory_workspace(
        &self,
        workspace_id: WorkspaceId,
    ) -> anyhow::Result<MemoryWorkspace> {
        let resolver = self.execution.workspace.resolver(workspace_id)?;
        resolver.verify_root_identity()?;
        Ok(MemoryWorkspace { workspace_id, root: resolver.canonical_root().to_path_buf() })
    }

    pub(super) fn new_memory_run(
        &self,
        session_id: SessionId,
        turn: Option<TurnTaskId>,
        run_id: String,
    ) -> MemoryMaintenanceRun {
        MemoryMaintenanceRun {
            run_id,
            runtime_instance_id: self.execution.runtime,
            session_id,
            turn_id: turn.map(|turn| turn.to_string()),
            state: MemoryMaintenanceState::Queued,
            reason: None,
            model_profile_id: None,
            input_tokens: 0,
            output_tokens: 0,
            usage_complete: true,
            structured_evidence_issues: vec![],
            started_at: UtcTimestamp::now(),
            finished_at: None,
        }
    }

    pub(super) async fn with_project_vault<T: Send + 'static>(
        &self,
        workspace: &MemoryWorkspace,
        work: impl FnOnce(&Vault) -> aura_memory::MemoryResult<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let memory = self.execution.journal.memory().clone();
        let workspace = workspace.clone();
        Ok(tokio::task::spawn_blocking(move || {
            let vault = memory.vault(MemoryScope::Project, &workspace)?;
            work(&vault)
        })
        .await??)
    }

    pub(super) async fn with_scoped_vault<T: Send + 'static>(
        &self,
        workspace: &MemoryWorkspace,
        scope: MemoryScope,
        work: impl FnOnce(&Vault) -> aura_memory::MemoryResult<T> + Send + 'static,
    ) -> anyhow::Result<T> {
        let memory = self.execution.journal.memory().clone();
        let workspace = workspace.clone();
        Ok(tokio::task::spawn_blocking(move || {
            let vault = memory.vault(scope, &workspace)?;
            work(&vault)
        })
        .await??)
    }

    /// 4-channel pre-recall:
    /// 1) hybrid keyword + semantic search over `request + completed_answer`,
    /// 2) focused exact code/path token search when identifiers appear,
    /// 3) session-authored and recently updated active project notes,
    /// 4) compact full-vault catalog of all remaining active editable notes.
    pub(super) async fn prepare_maintenance_recall(
        &self,
        workspace: &MemoryWorkspace,
        query: &str,
        code_query: &str,
        session_id: SessionId,
    ) -> anyhow::Result<PreparedRecall> {
        let memory = self.execution.journal.memory().clone();
        let workspace = workspace.clone();
        let query = query.to_owned();
        let code_query = code_query.to_owned();
        Ok(tokio::task::spawn_blocking(move || -> aura_memory::MemoryResult<_> {
            let project_vault = memory.vault(MemoryScope::Project, &workspace)?;
            let global_vault = memory.vault(MemoryScope::Global, &workspace)?;

            let mut refs = RefRegistry::default();
            let mut candidate_order: Vec<(MemoryScope, MemoryId)> = Vec::new();
            let mut seen_ids: BTreeSet<(u8, MemoryId)> = BTreeSet::new();
            let push_id = |order: &mut Vec<(MemoryScope, MemoryId)>,
                           seen: &mut BTreeSet<(u8, MemoryId)>,
                           scope: MemoryScope,
                           id: MemoryId| {
                if order.len() >= MAX_EXPANDED_NOTES {
                    return;
                }
                if seen.insert((scope_order(scope), id)) {
                    order.push((scope, id));
                }
            };

            let proj_hybrid = project_vault.maintenance_candidate_ids(&query, 10)?;
            let glob_hybrid = global_vault.maintenance_candidate_ids(&query, 10)?;
            let proj_code = if code_query.trim().is_empty() {
                Vec::new()
            } else {
                project_vault.maintenance_candidate_ids(&code_query, 6)?
            };
            let glob_code = if code_query.trim().is_empty() {
                Vec::new()
            } else {
                global_vault.maintenance_candidate_ids(&code_query, 6)?
            };
            let proj_catalog = project_vault.maintenance_catalog(PROJECT_CATALOG_LIMIT)?;
            let glob_catalog = global_vault.maintenance_catalog(GLOBAL_CATALOG_LIMIT)?;

            // Interleave high-relevance hybrid matches first so neither vault crowds out the other.
            let mut pi = proj_hybrid.into_iter();
            let mut gi = glob_hybrid.into_iter();
            while candidate_order.len() < MAX_EXPANDED_NOTES {
                let p = pi.next();
                let g = gi.next();
                if p.is_none() && g.is_none() {
                    break;
                }
                if let Some(note) = p {
                    push_id(&mut candidate_order, &mut seen_ids, MemoryScope::Project, note.id);
                }
                if let Some(note) = g {
                    push_id(&mut candidate_order, &mut seen_ids, MemoryScope::Global, note.id);
                }
            }

            // Guarantee code/path token hits are represented.
            for note in proj_code {
                push_id(&mut candidate_order, &mut seen_ids, MemoryScope::Project, note.id);
            }
            for note in glob_code {
                push_id(&mut candidate_order, &mut seen_ids, MemoryScope::Global, note.id);
            }

            // Guarantee notes touched by this session or updated recently in the project vault.
            let mut priority_proj: Vec<&MaintenanceCatalogEntry> = proj_catalog
                .iter()
                .filter(|entry| entry.source_sessions.contains(&session_id))
                .take(4)
                .collect();
            for entry in proj_catalog.iter().take(RECENT_PROJECT_BOOST) {
                if !priority_proj.iter().any(|existing| existing.id == entry.id) {
                    priority_proj.push(entry);
                }
            }
            for entry in priority_proj {
                if candidate_order.len() >= MAX_EXPANDED_NOTES {
                    break;
                }
                push_id(&mut candidate_order, &mut seen_ids, MemoryScope::Project, entry.id);
            }

            // Read full verified snapshots ONLY for the final deduplicated <= MAX_EXPANDED_NOTES selection.
            let mut expanded_ids: BTreeSet<(u8, MemoryId)> = BTreeSet::new();
            let mut expanded_entries: Vec<serde_json::Value> =
                Vec::with_capacity(candidate_order.len());
            for (scope, id) in candidate_order {
                let vault = match scope {
                    MemoryScope::Project => &project_vault,
                    MemoryScope::Global => &global_vault,
                };
                if let Ok(snapshot) = vault.maintenance_read_snapshot(id) {
                    expanded_ids.insert((scope_order(scope), snapshot.id));
                    expanded_entries.push(format_expanded_snapshot(&mut refs, scope, snapshot));
                }
            }

            // Compact catalog covers every remaining active editable note.
            let mut catalog_entries = Vec::new();
            for (scope, rows) in
                [(MemoryScope::Project, &proj_catalog), (MemoryScope::Global, &glob_catalog)]
            {
                for entry in rows {
                    if expanded_ids.contains(&(scope_order(scope), entry.id)) {
                        continue;
                    }
                    let ref_id = refs.register_catalog(scope, entry.id);
                    let mut item = serde_json::json!({
                        "ref_id": ref_id,
                        "scope": scope,
                        "category": entry.category,
                        "title": entry.title,
                    });
                    if !entry.tags.is_empty() {
                        item["tags"] = serde_json::json!(entry.tags);
                    }
                    catalog_entries.push(item);
                }
            }

            Ok(PreparedRecall {
                refs,
                existing_memories: expanded_entries,
                memory_catalog: catalog_entries,
            })
        })
        .await??)
    }

    pub(super) async fn search_maintenance_memories(
        &self,
        workspace: &MemoryWorkspace,
        query: &str,
        scope_filter: Option<MemoryScope>,
    ) -> anyhow::Result<Vec<(MemoryScope, MaintenanceNoteSnapshot)>> {
        let memory = self.execution.journal.memory().clone();
        let workspace = workspace.clone();
        let query = query.to_owned();
        Ok(tokio::task::spawn_blocking(move || -> aura_memory::MemoryResult<_> {
            let scopes: Vec<MemoryScope> = match scope_filter {
                Some(scope) => vec![scope],
                None => vec![MemoryScope::Project, MemoryScope::Global],
            };
            let mut found = Vec::new();
            for scope in scopes {
                let vault = memory.vault(scope, &workspace)?;
                for snap in vault.maintenance_candidates_rich(&query, 8)? {
                    found.push((scope, snap));
                }
            }
            Ok(found)
        })
        .await??)
    }
}

fn scope_order(scope: MemoryScope) -> u8 {
    match scope {
        MemoryScope::Project => 0,
        MemoryScope::Global => 1,
    }
}

fn format_expanded_snapshot(
    refs: &mut RefRegistry,
    scope: MemoryScope,
    snapshot: MaintenanceNoteSnapshot,
) -> serde_json::Value {
    let char_count = snapshot.body.chars().count();
    let truncated = char_count > EXPANDED_FULL_BODY_CHARS;
    let body = if truncated {
        truncate_chars(&snapshot.body, EXPANDED_PREVIEW_CHARS)
    } else {
        snapshot.body.clone()
    };
    let path = snapshot.path.clone();
    let category = snapshot.category.clone();
    let tags = snapshot.tags.clone();
    let importance = snapshot.importance;
    let title = snapshot.title.clone();
    let ref_id = refs.register_snapshot(scope, snapshot);
    let mut obj = serde_json::json!({
        "ref_id": ref_id,
        "scope": scope,
        "path": path,
        "category": category,
        "tags": tags,
        "importance": importance,
        "title": title,
        "body": body,
    });
    if truncated {
        obj["truncated"] = serde_json::Value::Bool(true);
    }
    obj
}

pub(super) fn build_recall_query(request: &str, answer: &str) -> String {
    let req_part: String = request.chars().take(500).collect();
    let ans_part: String = answer.chars().take(1_500).collect();
    if ans_part.trim().is_empty() {
        req_part
    } else if req_part.trim().is_empty() {
        ans_part
    } else {
        format!("{req_part}\n{ans_part}")
    }
}

pub(super) fn extract_code_tokens(answer: &str, tool_summaries: &[String]) -> String {
    let mut tokens: Vec<String> = Vec::new();
    let mut seen = BTreeSet::new();
    let push_token = |tokens: &mut Vec<String>, seen: &mut BTreeSet<String>, raw: &str| {
        let token =
            raw.trim().trim_matches(|c: char| matches!(c, ',' | ';' | ':' | '(' | ')' | '[' | ']'));
        if token.len() < 3 || token.len() > 64 || token.contains(' ') || token.contains('\n') {
            return;
        }
        let looks_identifier = token.contains('/')
            || token.contains('\\')
            || token.contains('.')
            || token.contains('_')
            || token.contains('-')
            || token.bytes().any(|b| b.is_ascii_digit());
        if !looks_identifier {
            return;
        }
        let key = token.to_ascii_lowercase();
        if seen.insert(key) {
            tokens.push(token.to_owned());
        }
    };

    for segment in answer.split('`').skip(1).step_by(2) {
        push_token(&mut tokens, &mut seen, segment);
        if tokens.len() >= 18 {
            break;
        }
    }
    for summary in tool_summaries {
        for segment in summary.split('`').skip(1).step_by(2) {
            push_token(&mut tokens, &mut seen, segment);
            if tokens.len() >= 24 {
                break;
            }
        }
        for word in summary.split_whitespace() {
            if (word.contains('.') || word.contains('/')) && tokens.len() < 24 {
                push_token(&mut tokens, &mut seen, word);
            }
        }
    }
    tokens.join(" ")
}

struct CompletedWork {
    turn: TurnTask,
    registry: aura_tool_contract::ToolRegistrySnapshotRef,
    bundle: PromptBundleSnapshotId,
    input: serde_json::Value,
    material: Material,
    code_query: String,
}

fn completed_work(
    app: &AgentApplication,
    db: &Connection,
    run: AgentRunId,
    permission: &aura_security_contract::PermissionSnapshot,
) -> anyhow::Result<Option<CompletedWork>> {
    let source = turns::load_run(db, run)?;
    if source.parent_agent_run_id.is_some() || !store::purpose(db, run)?.is_conversation() {
        return Ok(None);
    }
    let turn = turns::load(db, source.turn_task_id)?;
    let TurnTaskState::Completed { ref final_report } = turn.state else { return Ok(None) };
    let request = store::configuration(db, run)?.request.text;
    let material = turn_material(db, &turn, &request, final_report, 8_000, 12_000)?;
    if material.request.trim().is_empty() && material.answer.trim().is_empty() {
        return Ok(None);
    }
    let evidence = super::turn_evidence::collect_turn_evidence(db, &turn, run)?;
    let registry = match evidence.registry {
        Some(r) => r,
        None => {
            app.prepare_registry(db, &turn, permission, UtcTimestamp::now(), false)?.0.snapshot_ref
        }
    };
    let mut query_parts = Vec::new();
    query_parts.extend(evidence.intervention_texts.iter().cloned());
    query_parts.extend(evidence.failure_texts.iter().cloned());
    query_parts.push(material.answer.clone());
    let enriched_answer = query_parts.join("\n");
    let mut code_sources = evidence.action_texts;
    code_sources.extend(evidence.failure_texts);
    code_sources.extend(evidence.intervention_texts);
    let code_query = extract_code_tokens(&material.answer, &code_sources);
    let mut input = serde_json::json!({
        "task": material.request,
        "completed_answer": material.answer,
        "tools": evidence.key_actions,
    });
    if !evidence.user_interventions.is_empty() {
        input["user_interventions"] = serde_json::Value::Array(evidence.user_interventions);
    }
    if !evidence.failures_and_recoveries.is_empty() {
        input["failures_and_recoveries"] =
            serde_json::Value::Array(evidence.failures_and_recoveries);
    }
    Ok(Some(CompletedWork {
        turn,
        registry,
        bundle: source.prompt_bundle_snapshot_id,
        input,
        material: Material { answer: enriched_answer, ..material },
        code_query,
    }))
}

fn turn_material(
    db: &Connection,
    turn: &TurnTask,
    request: &str,
    answer: &str,
    request_limit: usize,
    answer_limit: usize,
) -> StoreResult<Material> {
    use aura_persistence_v2::agent::{query, session};
    let replies =
        session::ordered_messages(db, turn.session_id, query::events(db, turn.turn_task_id)?)?;
    let answers = replies
        .iter()
        .rev()
        .filter_map(|message| aura_agent_domain::query_reply_words(message.text.trim()))
        .filter(|words| !words.trim().is_empty())
        .collect::<Vec<_>>();
    let words = answers
        .iter()
        .flat_map(|words| words.trim().chars().chain(['\n']))
        .chain(request.chars())
        .take(request_limit)
        .collect();
    Ok(Material {
        fingerprint: OrganizedTurn {
            turn_id: turn.turn_task_id,
            request_hash: ContentHash::blake3(request.as_bytes()),
            answer_hash: ContentHash::blake3(answer.as_bytes()),
        },
        request: words,
        answer: bounded(answer, answer_limit),
    })
}

fn bounded(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

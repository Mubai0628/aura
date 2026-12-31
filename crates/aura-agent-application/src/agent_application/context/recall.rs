//! Sources relevant to the current task, outside the reusable system prefix.
#[path = "recall/budget.rs"]
mod budget;
#[path = "recall/query.rs"]
mod query;

use super::*;
use aura_core_base::append_core_log;
use aura_memory::{
    MemoryError, MemoryScope, MemorySearch, MemoryWorkspace, Vault,
    recall::{
        ASSOCIATION_MAX_CANDIDATES, ASSOCIATION_RECENT_ROUNDS, ActivePreferenceRule, CachedRecall,
        RecallFailure, RecallHit, RecallPartners, RecallResult,
    },
    semantic::{VectorCacheRevision, vector_cache_revision},
};
use aura_persistence_v2::{
    agent::rounds::{RecallHistoryHit, recall_user_sources},
    retrieval::QUERY_CHARACTER_LIMIT,
};
use serde_json::{Value, json};
use std::{
    borrow::Cow,
    collections::{BTreeSet, VecDeque},
};

const CACHE_SIZE: usize = 16;
pub(in crate::agent_application) const RELATED_SOURCES: &str = "agent.related_sources";

/// The newest words of the user that this step answers. A question's end counts with the words
/// the user gave in it; one without words (declined, no response, a confirmation) leaves the
/// input before it, so its wrapper and note to the model never become a search.
pub(in crate::agent_application) fn latest_input(
    input: &ContextPreparationInput,
) -> Option<(EventId, Cow<'_, str>)> {
    // Initial submissions and answers enter the working set separately from history.
    let current = input
        .section_inputs
        .iter()
        .filter(|section| section.kind == ContextSectionKind::CurrentTurnWorkingSet)
        .flat_map(|section| section.fragments.iter().rev())
        .filter_map(|fragment| match fragment.source_ref {
            ContextSourceRef::Event { event_id } => Some((event_id, fragment.content.as_str())),
            _ => None,
        });
    let history = input.recent_history_items.iter().rev().filter_map(|item| match item {
        LogicalConversationItem::User { source_event_id, content, .. } => {
            Some((*source_event_id, content.as_str()))
        }
        _ => None,
    });
    current.chain(history).find_map(|(event, content)| {
        let content = content.trim();
        match aura_agent_domain::query_reply_words(content) {
            None => Some((event, Cow::Borrowed(content))),
            Some(words) if !words.trim().is_empty() => Some((event, Cow::Owned(words))),
            Some(_) => None,
        }
    })
}

#[derive(Clone, PartialEq)]
struct Key {
    session: SessionId,
    input: Option<EventId>,
    query: String,
    focus: aura_memory::recall::DeliveryFocus,
    has_command_or_failure: bool,
    access: RecallAccess,
    revisions: Revisions,
}

#[derive(Clone, PartialEq)]
struct Revisions {
    vaults: Vec<(String, u64)>,
    vectors: VectorCacheRevision,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub(in crate::agent_application::context) struct RecallAccess {
    pub notes: bool,
    pub manual: bool,
    pub global: bool,
}

#[derive(Clone, Default)]
struct Sources {
    delivery_check: bool,
    historic: Vec<RecallHistoryHit>,
    memory: Vec<RecallHit>,
    preferences: Vec<ActivePreferenceRule>,
    partners: Vec<RecallPartners>,
    numbers: Vec<String>,
}

#[derive(Default)]
pub(in crate::agent_application) struct RecallCache(Mutex<VecDeque<(Key, Sources)>>);

impl RecallCache {
    fn get(&self, key: &Key) -> Option<Sources> {
        self.0.lock().ok()?.iter().find(|(stored, _)| stored == key).map(|(_, value)| value.clone())
    }

    fn store(&self, key: Key, value: Sources) {
        if let Ok(mut rows) = self.0.lock() {
            rows.retain(|(other, _)| other.session != key.session);
            if rows.len() >= CACHE_SIZE {
                rows.pop_front();
            }
            rows.push_back((key, value));
        }
    }
}

impl AgentApplication {
    pub(in crate::agent_application::context) async fn refresh_prior_materials(
        &self,
        turn: &TurnTask,
        input: &mut ContextPreparationInput,
    ) {
        if peer_input(input) {
            return;
        }
        let materials = self.prior_materials(turn, input).await;
        if let Some(state) =
            input.section_inputs.iter_mut().find(|s| s.kind == ContextSectionKind::CurrentTaskState)
        {
            state.fragments.retain(|fragment| {
                !matches!(&fragment.source_ref, ContextSourceRef::RuntimeState { state_kind, .. }
                    if state_kind == super::prior_materials::PRIOR_MATERIALS)
            });
            state.fragments.extend(materials);
        }
    }

    async fn recall_sources(
        &self,
        turn: &TurnTask,
        input: &ContextPreparationInput,
        state: &Value,
        access: RecallAccess,
    ) -> Option<Sources> {
        if peer_input(input) {
            return None;
        }
        let (event, latest) =
            latest_input(input).map_or((None, None), |(event, words)| (Some(event), Some(words)));
        let (query, focus, has_command_or_failure) =
            self.contextual_query(turn, input, state, latest.as_deref()).await;
        if query.is_empty() {
            return None;
        }
        let workspace = turn.workspace_id;
        let opened = if access.notes {
            let execution = Arc::clone(&self.execution);
            tokio::task::spawn_blocking(move || open_vaults(&execution, workspace, access.global))
                .await
                .unwrap_or_else(|_| unavailable_workspace(access.global))
        } else {
            OpenedVaults::default()
        };
        let OpenedVaults { vaults, mut failures } = opened;
        let key =
            (failures.is_empty()).then(|| revisions(&vaults)).flatten().map(|revisions| Key {
                session: turn.session_id,
                input: event,
                query: query.clone(),
                focus,
                has_command_or_failure,
                access,
                revisions,
            });
        let cached = key.as_ref().and_then(|key| self.recall_cache.get(key));
        let (historic, history_failed) = if let Some(cached) = &cached {
            (cached.historic.clone(), false)
        } else {
            let session = turn.session_id;
            let history_query = query.clone();
            let latest =
                latest.map(|text| text.chars().take(QUERY_CHARACTER_LIMIT).collect::<String>());
            match self
                .store
                .read(StoreStep::run(turn.agent_run_id, "agent.recall.history"), move |db| {
                    recall_user_sources(
                        db,
                        session,
                        &history_query,
                        latest.as_deref(),
                        ASSOCIATION_RECENT_ROUNDS,
                    )
                })
                .await
            {
                Ok(history) => (history, false),
                Err(_) => (Vec::new(), true),
            }
        };
        let checked = vaults.iter().map(|vault| vault.scope().scope()).collect::<Vec<_>>();
        let (result, after, ranked, preferences) = if access.notes {
            let aliases = historic
                .iter()
                .take(2)
                .flat_map(|hit| hit.aliases.iter().cloned())
                .collect::<Vec<_>>();
            let cached_revision = key.as_ref().map(|key| key.revisions.vectors.clone());
            let cached_prefs = cached.as_ref().map(|row| row.preferences.clone());
            let execution = Arc::clone(&self.execution);
            match tokio::task::spawn_blocking(move || {
                let request = MemorySearch {
                    query,
                    limit: Some(ASSOCIATION_MAX_CANDIDATES as u32),
                    ..Default::default()
                };
                let opened = vaults.iter().map(Arc::as_ref).collect::<Vec<_>>();
                let cached = cached.as_ref().zip(cached_revision.as_ref()).map(|(row, vectors)| {
                    CachedRecall { hits: &row.memory, partners: &row.partners, vectors }
                });
                let result = aura_memory::recall::search_for_task(
                    &opened, &request, &aliases, cached, focus,
                );
                let after = revisions(&vaults);
                let mut ranked = result.hits.clone();
                execution.journal.memory().augment_native_recall(
                    workspace,
                    &vaults,
                    &request.query,
                    &mut ranked,
                );
                ranked.retain(|hit| !hit.associated || focus.accepts(hit));
                if has_command_or_failure && ranked.len() > 1 {
                    boost_actionable_notes(&mut ranked);
                }
                let preferences = cached_prefs.unwrap_or_else(|| {
                    let healthy: Vec<Arc<Vault>> = vaults
                        .iter()
                        .filter(|vault| {
                            !result.failures.iter().any(|failure| {
                                failure.scope == vault.scope().scope()
                                    && failure
                                        .vault_id
                                        .as_deref()
                                        .is_none_or(|id| id == vault.identity())
                            })
                        })
                        .cloned()
                        .collect();
                    load_active_preferences(&healthy)
                });
                (result, after, ranked, preferences)
            })
            .await
            {
                Ok((mut result, after, ranked, preferences)) => {
                    failures.append(&mut result.failures);
                    (result, after, ranked, preferences)
                }
                Err(_) => {
                    failures.extend(checked.iter().copied().map(unavailable_vault));
                    (
                        RecallResult { incomplete: true, ..Default::default() },
                        None,
                        Vec::new(),
                        Vec::new(),
                    )
                }
            }
        } else {
            (RecallResult::default(), revisions(&[]), Vec::new(), Vec::new())
        };
        self.execution.journal.memory().record_recall(workspace, &checked, &failures);
        if history_failed || !failures.is_empty() || result.incomplete {
            append_core_log(
                "memory.recall_incomplete",
                json!({
                    "session_id": turn.session_id,
                    "history_failed": history_failed,
                    "vaults": failures.iter().map(|failure| json!({
                        "scope": failure.scope,
                        "vault_id": failure.vault_id,
                        "code": failure.kind.code(),
                    })).collect::<Vec<_>>()
                }),
            );
        }
        let mut sources = Sources {
            delivery_check: access.manual && focus.needs_delivery_check() && ranked.is_empty(),
            historic,
            memory: result.hits,
            preferences: preferences.clone(),
            partners: result.partners,
            numbers: Vec::new(),
        };
        if !history_failed
            && failures.is_empty()
            && !result.incomplete
            && let Some(key) = key
            && (!access.notes || result.vector_revision.as_ref() == Some(&key.revisions.vectors))
            && after.as_ref() == Some(&key.revisions)
        {
            self.recall_cache.store(key, sources.clone());
        }
        sources.memory = ranked;
        let scope_key = |scope: MemoryScope| match scope {
            MemoryScope::Project => 0u8,
            MemoryScope::Global => 1u8,
        };
        let seen_notes: BTreeSet<(u8, MemoryId)> = sources
            .memory
            .iter()
            .map(|hit| (scope_key(hit.note.scope), hit.note.metadata.id))
            .collect();
        sources.preferences = preferences
            .into_iter()
            .filter(|pref| !seen_notes.contains(&(scope_key(pref.scope), pref.id)))
            .collect();
        let visible = input
            .recent_history_items
            .iter()
            .filter_map(|item| match item {
                LogicalConversationItem::User { content, .. } => Some(content.as_str()),
                _ => None,
            })
            .chain(
                input
                    .section_inputs
                    .iter()
                    .filter(|s| s.kind == ContextSectionKind::CurrentTurnWorkingSet)
                    .flat_map(|s| &s.fragments)
                    .map(|source| source.content.as_str()),
            )
            // Root history entries use the stored BLAKE3 revision. Detailed entries and the
            // sent conversation use SHA-256 for the same user text.
            .flat_map(|text| {
                [ContentHash::blake3(text.as_bytes()), ContentHash::sha256(text.as_bytes())]
                    .map(|hash| hash.to_string())
            })
            .collect::<BTreeSet<_>>();
        sources
            .historic
            .retain(|hit| !visible.contains(&hit.version.to_string()) && safe(&hit.quote));
        sources.historic.truncate(2);
        sources.memory.truncate(ASSOCIATION_MAX_CANDIDATES - sources.historic.len());
        Some(sources)
    }
}

const MAX_ACTIVE_PREFERENCES: usize = 6;
const MAX_PROJECT_PREFERENCES: usize = 4;
const MAX_GLOBAL_PREFERENCES: usize = 2;

fn boost_actionable_notes(hits: &mut [RecallHit]) {
    for hit in hits.iter_mut() {
        let cat = hit.note.metadata.category.as_str();
        if matches!(cat, "commands" | "known-issues" | "experience") {
            hit.note.score *= 1.15;
        }
    }
    hits.sort_by(|a, b| b.note.score.total_cmp(&a.note.score));
}

fn load_active_preferences(vaults: &[Arc<Vault>]) -> Vec<ActivePreferenceRule> {
    let mut project_prefs = Vec::new();
    let mut global_prefs = Vec::new();
    for vault in vaults {
        match vault.scope().scope() {
            MemoryScope::Project => {
                if let Ok(rows) = vault.high_priority_preferences(MAX_ACTIVE_PREFERENCES) {
                    project_prefs.extend(rows);
                }
            }
            MemoryScope::Global => {
                if let Ok(rows) = vault.high_priority_preferences(MAX_ACTIVE_PREFERENCES) {
                    global_prefs.extend(rows);
                }
            }
        }
    }
    let mut out = Vec::with_capacity(MAX_ACTIVE_PREFERENCES);
    let mut pi = project_prefs.into_iter();
    let mut gi = global_prefs.into_iter();
    for _ in 0..MAX_PROJECT_PREFERENCES {
        if let Some(item) = pi.next() {
            out.push(item);
        }
    }
    for _ in 0..MAX_GLOBAL_PREFERENCES {
        if let Some(item) = gi.next() {
            out.push(item);
        }
    }
    while out.len() < MAX_ACTIVE_PREFERENCES {
        match pi.next().or_else(|| gi.next()) {
            Some(item) => out.push(item),
            None => break,
        }
    }
    out
}

fn peer_input(input: &ContextPreparationInput) -> bool {
    input
        .section_inputs
        .iter()
        .flat_map(|section| &section.fragments)
        .any(|source| source.source_kind == ModelEgressSourceKind::PeerTask)
}

#[derive(Default)]
struct OpenedVaults {
    vaults: Vec<Arc<Vault>>,
    failures: Vec<RecallFailure>,
}

fn unavailable_workspace(global: bool) -> OpenedVaults {
    let failures = [MemoryScope::Project]
        .into_iter()
        .chain(global.then_some(MemoryScope::Global))
        .map(unavailable_vault)
        .collect();
    OpenedVaults { vaults: Vec::new(), failures }
}

fn unavailable_vault(scope: MemoryScope) -> RecallFailure {
    RecallFailure::read(scope, None, MemoryError::Invalid("recall workspace unavailable"))
}

fn open_vaults(
    execution: &aura_agent_execution::agent_execution::AgentExecution,
    workspace: WorkspaceId,
    global: bool,
) -> OpenedVaults {
    let memory = execution.journal.memory();
    let project = (|| {
        let resolver = execution
            .workspace
            .resolver(workspace)
            .map_err(|_| MemoryError::Invalid("recall workspace unavailable"))?;
        resolver
            .verify_root_identity()
            .map_err(|_| MemoryError::Invalid("recall workspace unavailable"))?;
        let root = resolver.canonical_root().to_path_buf();
        memory.vault_for_recall(
            MemoryScope::Project,
            &MemoryWorkspace { workspace_id: workspace, root },
        )
    })();
    let global = global.then(|| (MemoryScope::Global, memory.global_vault_for_recall()));
    let mut opened = OpenedVaults::default();
    for (scope, result) in [(MemoryScope::Project, project)].into_iter().chain(global) {
        match result {
            Ok(Some(vault)) => opened.vaults.push(vault),
            Ok(None) => {}
            Err(error) => opened.failures.push(RecallFailure::read(scope, None, error)),
        }
    }
    opened
}

fn revisions(vaults: &[Arc<Vault>]) -> Option<Revisions> {
    Some(Revisions {
        vaults: vaults
            .iter()
            .map(|vault| Some((vault.identity().to_owned(), vault.recall_revision().ok()?)))
            .collect::<Option<_>>()?,
        vectors: vector_cache_revision(&vaults.iter().map(Arc::as_ref).collect::<Vec<_>>())?,
    })
}

fn safe(text: &str) -> bool {
    aura_network_control::SecretScanner.scan_text("context.recall", text).is_ok()
}

fn fragment(
    turn: &TurnTask,
    name: &str,
    data_class: NetworkDataClass,
    value: Value,
) -> ContextFragment {
    ContextFragment {
        source_ref: ContextSourceRef::RuntimeState {
            state_kind: name.into(),
            state_revision: turn.revision,
        },
        source_kind: ModelEgressSourceKind::WorkspaceFile,
        data_class,
        authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
        content: value.to_string(),
    }
}

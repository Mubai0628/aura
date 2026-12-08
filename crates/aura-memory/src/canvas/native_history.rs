use super::*;
use crate::{GraphLinkId, GraphNodeId, MemoryRead, VaultScope};
use aura_domain_common::{MemoryId, SessionId};
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct StatementChange {
    pub new: GraphNodeId,
    pub old: GraphNodeId,
    pub shown_old_hash: String,
    pub committed_new_hash: String,
    pub session: SessionId,
    pub at: UtcTimestamp,
}

impl MemoryService {
    pub(super) fn persist_direct_receipts(
        &self,
        scope: VaultScope,
        ids: &[MemoryId],
    ) -> MemoryResult<()> {
        if ids.is_empty() {
            return Ok(());
        }
        let now = UtcTimestamp::now().value().unix_timestamp().div_euclid(86_400);
        let workspace = workspace_id(scope);
        let mut graph = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        let changed = self.canvas.controls.update(workspace, |shard| {
            let mut changed = false;
            for id in ids {
                let days = shard.direct_days.entry(*id).or_default();
                if days.insert(now) {
                    // Retain exactly the days the fixed A6 window can use.
                    while days.len()
                        > aura_memory_association_core::FrozenConfig::embedded()
                            .weights()
                            .usage_cap_days
                    {
                        days.pop_first();
                    }
                    changed = true;
                }
            }
            changed
        })?;
        if changed {
            graph.revision += 1;
        }
        self.update_weight_day(&mut graph, now);
        Ok(())
    }

    pub fn record_direct_memory(&self, scope: VaultScope, ids: &[MemoryId]) {
        if let Err(error) = self.persist_direct_receipts(scope, ids) {
            self.record_native_control_failure(error);
        }
    }

    pub(crate) fn record_statement_change(
        &self,
        scope: VaultScope,
        session: SessionId,
        old: &MemoryRead,
        new: MemoryId,
        committed_new_hash: &str,
    ) -> MemoryResult<()> {
        let workspace = workspace_id(scope);
        let action = StatementChange {
            new: subject(scope, new),
            old: subject(scope, old.note.metadata.id),
            shown_old_hash: old.hash.clone(),
            committed_new_hash: committed_new_hash.into(),
            session,
            at: UtcTimestamp::now(),
        };
        let mut graph = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        let changed = self.canvas.controls.update(workspace, |shard| {
            shard.statement_changes.push(action);
            true
        })?;
        if changed {
            graph.revision += 1;
            graph.control_revision += 1;
        }
        Ok(())
    }

    pub(crate) fn record_content_weight_day(&self) {
        let now = UtcTimestamp::now().value().unix_timestamp().div_euclid(86_400);
        let mut graph = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        self.update_weight_day(&mut graph, now);
    }

    fn update_weight_day(&self, graph: &mut State, now: i64) {
        if now > graph.evaluation_day {
            let (day, recovery) = weight_day::load(&self.canvas.weight_day_path, now, true);
            graph.evaluation_day = day;
            if recovery.is_some() {
                graph.weight_day_recovery = recovery;
            }
            graph.revision += 1;
        }
    }

    pub(crate) fn record_native_control_failure(&self, error: MemoryError) {
        // The primary read can still be returned. Mark the failure in the
        // view generation so the control state can be retried independently.
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        state.control_issue = Some(error.to_string());
        state.revision += 1;
    }
}

fn workspace_id(scope: VaultScope) -> Option<WorkspaceId> {
    match scope {
        VaultScope::Global => None,
        VaultScope::Project { workspace_id } => Some(workspace_id),
    }
}

fn subject(scope: VaultScope, memory_id: MemoryId) -> GraphNodeId {
    match scope {
        VaultScope::Global => GraphNodeId::Global { memory_id },
        VaultScope::Project { workspace_id } => GraphNodeId::Project { workspace_id, memory_id },
    }
}

impl StatementChange {
    pub fn link(&self) -> GraphLinkId {
        control::canonical(GraphLinkId { a: self.old, b: self.new })
    }
}

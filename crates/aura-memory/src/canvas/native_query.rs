use super::*;
use crate::{GraphNodeId, Vault, VaultScope};
use aura_memory_canvas_core::{NoteKey, Relation};

impl MemoryService {
    pub(crate) fn request_native_view(
        &self,
        view: Option<WorkspaceId>,
        workspace: Option<&MemoryWorkspace>,
    ) -> Option<CanvasView> {
        let engine = self.semantic.get();
        let mut state = self.canvas.graph.try_lock().ok()?;
        state.requested_global = true;
        if let Some(workspace) = workspace {
            state
                .requested
                .entry(workspace.workspace_id)
                .or_insert_with(|| Some(workspace.clone()));
        }
        if let Some(engine) = engine {
            engine.start();
            engine.wake();
        }
        if !state.projections.contains_key(&view) {
            return None;
        }
        Some(state.read(
            view,
            self.canvas.generation,
            self.native_association_settings(),
            &self.canvas.controls,
        ))
    }
}

impl CanvasView {
    pub(crate) fn key_for(&self, vault: &Vault, id: aura_domain_common::MemoryId) -> NoteKey {
        let scope = match vault.scope() {
            VaultScope::Global => Scope::Global,
            VaultScope::Project { workspace_id } => Scope::Project(workspace_id.to_string()),
        };
        NoteKey { scope, vault: vault.identity().into(), id: id.to_string() }
    }

    pub(crate) fn associations(&self, key: &NoteKey) -> Vec<(&NoteKey, &Facet)> {
        let mut related = self
            .edges
            .iter()
            .filter_map(|edge| {
                let other = if &edge.pair.0 == key {
                    &edge.pair.1
                } else if &edge.pair.1 == key {
                    &edge.pair.0
                } else {
                    return None;
                };
                let facet = edge.auto.get(&Relation::Association)?;
                Some((other, facet))
            })
            .collect::<Vec<_>>();
        related.sort_by(|(a, x), (b, y)| y.weighted.total_cmp(&x.weighted).then(a.cmp(b)));
        related
    }
}

pub(crate) fn id_for(key: &NoteKey) -> Option<GraphNodeId> {
    stream::projection::note_id(key)
}

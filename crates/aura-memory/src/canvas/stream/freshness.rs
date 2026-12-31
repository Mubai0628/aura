use super::{CanvasProject, MemoryService, Snapshot};
use crate::canvas::source;

impl MemoryService {
    /// A stream already fixes its session, view, filter and workspace epochs. Reusing its
    /// published view also requires independent evidence for pins, permissions and vectors.
    pub(super) fn projection_current(&self, ready: &Snapshot, projects: &[CanvasProject]) -> bool {
        if ready.pending || ready.positions_unavailable.is_some() {
            return false;
        }
        self.refresh_source_archive();
        let settings = self.native_association_settings();
        let view = ready.version.view;
        let mut state = self.canvas.graph.lock().unwrap_or_else(|e| e.into_inner());
        if ready.version.generation != self.canvas.generation
            || ready.source_revision != state.revision
            || ready.control_revision != state.control_revision
            || ready.placement_settings != Some(settings)
            || state.global_open_error
            || state.control_issue.is_some()
            || state.current_heads(view).as_ref() != Some(&ready.heads)
            || state.requested.len() != projects.len()
            || projects.iter().any(|project| {
                state.requested.get(&project.id).is_none_or(|known| {
                    known.as_ref().map(|ws| &ws.root) != project.online.as_ref().map(|ws| &ws.root)
                })
            })
            || !state.layouts.matches_saved(&self.canvas.pins, ready.pins.as_deref())
        {
            return false;
        }
        let Some(global) = state.global.clone().map(source) else { return false };
        if !state.projections.contains_key(&view) {
            return false;
        }
        for (&id, projection) in &state.projections {
            if view.is_some() && view != id {
                continue;
            }
            let project = id.and_then(|key| state.projects.get(&key).cloned()).map(source);
            if id.is_some() && project.is_none()
                || projection.pending()
                || !projection.matches(&global, project.as_ref(), settings)
            {
                return false;
            }
            let (_, freshness) = projection.records(&global, project.as_ref());
            if freshness.waiting || freshness.busy {
                return false;
            }
        }
        true
    }
}

use super::{CanvasProject, Snapshot, projection, states};
use crate::{
    GraphOpenRequest, GraphPlace, GraphPlaceRequest, GraphPlaceResult, GraphPlaced, MemoryError,
    MemoryResult, MemoryService,
};
use aura_domain_common::IpcChannelId;
use std::time::{Duration, Instant};

const WAIT_FOR_VAULT: Duration = Duration::from_millis(50);
const RETRY_INTERVAL: Duration = Duration::from_millis(2);

impl MemoryService {
    pub fn canvas_stream_place(
        &self,
        channel: IpcChannelId,
        input: GraphPlaceRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphPlaceResult> {
        input.validate().map_err(MemoryError::Invalid)?;
        let mut channels = self.canvas_streams.0.lock().unwrap_or_else(|err| err.into_inner());
        let stream =
            channels.active(channel, input.session).ok_or(MemoryError::CanvasViewChanged)?;
        let ready = stream.ready.as_ref().filter(|_| stream.project_states == states(projects));
        let deadline = Instant::now() + WAIT_FOR_VAULT;
        loop {
            match self.try_save_placements(&stream.open, projects, ready, &input.places) {
                Err(MemoryError::CanvasBusy) if Instant::now() < deadline => {
                    std::thread::sleep(RETRY_INTERVAL);
                }
                result => {
                    return result
                        .map(|places| GraphPlaceResult { session: input.session, places });
                }
            }
        }
    }

    fn try_save_placements(
        &self,
        open: &GraphOpenRequest,
        projects: &[CanvasProject],
        ready: Option<&Snapshot>,
        places: &[GraphPlace],
    ) -> MemoryResult<Vec<GraphPlaced>> {
        let mut state = self.canvas.graph.try_lock().map_err(|_| MemoryError::CanvasBusy)?;
        let view = open.workspace_id;
        if let Some(workspace) = view {
            let current = projects
                .iter()
                .find(|project| project.id == workspace)
                .and_then(|project| project.online.as_ref())
                .ok_or(MemoryError::CanvasNodeGone)?;
            let known = state.requested.get(&workspace).and_then(Option::as_ref);
            if known.map(|ws| &ws.root) != Some(&current.root) {
                return Err(MemoryError::CanvasViewChanged);
            }
        }
        let heads = state.current_heads(view).ok_or(MemoryError::CanvasBusy)?;
        let options = self.native_association_settings();
        // The client's graph revision can lag. Reuse the server's projection only when its
        // sources still match, otherwise reapply the open view's filters to the current graph.
        if let Some(snapshot) = ready.filter(|snapshot| {
            snapshot.placement_settings == Some(options)
                && snapshot.source_revision == state.revision
                && snapshot.control_revision == state.control_revision
                && snapshot.heads == heads
        }) {
            if places.iter().any(|place| !snapshot.rendered.nodes.contains_key(&place.node)) {
                return Err(MemoryError::CanvasNodeGone);
            }
        } else {
            let mut snapshot =
                state.read(view, self.canvas.generation, options, &self.canvas.controls);
            if snapshot.busy || snapshot.heads != heads {
                return Err(MemoryError::CanvasBusy);
            }
            if !projection::contains_placements(&snapshot, projects, open, places) {
                return Err(MemoryError::CanvasNodeGone);
            }
            snapshot.pending |= !snapshot.pending_projects.is_empty();
            if !self.canvas.place(&mut state, view, &mut snapshot, projects) {
                return Err(MemoryError::CanvasPositions);
            }
        }

        // Keep the index heads used for visibility valid until the position file is committed.
        let vaults = heads
            .keys()
            .map(|id| {
                match id {
                    Some(id) => state.projects.get(id),
                    None => state.global.as_ref(),
                }
                .cloned()
                .ok_or(MemoryError::CanvasBusy)
            })
            .collect::<MemoryResult<Vec<_>>>()?;
        let mut guards = Vec::with_capacity(vaults.len());
        for (vault, revision) in vaults.iter().zip(heads.values()) {
            let guard = vault.try_recall_lock().map_err(|_| MemoryError::CanvasBusy)?;
            if guard.recovery_required
                || guard.index.canvas_revision() != *revision
                || !guard.index.readiness().is_ok_and(|quality| quality == "ready")
            {
                return Err(MemoryError::CanvasBusy);
            }
            guards.push(guard);
        }
        state.layouts.save_placements(&self.canvas.pins, view, places)
    }
}

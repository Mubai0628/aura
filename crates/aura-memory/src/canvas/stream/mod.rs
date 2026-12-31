mod controls;
mod details;
mod freshness;
mod placement;
pub(super) mod projection;
mod wire;

use super::{CanvasProject, CanvasView};
use crate::*;
use aura_domain_common::{ArtifactId, IpcChannelId, WorkspaceId};
use std::{
    collections::BTreeMap,
    sync::Mutex,
    time::{Duration, Instant},
};
use wire::{CREDIT, Snapshot, Transfer, Version};

const SESSION_TTL: Duration = Duration::from_secs(300);
const MAX_CHANNELS: usize = 2;

#[derive(Default)]
pub(crate) struct Streams(Mutex<Channels>);

#[derive(Default)]
struct Channels {
    epoch: u64,
    by_owner: BTreeMap<IpcChannelId, Stream>,
}

struct Stream {
    session: GraphSession,
    open: GraphOpenRequest,
    snapshot_id: ArtifactId,
    layout_generation: ArtifactId,
    last_seen: Instant,
    sent: u64,
    acknowledged: u64,
    ready: Option<Snapshot>,
    transfer: Option<Transfer>,
    project_states: Vec<(WorkspaceId, bool, u64, String)>,
}

impl MemoryService {
    pub fn canvas_open(
        &self,
        channel: IpcChannelId,
        request: GraphOpenRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphSession> {
        if request
            .workspace_id
            .is_some_and(|id| !projects.iter().any(|p| p.id == id && p.online.is_some()))
        {
            return Err(MemoryError::Invalid(
                "workspace archived or offline; choose another location",
            ));
        }
        if request.filter.search.as_ref().is_some_and(|s| s.chars().count() > 256)
            || request.filter.category.as_ref().is_some_and(|s| s.chars().count() > 100)
            || request.filter.tag_id.as_ref().is_some_and(|tag| tag.len() > 256)
            || request.filter.facets.len() > 6
        {
            return Err(MemoryError::Invalid("canvas filter exceeds its bounds"));
        }
        let scope = states(projects);
        let mut channels = self.canvas_streams.0.lock().unwrap_or_else(|e| e.into_inner());
        channels.by_owner.retain(|_, s| s.last_seen.elapsed() < SESSION_TTL);
        if !channels.by_owner.contains_key(&channel)
            && channels.by_owner.len() == MAX_CHANNELS
            && let Some(oldest) =
                channels.by_owner.iter().min_by_key(|(_, s)| s.last_seen).map(|(id, _)| *id)
        {
            channels.by_owner.remove(&oldest);
        }
        channels.epoch += 1;
        let session = GraphSession {
            subscription_id: ArtifactId::new(),
            scope_epoch: GraphCounter::new(channels.epoch),
        };
        channels.by_owner.insert(
            channel,
            Stream {
                session,
                open: request,
                snapshot_id: ArtifactId::new(),
                layout_generation: ArtifactId::new(),
                last_seen: Instant::now(),
                sent: 0,
                acknowledged: 0,
                ready: None,
                transfer: None,
                project_states: scope,
            },
        );
        Ok(session)
    }

    pub fn canvas_pull(
        &self,
        channel: IpcChannelId,
        input: GraphPullRequest,
        projects: &[CanvasProject],
    ) -> MemoryResult<GraphPull> {
        let mut channels = self.canvas_streams.0.lock().unwrap_or_else(|e| e.into_inner());
        let Some(stream) = channels.get(channel, input.session, projects) else {
            return Ok(resync("scope_changed"));
        };
        if input.interacting == Some(true)
            && let Some(engine) = self.semantic.get()
        {
            engine.canvas_input();
        }
        if let Some(transfer) = &stream.transfer {
            // A busy Vault says nothing about changes; ask again rather than restart the view.
            let Some(heads) = self.canvas_heads(stream.open.workspace_id) else {
                return Ok(GraphPull { envelopes: Vec::new(), resync: None });
            };
            if !transfer.current_at(&heads, self.canvas_control_revision()) {
                return Ok(resync("source_changed_during_transfer"));
            }
        }
        let ack = input.acknowledge_through.value();
        if ack < stream.acknowledged || ack > stream.sent {
            return Ok(resync("sequence_gap"));
        }
        let applied = stream.transfer.as_ref().is_some_and(|tx| tx.may_have_applied(ack));
        let expected = if applied {
            stream.transfer.as_ref().map(Transfer::applied_version)
        } else if let Some(transfer) = &stream.transfer {
            transfer.visible_base()
        } else {
            stream.ready.as_ref().map(|v| v.version.graph)
        };
        if input.base_graph_revision.map(GraphCounter::value) != expected {
            return Ok(resync("base_graph_revision_mismatch"));
        }
        stream.acknowledged = ack;
        if applied {
            stream.ready = stream.transfer.take().map(Transfer::finish);
        }
        if stream.transfer.is_none() {
            if stream.ready.as_ref().is_some_and(|ready| self.projection_current(ready, projects)) {
                return Ok(GraphPull { envelopes: Vec::new(), resync: None });
            }
            let view = self.canvas_view(stream.open.workspace_id, projects)?;
            // A busy Vault leaves notes out of the view; publishing it would clear them from
            // the canvas until the next pull. Keep what the client has and ask again.
            if view.busy {
                return Ok(GraphPull { envelopes: Vec::new(), resync: None });
            }
            let snapshot = stream.snapshot(&view, projects)?;
            stream.transfer = Transfer::build(stream.ready.as_ref(), snapshot, stream.snapshot_id)?;
        }
        let mut envelopes = Vec::new();
        while stream.sent - stream.acknowledged < CREDIT {
            let Some(transfer) = &mut stream.transfer else { break };
            let Some(envelope) = transfer.next(stream.session, stream.sent + 1)? else { break };
            stream.sent += 1;
            envelopes.push(envelope);
        }
        Ok(GraphPull { envelopes, resync: None })
    }
}

impl Channels {
    fn get(
        &mut self,
        channel: IpcChannelId,
        session: GraphSession,
        projects: &[CanvasProject],
    ) -> Option<&mut Stream> {
        let stream = self.by_owner.get_mut(&channel)?;
        if stream.project_states != states(projects) {
            return None;
        }
        self.active(channel, session)
    }

    fn active(&mut self, channel: IpcChannelId, session: GraphSession) -> Option<&mut Stream> {
        let stream = self.by_owner.get_mut(&channel)?;
        if stream.session != session || stream.last_seen.elapsed() > SESSION_TTL {
            return None;
        }
        stream.last_seen = Instant::now();
        Some(stream)
    }
}

impl Stream {
    fn snapshot(&self, view: &CanvasView, projects: &[CanvasProject]) -> MemoryResult<Snapshot> {
        if let Some(tag) = &self.open.filter.tag_id
            && tag.starts_with("automatic:")
            && !view.pending
            && !view.nodes.values().any(|node| node.tags.iter().any(|current| &current.id == tag))
        {
            return Err(MemoryError::CanvasTagExpired { tag_id: tag.clone() });
        }
        Ok(Snapshot {
            version: Version {
                generation: view.generation,
                view: self.open.workspace_id,
                layout_generation: self.layout_generation,
                graph: 0,
                layout: 0,
            },
            rendered: projection::render(view, projects, &self.open),
            pending: view.pending,
            positions_unavailable: view.positions_unavailable,
            pins: view.pins.clone(),
            source_revision: view.revision,
            heads: view.heads.clone(),
            control_revision: view.control_revision,
            placement_settings: view.placement_settings,
        })
    }

    fn current(&self, graph_revision: GraphCounter) -> MemoryResult<&Snapshot> {
        self.ready
            .as_ref()
            .filter(|snapshot| snapshot.version.graph == graph_revision.value())
            .ok_or(MemoryError::CanvasViewChanged)
    }
}

fn states(projects: &[CanvasProject]) -> Vec<(WorkspaceId, bool, u64, String)> {
    let mut result = projects
        .iter()
        .map(|p| (p.id, p.online.is_some(), p.epoch, p.name.clone()))
        .collect::<Vec<_>>();
    result.sort_unstable();
    result
}

fn resync(reason: &str) -> GraphPull {
    GraphPull { envelopes: Vec::new(), resync: Some(reason.into()) }
}

#[cfg(test)]
mod place_tests;
#[cfg(test)]
mod tests;

use super::projection::Rendered;
use crate::{
    GraphCounter as Counter, GraphEnvelope, GraphItem, GraphPayload, GraphSession, MemoryError,
    MemoryResult,
};
use aura_domain_common::{ArtifactId, WorkspaceId};
use std::collections::{BTreeMap, VecDeque};

pub(super) const CHUNK_BYTES: usize = 256 * 1024;
pub(super) const CREDIT: u64 = 4;
const METADATA_ALLOWANCE: usize = 1024;
const MAX_TRANSACTION_BYTES: usize = 64 * 1024 * 1024;

pub(super) struct Version {
    pub generation: ArtifactId,
    pub view: Option<WorkspaceId>,
    pub layout_generation: ArtifactId,
    pub graph: u64,
    pub layout: u64,
}

pub(super) struct Snapshot {
    pub version: Version,
    pub rendered: Rendered,
    pub pending: bool,
    pub positions_unavailable: Option<&'static str>,
    pub pins: Option<String>,
    pub source_revision: u64,
    pub heads: BTreeMap<Option<WorkspaceId>, u64>,
    pub control_revision: u64,
    pub placement_settings: Option<aura_config::NativeAssociationSettings>,
}

pub(super) struct Transfer {
    target: Snapshot,
    items: VecDeque<GraphItem>,
    item_count: u32,
    emitted_bytes: usize,
    began: bool,
    snapshot_id: ArtifactId,
    id: ArtifactId,
    base: Option<u64>,
    last_sequence: Option<u64>,
}

impl Transfer {
    pub fn build(
        current: Option<&Snapshot>,
        mut target: Snapshot,
        snapshot_id: ArtifactId,
    ) -> MemoryResult<Option<Self>> {
        let next = &target.rendered;
        let previous = current.map(|current| &current.rendered);
        let mut items = Vec::new();
        if let Some(old) = previous {
            items.extend(
                old.nodes
                    .keys()
                    .filter(|id| !next.nodes.contains_key(id))
                    .map(|id| GraphItem::RemoveNode { id: *id }),
            );
            items.extend(
                old.edges
                    .keys()
                    .filter(|id| !next.edges.contains_key(id))
                    .map(|id| GraphItem::RemoveLink { id: *id }),
            );
        }
        items.extend(
            next.nodes
                .iter()
                .filter(|(id, node)| previous.and_then(|p| p.nodes.get(id)) != Some(*node))
                .map(|(_, node)| GraphItem::PutNode { node: node.clone() }),
        );
        items.extend(
            next.edges
                .iter()
                .filter(|(id, link)| previous.and_then(|p| p.edges.get(id)) != Some(*link))
                .map(|(_, link)| GraphItem::PutLink { link: link.clone() }),
        );
        let graph_changed = !items.is_empty()
            || current.is_none_or(|current| {
                current.pending != target.pending
                    || current.positions_unavailable != target.positions_unavailable
                    || current.rendered.selected != next.selected
                    || current.source_revision != target.source_revision
                    || current.heads != target.heads
            });
        let mut layout_changed = false;
        for (&id, &position) in &next.positions {
            let earlier = previous.and_then(|p| p.positions.get(&id));
            if earlier == Some(&position) {
                continue;
            }
            layout_changed = true;
            items.push(GraphItem::Position {
                id,
                position,
                expected_pin_revision: earlier.map_or(position.pin_revision, |p| p.pin_revision),
            });
        }
        if current.is_some() && !graph_changed && !layout_changed {
            return Ok(None);
        }
        target.version.graph = current.map_or(1, |c| c.version.graph + u64::from(graph_changed));
        target.version.layout = current.map_or(1, |c| c.version.layout + u64::from(layout_changed));
        items.sort_by_key(|item| match item {
            GraphItem::RemoveLink { .. } => (0, 0),
            GraphItem::RemoveNode { .. } => (1, 0),
            GraphItem::PutNode { .. } => (2, 0),
            GraphItem::Position { .. } => (3, 0),
            GraphItem::PutLink { link } => (4, link.display_tier.unwrap_or(0)),
        });
        let item_count = u32::try_from(items.len())
            .map_err(|_| MemoryError::Invalid("canvas transaction item count"))?;
        Ok(Some(Self {
            target,
            items: items.into(),
            item_count,
            emitted_bytes: 0,
            began: false,
            snapshot_id,
            id: ArtifactId::new(),
            base: current.map(|s| s.version.graph),
            last_sequence: None,
        }))
    }

    pub fn visible_base(&self) -> Option<u64> {
        self.base
    }

    pub fn may_have_applied(&self, acknowledged: u64) -> bool {
        self.last_sequence.is_some_and(|last| acknowledged >= last)
    }

    pub fn current_at(&self, heads: &BTreeMap<Option<WorkspaceId>, u64>, controls: u64) -> bool {
        self.target.control_revision == controls
            && self.target.heads.iter().all(|(id, rev)| heads.get(id) == Some(rev))
    }

    pub fn applied_version(&self) -> u64 {
        self.target.version.graph
    }

    pub fn finish(self) -> Snapshot {
        self.target
    }

    pub fn next(
        &mut self,
        session: GraphSession,
        sequence: u64,
    ) -> MemoryResult<Option<GraphEnvelope>> {
        if self.last_sequence.is_some() {
            return Ok(None);
        }
        let payload = if !std::mem::replace(&mut self.began, true) {
            GraphPayload::Begin {
                pending: self.target.pending,
                positions_unavailable: self.target.positions_unavailable.map(str::to_owned),
                selected: self.target.rendered.selected,
                item_count: self.item_count,
            }
        } else if self.items.is_empty() {
            self.last_sequence = Some(sequence);
            GraphPayload::End { item_count: self.item_count }
        } else {
            self.chunk()?
        };
        Ok(Some(GraphEnvelope {
            schema_version: 2,
            view_id: self.target.version.view,
            session,
            sequence: Counter::new(sequence),
            graph_generation: self.target.version.generation,
            layout_generation: self.target.version.layout_generation,
            graph_revision: Counter::new(self.target.version.graph),
            layout_revision: Counter::new(self.target.version.layout),
            base_graph_revision: self.base.map(Counter::new),
            snapshot_id: self.snapshot_id,
            transaction_id: self.id,
            payload,
        }))
    }

    fn chunk(&mut self) -> MemoryResult<GraphPayload> {
        let mut items = Vec::new();
        let mut used = METADATA_ALLOWANCE;
        while let Some(item) = self.items.front() {
            let len = serde_json::to_vec(item)
                .map_err(|_| MemoryError::Invalid("canvas transaction encoding"))?
                .len()
                + 1;
            if len + METADATA_ALLOWANCE > CHUNK_BYTES
                || self.emitted_bytes + len > MAX_TRANSACTION_BYTES
            {
                return Err(MemoryError::Invalid("canvas transfer size exceeded; narrow the view"));
            }
            if used + len > CHUNK_BYTES {
                break;
            }
            used += len;
            self.emitted_bytes += len;
            items.push(self.items.pop_front().expect("queued graph item"));
        }
        Ok(GraphPayload::Chunk { items })
    }
}

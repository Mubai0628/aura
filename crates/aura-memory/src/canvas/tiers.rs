use super::{CanvasCrossPair, Edge, Relation, stream::projection::note_id};
use crate::GraphNodeId;
use aura_domain_common::WorkspaceId;
use aura_memory_association_core::{VisibilityTiers, visibility_tiers};
use std::collections::{BTreeMap, BTreeSet};

pub(super) struct PublishedTiers {
    pub revision: u64,
    pub tiers: VisibilityTiers<GraphNodeId>,
}

impl PublishedTiers {
    pub fn build(
        revision: u64,
        edges: &[Edge],
        cross: &BTreeMap<WorkspaceId, Vec<CanvasCrossPair>>,
        global: bool,
    ) -> Self {
        let mut automatic = BTreeMap::<(GraphNodeId, GraphNodeId), f64>::new();
        let mut explicit = BTreeSet::new();
        let mut visit = |edge: &Edge, b: Option<GraphNodeId>| {
            let Some(a) = note_id(&edge.pair.0) else { return };
            let Some(b) = b.or_else(|| note_id(&edge.pair.1)) else { return };
            let pair = (a.min(b), a.max(b));
            if !edge.explicit.is_empty() {
                explicit.insert(pair);
            }
            if let Some(facet) = edge.auto.get(&Relation::Association) {
                let score = f64::from(facet.weighted);
                automatic.entry(pair).and_modify(|q| *q = q.max(score)).or_insert(score);
            }
        };
        for edge in edges {
            visit(edge, None);
        }
        if global {
            for (&workspace_id, edges) in cross {
                for pair in edges.iter().filter(|p| p.active) {
                    visit(&pair.edge, Some(GraphNodeId::Workspace { workspace_id }));
                }
            }
        }
        let automatic =
            automatic.into_iter().map(|((a, b), score)| (a, b, score)).collect::<Vec<_>>();
        let explicit = explicit.into_iter().collect::<Vec<_>>();
        Self { revision, tiers: visibility_tiers(&automatic, &explicit) }
    }
}

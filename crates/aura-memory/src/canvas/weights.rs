use crate::GraphWeight;
use aura_memory_association_core::{
    FrozenConfig,
    weights::{self, NewerEvidence, SourceArchive, SourceState, WeightInput},
};
use aura_memory_canvas_core::{Edge, NoteKey, Relation};
use std::collections::BTreeMap;

use super::{
    control::Shard, native_history::StatementChange, source::Record, stream::projection::note_id,
};
use crate::{GraphLinkId, GraphNodeId};
use aura_domain_common::WorkspaceId;

pub(super) struct Weight {
    pub public: GraphWeight,
    intrinsic_association: f64,
    archive: f64,
}

pub(super) fn derive<'a>(
    records: &BTreeMap<&NoteKey, &Record>,
    reference: impl Iterator<Item = Edge>,
    candidates: impl Iterator<Item = (&'a NoteKey, &'a NoteKey, f64)>,
    archives: &BTreeMap<String, SourceState>,
    evaluation_day: i64,
    controls: &BTreeMap<Option<WorkspaceId>, &Shard>,
) -> BTreeMap<NoteKey, Weight> {
    let mut by_node = BTreeMap::<_, (usize, f64)>::new();
    let mut inferred = BTreeMap::<_, f64>::new();
    for (old, new, value) in candidates {
        if records.contains_key(old) && records.contains_key(new) {
            inferred.entry(old).and_modify(|w| *w = w.max(value)).or_insert(value);
        }
    }
    for edge in reference {
        if !records.contains_key(&edge.pair.0) || !records.contains_key(&edge.pair.1) {
            continue;
        }
        if let Some(auto) = edge.auto.get(&Relation::Association) {
            for key in [edge.pair.0, edge.pair.1] {
                let (degree, strength) = by_node.entry(key).or_default();
                *degree += 1;
                *strength += f64::from(auto.core);
            }
        }
    }
    let active_changes = active_statement_changes(records, controls);
    records
        .values()
        .filter_map(|row| {
            let note = &row.note;
            let (degree, strength) = by_node.get(&note.key).copied().unwrap_or_default();
            let source = note
                .sources
                .iter()
                .enumerate()
                .map(|(index, id)| SourceArchive {
                    session_id: index as u64,
                    state: archives.get(id).copied().unwrap_or(SourceState::Unknown),
                })
                .collect::<Vec<_>>();
            let content_modified_day =
                row.updated_at.map(|time| time.value().unix_timestamp().div_euclid(86_400));
            let receipt = note_id(&note.key).and_then(|node| match node {
                GraphNodeId::Global { memory_id } => {
                    controls.get(&None)?.direct_days.get(&memory_id)
                }
                GraphNodeId::Project { workspace_id, memory_id } => {
                    controls.get(&Some(workspace_id))?.direct_days.get(&memory_id)
                }
                GraphNodeId::Workspace { .. } => None,
            });
            let events = receipt
                .into_iter()
                .flatten()
                .map(|&day| weights::RecallEvent { day, direct: true })
                .collect::<Vec<_>>();
            let explicit = note_id(&note.key)
                .is_some_and(|id| active_changes.values().any(|action| action.old == id));
            let weight = weights::calculate(
                &WeightInput {
                    evaluation_day,
                    created_day: note.day,
                    content_modified_day,
                    reference_degree: degree,
                    reference_mean_strength: if degree == 0 {
                        0.0
                    } else {
                        strength / degree as f64
                    },
                    recall_events: &events,
                    sources: &source,
                    newer: if explicit {
                        NewerEvidence::ExplicitChange
                    } else {
                        inferred.get(&note.key).map_or(NewerEvidence::None, |strength| {
                            NewerEvidence::Inferred { strength: *strength }
                        })
                    },
                    historical_query: false,
                    eligible: note.active,
                    always_include: row.standing,
                },
                FrozenConfig::embedded().weights(),
            )
            .ok()?;
            Some((
                note.key.clone(),
                Weight {
                    public: GraphWeight {
                        display: weight.display_weight,
                        recall: weight.recall_weight,
                        archive_factor: weight.archive_factor,
                        statement_factor: weight.revision_factor,
                        reference_neighbors: degree as u32,
                        archived_sources: weight.archived_sources as u32,
                        unknown_sources: weight.unknown_sources as u32,
                        usage_history_missing: events.is_empty(),
                        effective_recall_days: weight.effective_recall_days as u32,
                    },
                    intrinsic_association: weight.unarchived_association_factor,
                    archive: weight.archive_factor,
                },
            ))
        })
        .collect()
}

pub(super) fn active_statement_changes<'a>(
    rows: &BTreeMap<&NoteKey, &Record>,
    controls: &BTreeMap<Option<WorkspaceId>, &'a Shard>,
) -> BTreeMap<GraphLinkId, &'a StatementChange> {
    let active = rows
        .values()
        .filter(|row| row.note.active)
        .filter_map(|row| Some((note_id(&row.note.key)?, row.note.content_hash.as_str())))
        .collect::<BTreeMap<_, _>>();
    controls
        .values()
        .flat_map(|shard| &shard.statement_changes)
        .filter(|action| {
            active.get(&action.old) == Some(&action.shown_old_hash.as_str())
                && active.get(&action.new) == Some(&action.committed_new_hash.as_str())
        })
        .map(|record| (record.link(), record))
        .collect()
}

pub(super) fn apply(mut edge: Edge, weights: &BTreeMap<NoteKey, Weight>) -> Edge {
    if let Some(facet) = edge.auto.get_mut(&Relation::Association)
        && let (Some(left), Some(right)) = (weights.get(&edge.pair.0), weights.get(&edge.pair.1))
    {
        let base = f64::from(facet.core)
            * (left.intrinsic_association * right.intrinsic_association).sqrt();
        let threshold = if facet.retained { facet.exit } else { facet.enter };
        let projected = weights::archive_project(
            base >= threshold,
            base,
            left.archive,
            right.archive,
            facet.exit,
        );
        if let Ok((true, score)) = projected {
            let q = score as f32;
            let context: f32 =
                facet.context.iter().zip([0.15, 0.35, 0.20, 0.30]).map(|(c, w)| c * w).sum();
            facet.weighted = q;
            facet.strength = q + (1.0 - q) * 0.12 * context;
        } else {
            edge.auto.clear();
        }
    }
    edge
}

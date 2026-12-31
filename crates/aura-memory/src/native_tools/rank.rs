use super::{retrieval::current_neighbor, *};
use crate::{
    canvas::{CanvasView, NoteKey},
    recall::{ASSOCIATION_MAX_CANDIDATES, RecallHit},
};
use aura_memory_association_core::{
    FrozenConfig,
    index::Key,
    retrieval::{DirectHit, RelatedHit, RetrievalConfig, rank},
    text::strip_managed_wikilink_lines,
};
use aura_persistence_v2::retrieval::QueryTerms;
use std::{collections::BTreeMap, sync::Arc};

impl MemoryService {
    pub fn augment_native_recall(
        &self,
        workspace_id: WorkspaceId,
        vaults: &[Arc<Vault>],
        query: &str,
        hits: &mut Vec<RecallHit>,
    ) {
        let policy = self.native_association_settings();
        if (!policy.associated_recall && !policy.weighted_recall) || hits.is_empty() {
            return;
        }
        let workspace = vaults
            .iter()
            .find(|v| v.scope() == (VaultScope::Project { workspace_id }))
            .and_then(|vault| vault.root().parent())
            .map(|root| MemoryWorkspace { workspace_id, root: root.to_owned() });
        let project = workspace
            .as_ref()
            .and_then(|workspace| self.request_native_view(Some(workspace_id), Some(workspace)));
        let global_allowed = vaults.iter().any(|vault| vault.scope() == VaultScope::Global);
        let global = global_allowed.then(|| self.request_native_view(None, None)).flatten();
        let views = [project.as_ref(), global.as_ref()].into_iter().flatten().collect::<Vec<_>>();
        #[cfg(any(test, feature = "test-fixtures"))]
        if views.iter().any(|view| view.busy) {
            crate::search_probe::mark("view_busy");
        }
        if views.is_empty() {
            return;
        }

        let open = vaults.iter().map(|v| (v.identity(), v.as_ref())).collect::<BTreeMap<_, _>>();
        let maximum = hits.iter().map(|hit| hit.note.score).fold(0.0, f64::max).max(f64::EPSILON);
        let mut notes = BTreeMap::new();
        let take_key = |index| Key { vault: 0, id: index as u64 };
        let direct = hits
            .iter()
            .enumerate()
            .filter_map(|(index, hit)| {
                let vault = *open.get(hit.vault_id.as_str())?;
                let subject = views[0].key_for(vault, hit.note.metadata.id);
                let key = take_key(index);
                notes.insert(subject.clone(), (key, hit.clone()));
                Some(DirectHit {
                    key,
                    relevance: hit.note.score / maximum,
                    weight: weight(&views, &subject, &hit.note.hash),
                })
            })
            .collect::<Vec<_>>();
        if direct.len() != hits.len() {
            return;
        }
        let settings = RetrievalConfig {
            keep: ASSOCIATION_MAX_CANDIDATES,
            // Edge-specific admission is checked below.
            ..FrozenConfig::embedded().retrieval(
                0.0,
                policy.weighted_recall,
                policy.associated_recall,
            )
        };
        let mut outgoing = Vec::new();
        if policy.associated_recall {
            let Ok(seeds) = rank(&direct, &[], settings) else {
                return;
            };
            let terms = QueryTerms::new(query);
            let by_key = notes
                .iter()
                .map(|(note, (key, hit))| (*key, (note.clone(), hit.note.hash.clone())))
                .collect::<BTreeMap<_, _>>();
            for seed in seeds.iter().take(2) {
                let (subject, hash) = &by_key[&seed.key];
                for view in &views {
                    if view.nodes.get(subject).is_none_or(|node| node.content_hash != *hash) {
                        continue;
                    }
                    for (other, edge) in view.associations(subject) {
                        if f64::from(edge.weighted) < edge.enter || outgoing.len() >= 768 {
                            continue;
                        }
                        let Some(vault) = open.get(other.vault.as_str()) else {
                            continue;
                        };
                        let key = take_key(notes.len());
                        let (target, related, target_weight) =
                            if let Some((existing, hit)) = notes.get(other) {
                                if !hit.associated {
                                    continue;
                                }
                                (*existing, hit.clone(), weight(&views, other, &hit.note.hash))
                            } else {
                                let Some((_, note)) = current_neighbor(vault, other, view) else {
                                    continue;
                                };
                                let title = note.note.title();
                                let (body, _) = strip_managed_wikilink_lines(&note.note.body);
                                let relevance = terms.match_fraction(&title, &body);
                                if relevance < settings.min_query_relevance {
                                    continue;
                                }
                                let target_weight = weight(&views, other, &note.hash);
                                let hit = RecallHit {
                                    vault_id: vault.identity().into(),
                                    note: MemorySearchHit {
                                        scope: vault.scope().scope(),
                                        path: note.path.as_str().into(),
                                        metadata: note.note.metadata,
                                        title,
                                        hash: note.hash,
                                        excerpt: body.chars().take(480).collect(),
                                        score: relevance,
                                    },
                                    semantic_similarity: None,
                                    associated: true,
                                };
                                notes.insert(other.clone(), (key, hit.clone()));
                                (key, hit, target_weight)
                            };
                        outgoing.push(RelatedHit {
                            seed: seed.key,
                            key: target,
                            association: f64::from(edge.weighted),
                            query_relevance: related.note.score,
                            weight: target_weight,
                            hidden: false,
                            eligible: true,
                        });
                    }
                }
            }
        }
        let Ok(ranked) = rank(&direct, &outgoing, settings) else {
            return;
        };
        let mut by_key = notes.into_values().collect::<BTreeMap<_, _>>();
        *hits = ranked
            .into_iter()
            .filter_map(|hit| {
                let mut row = by_key.remove(&hit.key)?;
                row.note.score = hit.score * maximum;
                Some(row)
            })
            .collect();
    }
}

fn weight(views: &[&CanvasView], key: &NoteKey, hash: &str) -> f64 {
    views
        .iter()
        .filter_map(|view| view.nodes.get(key))
        .find(|node| node.content_hash == hash)
        .and_then(|node| node.weight.as_ref())
        .map_or(1.0, |weight| weight.recall)
}

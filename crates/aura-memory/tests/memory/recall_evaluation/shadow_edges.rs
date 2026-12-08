use super::candidates::{Candidate, EvalVault};
use aura_memory::MemoryDocument;
use aura_persistence_v2::{memory::RankedCandidate, retrieval::QueryTerms};
use std::collections::{BTreeMap, BTreeSet};

const TRY_CANDIDATES: usize = 32;
const MAX_EDGES: usize = 8;
const NEW_EDGE: f64 = 0.40;
const KEEP_EDGE: f64 = 0.30;

#[derive(Clone)]
struct Edge {
    source_hash: String,
    target: RankedCandidate,
    overlap: f64,
}

#[derive(Default)]
pub(super) struct Shadow {
    by_source: BTreeMap<String, Vec<Edge>>,
}

impl Shadow {
    pub(super) fn record_write(&mut self, vault: &EvalVault<'_>, source: &str) {
        let note = vault.read(source);
        let terms = QueryTerms::new(&primary_text(&note.note));
        let source_words = words(&note.note);
        if terms.is_empty() || source_words.is_empty() {
            self.by_source.remove(source);
            return;
        }
        let existing = self.by_source.get(source);
        let mut edges = vault
            .index
            .ranked_candidates(&Default::default(), &terms, TRY_CANDIDATES)
            .expect("write-time neighbors")
            .into_iter()
            .filter_map(|target| {
                if target.path == source {
                    return None;
                }
                let target_note = vault.read(&target.path);
                assert_eq!(target_note.hash, target.hash);
                let target_words = words(&target_note.note);
                let overlap = source_words.intersection(&target_words).count() as f64
                    / source_words.union(&target_words).count() as f64;
                let already_linked = existing
                    .is_some_and(|edges| edges.iter().any(|edge| edge.target.path == target.path));
                accepts(overlap, already_linked).then(|| Edge {
                    source_hash: note.hash.clone(),
                    target,
                    overlap,
                })
            })
            .collect::<Vec<_>>();
        edges.sort_by(|a, b| {
            b.overlap.total_cmp(&a.overlap).then_with(|| a.target.path.cmp(&b.target.path))
        });
        edges.truncate(MAX_EDGES);
        self.by_source.insert(source.into(), edges);
    }

    pub(super) fn targets(
        &self,
        vault: &EvalVault<'_>,
        source: &RankedCandidate,
    ) -> Vec<RankedCandidate> {
        if !vault.current(&source.path, &source.hash) {
            return Vec::new();
        }
        self.by_source
            .get(&source.path)
            .into_iter()
            .flatten()
            .filter_map(|edge| {
                if edge.source_hash != source.hash
                    || !vault.current(&edge.target.path, &edge.target.hash)
                {
                    return None;
                }
                let mut target = edge.target.clone();
                target.score = source.score * edge.overlap;
                Some(target)
            })
            .collect()
    }

    pub(super) fn extend(
        &self,
        vault: &EvalVault<'_>,
        direct: &[Candidate],
        base: &[Candidate],
    ) -> Vec<RankedCandidate> {
        let mut order = base.iter().map(|candidate| candidate.row.clone()).collect::<Vec<_>>();
        let mut seen = order.iter().map(|row| row.path.clone()).collect::<BTreeSet<_>>();
        let mut added = direct
            .iter()
            .take(3)
            .flat_map(|candidate| self.targets(vault, &candidate.row))
            .collect::<Vec<_>>();
        added.sort_by(|a, b| b.score.total_cmp(&a.score).then_with(|| a.path.cmp(&b.path)));
        for neighbor in added {
            if seen.insert(neighbor.path.clone()) {
                // Keep the first direct hit and the relative order of positional aliases.
                let at = order
                    .iter()
                    .enumerate()
                    .skip(1)
                    .find(|(_, row)| neighbor.score > row.score)
                    .map_or(order.len(), |(index, _)| index);
                order.insert(at, neighbor);
            }
        }
        order
    }

    pub(super) fn count(&self) -> usize {
        self.by_source.values().map(Vec::len).sum()
    }
}

fn accepts(overlap: f64, already_linked: bool) -> bool {
    overlap >= if already_linked { KEEP_EDGE } else { NEW_EDGE }
}

fn primary_text(note: &MemoryDocument) -> String {
    format!("{}\n{}", note.title(), note.body.chars().take(280).collect::<String>())
}

fn words(note: &MemoryDocument) -> BTreeSet<String> {
    let text = primary_text(note).to_lowercase();
    let mut words = text
        .split(|c: char| !c.is_alphanumeric())
        .filter(|part| part.chars().count() >= 2)
        .map(str::to_owned)
        .collect::<BTreeSet<_>>();
    for run in text.split(|c| !matches!(c, '\u{3400}'..='\u{9fff}' | '\u{20000}'..='\u{323af}')) {
        for group in run.chars().collect::<Vec<_>>().windows(2) {
            words.insert(group.iter().collect());
        }
    }
    words
}

#[test]
fn a_borderline_overlap_keeps_an_existing_edge_only() {
    let borderline = (KEEP_EDGE + NEW_EDGE) / 2.0;
    assert!(!accepts(borderline, false));
    assert!(accepts(borderline, true));
    assert!(!accepts(KEEP_EDGE - 0.01, true));
    assert!(accepts(NEW_EDGE, false));
}

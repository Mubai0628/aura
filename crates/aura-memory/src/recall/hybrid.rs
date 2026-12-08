use super::{Candidate, Reader, RecallFailure, failed};
use crate::{MemorySearch, semantic::SemanticRecall};
use std::collections::{BTreeMap, btree_map::Entry};

struct Fusion {
    candidate: Candidate,
    rank_points: f64,
    lexical_rank: usize,
}

pub(super) fn fuse(
    readers: &mut [Reader<'_>],
    request: &MemorySearch,
    limit: usize,
    lexical: Vec<Candidate>,
    semantic: Option<&SemanticRecall>,
    failures: &mut Vec<RecallFailure>,
    elapsed: &mut std::time::Duration,
) -> Vec<Candidate> {
    let Some(semantic) = semantic.filter(|semantic| !semantic.hits.is_empty()) else {
        return lexical;
    };
    let start = std::time::Instant::now();
    let fused = fuse_rankings(readers, request, limit, lexical, semantic, failures);
    *elapsed += start.elapsed();
    fused
}

fn fuse_rankings(
    readers: &mut [Reader<'_>],
    request: &MemorySearch,
    limit: usize,
    lexical: Vec<Candidate>,
    semantic: &SemanticRecall,
    failures: &mut Vec<RecallFailure>,
) -> Vec<Candidate> {
    let profile = semantic.profile.expect("ranked hits have a calibrated profile");
    let points = |rank| 1.0 / (profile.rrf_k as f64 + rank as f64 + 1.0);
    let mut found = BTreeMap::new();
    for (rank, candidate) in lexical.iter().cloned().enumerate() {
        found.insert(
            (candidate.slot, candidate.ranked.path.clone()),
            Fusion { candidate, rank_points: points(rank), lexical_rank: rank },
        );
    }
    let mut accepted = 0;
    for hit in &semantic.hits {
        let reader = &mut readers[hit.slot];
        if reader.failed {
            continue;
        }
        match found.entry((hit.slot, hit.path.clone())) {
            Entry::Occupied(mut entry) if entry.get().candidate.ranked.hash == hit.revision => {
                let existing = entry.get_mut();
                existing.rank_points += points(accepted);
                existing.candidate.semantic_similarity = Some(hit.cosine);
            }
            Entry::Occupied(_) => continue,
            Entry::Vacant(entry) => {
                match reader.index.semantic_candidate(request, &hit.path, &hit.revision) {
                    Ok(Some(ranked)) => {
                        entry.insert(Fusion {
                            candidate: Candidate {
                                slot: hit.slot,
                                ranked,
                                semantic_similarity: Some(hit.cosine),
                            },
                            rank_points: points(accepted),
                            lexical_rank: usize::MAX,
                        });
                    }
                    Ok(None) => continue,
                    Err(error) => {
                        failed(reader, error.into(), failures);
                        continue;
                    }
                }
            }
        }
        accepted += 1;
        if accepted == limit {
            break;
        }
    }
    if accepted == 0 {
        return lexical;
    }
    let mut found = found.into_values().collect::<Vec<_>>();
    found.sort_by(|a, b| {
        b.rank_points
            .total_cmp(&a.rank_points)
            .then(a.lexical_rank.cmp(&b.lexical_rank))
            .then(a.candidate.slot.cmp(&b.candidate.slot))
            .then(a.candidate.ranked.path.cmp(&b.candidate.ranked.path))
    });
    found.into_iter().map(|item| item.candidate).collect()
}

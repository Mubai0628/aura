use super::*;
use aura_memory::semantic::SegmentAggregation;
use std::cmp::Ordering;

pub(super) fn grid() -> impl Iterator<Item = HybridProfile> {
    (20..=96).step_by(2).flat_map(|threshold| {
        [60, 20, 100].into_iter().flat_map(move |rrf_k| {
            [SegmentAggregation::Maximum, SegmentAggregation::MeanVector].into_iter().map(
                move |aggregation| HybridProfile {
                    minimum_cosine: threshold as f32 / 100.0,
                    rrf_k,
                    aggregation,
                },
            )
        })
    })
}

type Rank = (usize, usize, usize, usize);

fn compare(a: &(HybridProfile, Rank), b: &(HybridProfile, Rank)) -> Ordering {
    let (_, (evidence_a, noise_a, returned_a, recall6_a)) = a;
    let (_, (evidence_b, noise_b, returned_b, recall6_b)) = b;
    evidence_a
        .cmp(evidence_b)
        .then_with(|| (noise_b * returned_a).cmp(&(noise_a * returned_b)))
        .then_with(|| recall6_a.cmp(recall6_b))
        .then_with(|| (a.0.rrf_k == 60).cmp(&(b.0.rrf_k == 60)))
        .then_with(|| {
            (a.0.aggregation == SegmentAggregation::Maximum)
                .cmp(&(b.0.aggregation == SegmentAggregation::Maximum))
        })
}

pub(super) fn choose(mut rows: Vec<(HybridProfile, Rank)>) -> Option<HybridProfile> {
    let best = rows.iter().max_by(|a, b| compare(a, b)).copied()?;
    rows.retain(|row| compare(row, &best).is_eq());
    for k in [60, 20, 100] {
        let mut tied =
            rows.iter().map(|(profile, _)| *profile).filter(|p| p.rrf_k == k).collect::<Vec<_>>();
        if tied.is_empty() {
            continue;
        }
        tied.sort_by(|a, b| a.minimum_cosine.total_cmp(&b.minimum_cosine));
        // If several plateaus survive, take the longest followed by the lowest.
        let mut spans =
            tied.chunk_by(|a, b| (b.minimum_cosine - a.minimum_cosine - 0.02).abs() < 0.0001);
        let mut longest = spans.next()?;
        for span in spans {
            if span.len() > longest.len() {
                longest = span;
            }
        }
        return Some(longest[(longest.len() - 1) / 2]);
    }
    None
}

#[test]
fn lower_median_of_best_plateau_is_selected() {
    let rows = grid()
        .filter(|p| (0.20..=0.26).contains(&p.minimum_cosine))
        .map(|p| (p, (7, 2, 11, 9)))
        .collect();
    let profile = choose(rows).expect("fixture operation");
    assert_eq!(profile.minimum_cosine, 0.22);
    assert_eq!(profile.rrf_k, 60);
    assert_eq!(profile.aggregation, SegmentAggregation::Maximum);
    assert_eq!(grid().count(), 234);
}

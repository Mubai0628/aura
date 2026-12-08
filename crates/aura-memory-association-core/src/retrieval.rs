//! A3/P14 bounded one-hop expansion. Direct search remains the primary route.
use crate::index::Key;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Debug)]
pub struct DirectHit {
    pub key: Key,
    pub relevance: f64,
    pub weight: f64,
}
#[derive(Clone, Debug)]
pub struct RelatedHit {
    pub seed: Key,
    pub key: Key,
    pub association: f64,
    pub query_relevance: f64,
    pub weight: f64,
    pub hidden: bool,
    pub eligible: bool,
}
#[derive(Clone, Debug)]
pub struct RankedHit {
    pub key: Key,
    pub score: f64,
    pub related_from: Option<Key>,
    pub association_from: Option<Key>,
}
#[derive(Clone, Copy, Debug)]
pub struct RetrievalConfig {
    pub keep: usize,
    pub protect_direct: usize,
    pub max_related: usize,
    pub min_association: f64,
    pub min_query_relevance: f64,
    pub graph_bonus: f64,
    pub weight_strength: f64,
}
impl Default for RetrievalConfig {
    fn default() -> Self {
        Self {
            keep: 3,
            protect_direct: 2,
            max_related: 1,
            min_association: 0.78,
            min_query_relevance: 0.45,
            graph_bonus: 0.08,
            weight_strength: 0.20,
        }
    }
}
pub fn rank(
    direct: &[DirectHit],
    related: &[RelatedHit],
    cfg: RetrievalConfig,
) -> Result<Vec<RankedHit>, &'static str> {
    if direct.len() > 256 || related.len() > 768 {
        return Err("retrieval input budget exceeded");
    }
    if cfg.protect_direct > cfg.keep || cfg.max_related > cfg.keep {
        return Err("invalid retrieval slots");
    }
    if [cfg.min_association, cfg.min_query_relevance, cfg.graph_bonus, cfg.weight_strength]
        .iter()
        .any(|x| !x.is_finite() || !(0.0..=1.0).contains(x))
    {
        return Err("invalid retrieval config");
    }
    let score = |r: f64, w: f64| {
        r.clamp(0., 1.) * (1. - cfg.weight_strength + cfg.weight_strength * w.clamp(0., 1.))
    };
    let mut best_direct: BTreeMap<Key, RankedHit> = BTreeMap::new();
    let mut direct_keys = BTreeSet::new();
    for d in direct {
        if !d.relevance.is_finite() || !d.weight.is_finite() {
            return Err("nonfinite direct hit");
        }
        direct_keys.insert(d.key);
        let s = score(d.relevance, d.weight);
        if best_direct.get(&d.key).is_none_or(|old| s > old.score) {
            best_direct.insert(
                d.key,
                RankedHit { key: d.key, score: s, related_from: None, association_from: None },
            );
        }
    }
    let mut base: Vec<_> = best_direct.into_values().collect();
    base.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.key.cmp(&b.key)));
    let mut result: Vec<_> = base.iter().take(cfg.protect_direct).cloned().collect();
    let locked: BTreeSet<_> = result.iter().map(|h| h.key).collect();
    let mut rest: BTreeMap<Key, RankedHit> =
        base.into_iter().skip(cfg.protect_direct).map(|h| (h.key, h)).collect();
    for r in related {
        if cfg.max_related == 0 {
            break;
        }
        if r.hidden || !r.eligible || !direct_keys.contains(&r.seed) || locked.contains(&r.key) {
            continue;
        }
        if [r.association, r.query_relevance, r.weight].iter().any(|x| !x.is_finite()) {
            return Err("nonfinite related hit");
        }
        if r.association < cfg.min_association || r.query_relevance < cfg.min_query_relevance {
            continue;
        }
        let s = (score(r.query_relevance, r.weight)
            + cfg.graph_bonus * r.association.clamp(0., 1.))
        .min(1.);
        let h = RankedHit {
            key: r.key,
            score: s,
            related_from: if direct_keys.contains(&r.key) { None } else { Some(r.seed) },
            association_from: Some(r.seed),
        };
        if rest.get(&r.key).is_none_or(|old| s > old.score) {
            rest.insert(r.key, h);
        }
    }
    let mut rest: Vec<_> = rest.into_values().collect();
    rest.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.key.cmp(&b.key)));
    let mut expanded = 0;
    for h in rest {
        if result.len() >= cfg.keep {
            break;
        }
        if h.related_from.is_some() {
            if expanded >= cfg.max_related {
                continue;
            }
            expanded += 1;
        }
        result.push(h);
    }
    Ok(result)
}
#[cfg(test)]
mod tests {
    use super::*;
    fn k(id: u64) -> Key {
        Key { vault: 1, id }
    }
    #[test]
    fn hidden_ineligible_and_unrelated_are_not_injected() {
        let d = vec![
            DirectHit { key: k(1), relevance: 0.8, weight: 1. },
            DirectHit { key: k(2), relevance: 0.7, weight: 1. },
            DirectHit { key: k(3), relevance: 0.6, weight: 1. },
        ];
        let r = RelatedHit {
            seed: k(1),
            key: k(4),
            association: 0.99,
            query_relevance: 0.9,
            weight: 1.,
            hidden: true,
            eligible: true,
        };
        let out = rank(&d, &[r], RetrievalConfig::default()).expect("fixture result");
        assert_eq!(out.iter().map(|x| x.key).collect::<Vec<_>>(), vec![k(1), k(2), k(3)]);
    }
    #[test]
    fn protected_direct_and_at_most_one_expansion() {
        let d = vec![
            DirectHit { key: k(1), relevance: 0.8, weight: 1. },
            DirectHit { key: k(2), relevance: 0.7, weight: 1. },
            DirectHit { key: k(3), relevance: 0.5, weight: 1. },
        ];
        let rs: Vec<_> = (4..10)
            .map(|id| RelatedHit {
                seed: k(1),
                key: k(id),
                association: 0.9,
                query_relevance: 0.8,
                weight: 1.,
                hidden: false,
                eligible: true,
            })
            .collect();
        let out = rank(&d, &rs, RetrievalConfig::default()).expect("fixture result");
        assert_eq!(out[0].key, k(1));
        assert_eq!(out[1].key, k(2));
        assert_eq!(out.iter().filter(|h| h.related_from.is_some()).count(), 1);
    }
    #[test]
    fn disabled_expansion_preserves_direct_hits_and_duplicates_use_best() {
        let d = vec![
            DirectHit { key: k(1), relevance: 0.1, weight: 1. },
            DirectHit { key: k(2), relevance: 0.7, weight: 1. },
            DirectHit { key: k(3), relevance: 0.6, weight: 1. },
            DirectHit { key: k(1), relevance: 0.9, weight: 1. },
        ];
        let rel = RelatedHit {
            seed: k(1),
            key: k(3),
            association: 0.99,
            query_relevance: 0.99,
            weight: 1.,
            hidden: false,
            eligible: true,
        };
        let out =
            rank(&d, &[rel], RetrievalConfig { max_related: 0, ..RetrievalConfig::default() })
                .expect("fixture result");
        assert_eq!(out.iter().map(|h| h.key).collect::<Vec<_>>(), vec![k(1), k(2), k(3)]);
        assert!(out.iter().all(|h| h.related_from.is_none() && h.association_from.is_none()));
    }
}

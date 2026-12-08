use crate::degree::{AutomaticEdge, ExplicitEdge, Key, Node, Policy, Scope, cap_automatic};
use std::collections::{BTreeMap, BTreeSet};

const CAPS: [usize; 3] = [2, 4, 8];

pub struct VisibilityTiers<K> {
    pub tiers: BTreeMap<(K, K), u8>,
    pub explicit_overflow: BTreeMap<K, [usize; 3]>,
}

/// Assign visibility to already verified edges of one authorized view.
pub fn visibility_tiers<K: Copy + Ord>(
    automatic: &[(K, K, f64)],
    explicit: &[(K, K)],
) -> VisibilityTiers<K> {
    let keys = automatic
        .iter()
        .flat_map(|&(left, right, _)| [left, right])
        .chain(explicit.iter().flat_map(|&(left, right)| [left, right]))
        .collect::<BTreeSet<_>>()
        .into_iter()
        .collect::<Vec<_>>();
    let id = |key: K| Key {
        vault: 0,
        id: keys.binary_search(&key).expect("registered visibility endpoint") as u64,
    };
    let nodes = keys
        .iter()
        .enumerate()
        .map(|(id, _)| Node {
            key: Key { vault: 0, id: id as u64 },
            scope: Scope::Global,
            eligible: true,
        })
        .collect::<Vec<_>>();
    let mut occupied = explicit
        .iter()
        .map(|&(left, right)| ExplicitEdge { left: id(left), right: id(right) })
        .collect::<Vec<_>>();
    let explicit_degree = cap_automatic(&nodes, &[], &occupied, Policy::default())
        .expect("unique visibility endpoints");
    let explicit_pairs = explicit_degree.explicit_pairs.into_iter().collect::<BTreeSet<_>>();
    let named_pair = |left: Key, right: Key| (keys[left.id as usize], keys[right.id as usize]);
    let ranked = automatic
        .iter()
        .filter(|&&(left, right, _)| left != right)
        .map(|&(left, right, score)| AutomaticEdge {
            left: id(left),
            right: id(right),
            score,
            user_hidden: false,
        })
        .collect::<Vec<_>>();
    let mut tiers = BTreeMap::new();
    for (index, cap) in CAPS.into_iter().enumerate() {
        let accepted = cap_automatic(
            &nodes,
            &ranked,
            &occupied,
            Policy { max_degree: cap, current_project: None },
        )
        .expect("unique visibility endpoints");
        for edge in accepted.automatic_edges {
            tiers.insert(named_pair(edge.pair.left, edge.pair.right), index as u8 + 1);
            occupied.push(ExplicitEdge { left: edge.pair.left, right: edge.pair.right });
        }
    }
    for edge in ranked {
        let pair = crate::degree::Pair::new(edge.left, edge.right);
        if (0.0..=1.0).contains(&edge.score) {
            tiers
                .entry(named_pair(pair.left, pair.right))
                .or_insert(if explicit_pairs.contains(&pair) { 1 } else { 4 });
        }
    }
    let explicit_overflow = explicit_degree
        .degrees
        .into_iter()
        .filter_map(|(key, degree)| {
            (degree.explicit > CAPS[0]).then_some((
                keys[key.id as usize],
                CAPS.map(|cap| degree.explicit.saturating_sub(cap)),
            ))
        })
        .collect();
    VisibilityTiers { tiers, explicit_overflow }
}

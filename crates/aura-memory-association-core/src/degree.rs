//! Bounded display-degree allocation over verified undirected pairs.

use std::collections::{BTreeMap, BTreeSet};

pub const ALGORITHM_VERSION: u32 = 1;

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub struct Key {
    pub vault: u64,
    pub id: u64,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Scope {
    Global,
    Project(u64),
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct Node {
    pub key: Key,
    pub scope: Scope,
    pub eligible: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct AutomaticEdge {
    pub left: Key,
    pub right: Key,
    pub score: f64,
    pub user_hidden: bool,
}
#[derive(Clone, Copy, Debug)]
pub struct ExplicitEdge {
    pub left: Key,
    pub right: Key,
}
#[derive(Clone, Copy, Debug)]
pub struct Policy {
    pub max_degree: usize,
    pub current_project: Option<u64>,
}
impl Default for Policy {
    fn default() -> Self {
        Self { max_degree: 8, current_project: None }
    }
}

#[derive(Clone, Copy, Debug, PartialEq, Eq, PartialOrd, Ord)]
pub struct Pair {
    pub left: Key,
    pub right: Key,
}
impl Pair {
    pub fn new(left: Key, right: Key) -> Self {
        if left <= right { Self { left, right } } else { Self { left: right, right: left } }
    }
}
#[derive(Clone, Copy, Debug)]
pub struct AcceptedEdge {
    pub pair: Pair,
    pub score: f64,
}
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct Degree {
    pub explicit: usize,
    pub automatic: usize,
}
impl Degree {
    pub fn total(self) -> usize {
        self.explicit + self.automatic
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct Rejections {
    pub automatic_self_loops: usize,
    pub automatic_invalid_scores: usize,
    pub automatic_missing_endpoints: usize,
    pub automatic_out_of_view: usize,
    pub automatic_hidden_declarations: usize,
    pub automatic_hidden_pairs: usize,
    pub automatic_duplicate_records: usize,
    pub automatic_already_explicit: usize,
    pub automatic_capacity_rejections: usize,
    pub explicit_self_loops: usize,
    pub explicit_missing_endpoints: usize,
    pub explicit_out_of_view: usize,
    pub explicit_duplicate_records: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct ExplicitOverflow {
    pub key: Key,
    pub explicit_degree: usize,
    pub limit: usize,
}
#[derive(Clone, Debug)]
pub struct CapResult {
    pub automatic_edges: Vec<AcceptedEdge>,
    /// Unique visible explicit NEIGHBOR pairs for degree accounting. Original
    /// wikilink direction, multiplicity and source declarations remain external
    /// and are not deleted or rewritten by this pure function.
    pub explicit_pairs: Vec<Pair>,
    pub degrees: BTreeMap<Key, Degree>,
    pub explicit_overflows: Vec<ExplicitOverflow>,
    pub rejected: Rejections,
    pub unique_automatic_candidates: usize,
    pub inspected_automatic_records: usize,
    pub inspected_explicit_records: usize,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum CapError {
    ConflictingNodeDefinition(Key),
}
impl std::fmt::Display for CapError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for CapError {}

fn allowed(node: Node, policy: Policy) -> bool {
    node.eligible
        && match node.scope {
            Scope::Global => true,
            Scope::Project(p) => policy.current_project == Some(p),
        }
}

/// Deduplicate undirected pairs by maximum finite nonnegative score, then sort
/// score descending / canonical pair ascending. Add an automatic edge iff both
/// endpoints have remaining total-neighbor capacity. User-hidden declarations
/// dominate other declarations for the same automatic pair. Explicit links
/// occupy capacity first and are never removed to make space for automation.
///
/// With E input automatic records, X explicit records and N nodes, this is a
/// GLOBAL batch: O((N+E+X) log(N+E+X)) time and O(N+E+X) memory. It does not
/// provide bounded incremental settlement. A production local-update scheduler
/// must stage/replay affected decisions or recompute this policy in a new epoch.
pub fn cap_automatic(
    nodes: &[Node],
    automatic: &[AutomaticEdge],
    explicit: &[ExplicitEdge],
    policy: Policy,
) -> Result<CapResult, CapError> {
    let mut registry = BTreeMap::new();
    for &node in nodes {
        if let Some(previous) = registry.insert(node.key, node)
            && previous != node
        {
            return Err(CapError::ConflictingNodeDefinition(node.key));
        }
    }
    let mut degrees: BTreeMap<Key, Degree> = registry
        .values()
        .filter(|n| allowed(**n, policy))
        .map(|n| (n.key, Degree::default()))
        .collect();
    let mut rejected = Rejections::default();
    let mut explicit_pairs = BTreeSet::new();
    for e in explicit {
        if e.left == e.right {
            rejected.explicit_self_loops += 1;
            continue;
        }
        let (Some(a), Some(b)) = (registry.get(&e.left), registry.get(&e.right)) else {
            rejected.explicit_missing_endpoints += 1;
            continue;
        };
        if !allowed(*a, policy) || !allowed(*b, policy) {
            rejected.explicit_out_of_view += 1;
            continue;
        }
        let pair = Pair::new(e.left, e.right);
        if !explicit_pairs.insert(pair) {
            rejected.explicit_duplicate_records += 1;
        }
    }
    for pair in &explicit_pairs {
        degrees.get_mut(&pair.left).expect("registered left endpoint").explicit += 1;
        degrees.get_mut(&pair.right).expect("registered right endpoint").explicit += 1;
    }
    let explicit_overflows = degrees
        .iter()
        .filter(|(_, d)| d.explicit > policy.max_degree)
        .map(|(&key, d)| ExplicitOverflow {
            key,
            explicit_degree: d.explicit,
            limit: policy.max_degree,
        })
        .collect();
    let mut candidate_scores: BTreeMap<Pair, f64> = BTreeMap::new();
    let mut hidden = BTreeSet::new();
    for e in automatic {
        if e.left == e.right {
            rejected.automatic_self_loops += 1;
            continue;
        }
        let (Some(a), Some(b)) = (registry.get(&e.left), registry.get(&e.right)) else {
            rejected.automatic_missing_endpoints += 1;
            continue;
        };
        if !allowed(*a, policy) || !allowed(*b, policy) {
            rejected.automatic_out_of_view += 1;
            continue;
        }
        let pair = Pair::new(e.left, e.right);
        if e.user_hidden {
            hidden.insert(pair);
            rejected.automatic_hidden_declarations += 1;
            continue;
        }
        if !e.score.is_finite() || !(0.0..=1.0).contains(&e.score) {
            rejected.automatic_invalid_scores += 1;
            continue;
        }
        let score = if e.score == 0.0 { 0.0 } else { e.score }; // +0/-0 must not change tie order.
        if let Some(old) = candidate_scores.get_mut(&pair) {
            rejected.automatic_duplicate_records += 1;
            *old = old.max(score);
        } else {
            candidate_scores.insert(pair, score);
        }
    }
    let mut candidates = Vec::new();
    for (pair, score) in candidate_scores {
        if hidden.contains(&pair) {
            rejected.automatic_hidden_pairs += 1;
            continue;
        }
        if explicit_pairs.contains(&pair) {
            rejected.automatic_already_explicit += 1;
            continue;
        }
        candidates.push(AcceptedEdge { pair, score });
    }
    candidates.sort_by(|a, b| b.score.total_cmp(&a.score).then(a.pair.cmp(&b.pair)));
    let unique_automatic_candidates = candidates.len();
    let mut selected = Vec::new();
    for e in candidates {
        if degrees[&e.pair.left].total() >= policy.max_degree
            || degrees[&e.pair.right].total() >= policy.max_degree
        {
            rejected.automatic_capacity_rejections += 1;
            continue;
        }
        degrees.get_mut(&e.pair.left).expect("registered left endpoint").automatic += 1;
        degrees.get_mut(&e.pair.right).expect("registered right endpoint").automatic += 1;
        selected.push(e);
    }
    Ok(CapResult {
        automatic_edges: selected,
        explicit_pairs: explicit_pairs.into_iter().collect(),
        degrees,
        explicit_overflows,
        rejected,
        unique_automatic_candidates,
        inspected_automatic_records: automatic.len(),
        inspected_explicit_records: explicit.len(),
    })
}

#[derive(Clone, Copy, Debug)]
pub struct GraphSummary {
    pub nodes: usize,
    pub unique_pairs: usize,
    pub mean_degree: f64,
    pub maximum_degree: usize,
    pub isolated_nodes: usize,
    pub largest_component_nodes: usize,
    pub largest_component_fraction: f64,
}
pub fn graph_summary(result: &CapResult) -> GraphSummary {
    let indices: BTreeMap<Key, usize> =
        result.degrees.keys().enumerate().map(|(i, &key)| (key, i)).collect();
    let n = indices.len();
    let mut parent: Vec<_> = (0..n).collect();
    let mut size = vec![1usize; n];
    fn root(parent: &mut [usize], mut x: usize) -> usize {
        while parent[x] != x {
            parent[x] = parent[parent[x]];
            x = parent[x];
        }
        x
    }
    for pair in
        result.explicit_pairs.iter().copied().chain(result.automatic_edges.iter().map(|e| e.pair))
    {
        let (mut x, mut y) =
            (root(&mut parent, indices[&pair.left]), root(&mut parent, indices[&pair.right]));
        if x != y {
            if size[x] < size[y] {
                std::mem::swap(&mut x, &mut y)
            }
            parent[y] = x;
            size[x] += size[y];
        }
    }
    let edges = result.explicit_pairs.len() + result.automatic_edges.len();
    let largest = size.iter().copied().max().unwrap_or(0);
    GraphSummary {
        nodes: n,
        unique_pairs: edges,
        mean_degree: if n > 0 { 2.0 * edges as f64 / n as f64 } else { 0.0 },
        maximum_degree: result.degrees.values().map(|d| d.total()).max().unwrap_or(0),
        isolated_nodes: result.degrees.values().filter(|d| d.total() == 0).count(),
        largest_component_nodes: largest,
        largest_component_fraction: if n > 0 { largest as f64 / n as f64 } else { 0.0 },
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    fn key(id: u64) -> Key {
        Key { vault: 1, id }
    }
    fn nodes(n: u64) -> Vec<Node> {
        (0..n).map(|id| Node { key: key(id), scope: Scope::Global, eligible: true }).collect()
    }
    fn edge(a: u64, b: u64, score: f64) -> AutomaticEdge {
        AutomaticEdge { left: key(a), right: key(b), score, user_hidden: false }
    }
    fn selected(r: &CapResult) -> Vec<Pair> {
        r.automatic_edges.iter().map(|e| e.pair).collect()
    }

    #[test]
    fn star_hub_obeys_hard_eight_neighbor_limit() {
        let edges: Vec<_> = (1..=20).map(|i| edge(0, i, 1.0 - i as f64 / 100.0)).collect();
        let r = cap_automatic(&nodes(21), &edges, &[], Policy::default()).expect("fixture result");
        assert_eq!(r.automatic_edges.len(), 8);
        assert_eq!(r.degrees[&key(0)].total(), 8);
        assert!(r.degrees.values().all(|d| d.total() <= 8));
        assert_eq!(r.rejected.automatic_capacity_rejections, 12);
        assert_eq!(r.automatic_edges.last().expect("fixture result").pair.right, key(8));
    }
    #[test]
    fn undirected_duplicates_keep_only_the_best_score() {
        let r = cap_automatic(
            &nodes(2),
            &[edge(0, 1, 0.6), edge(1, 0, 0.9), edge(0, 1, 0.8)],
            &[],
            Policy::default(),
        )
        .expect("fixture result");
        assert_eq!(r.automatic_edges.len(), 1);
        assert_eq!(r.automatic_edges[0].score, 0.9);
        assert_eq!(r.rejected.automatic_duplicate_records, 2);
        assert_eq!(r.degrees[&key(0)].total(), 1);
    }
    #[test]
    fn equal_score_result_is_input_order_independent() {
        let mut edges: Vec<_> =
            (0..12).flat_map(|a| ((a + 1)..12).map(move |b| edge(a, b, 0.75))).collect();
        let a = cap_automatic(&nodes(12), &edges, &[], Policy::default()).expect("fixture result");
        edges.reverse();
        let b = cap_automatic(&nodes(12), &edges, &[], Policy::default()).expect("fixture result");
        edges.rotate_left(7);
        let c = cap_automatic(&nodes(12), &edges, &[], Policy::default()).expect("fixture result");
        assert_eq!(selected(&a), selected(&b));
        assert_eq!(selected(&a), selected(&c));
    }
    #[test]
    fn explicit_neighbors_occupy_capacity_and_count_once() {
        let mut explicit: Vec<_> =
            (1..=6).map(|b| ExplicitEdge { left: key(0), right: key(b) }).collect();
        explicit.push(ExplicitEdge { left: key(1), right: key(0) });
        let edges: Vec<_> = (1..=12).map(|b| edge(0, b, 0.99 - b as f64 / 100.0)).collect();
        let r = cap_automatic(&nodes(13), &edges, &explicit, Policy::default())
            .expect("fixture result");
        assert_eq!(r.explicit_pairs.len(), 6);
        assert_eq!(r.degrees[&key(0)], Degree { explicit: 6, automatic: 2 });
        assert_eq!(r.rejected.automatic_already_explicit, 6);
        assert_eq!(r.rejected.explicit_duplicate_records, 1);
        assert_eq!(r.automatic_edges[0].pair.right, key(7));
    }
    #[test]
    fn explicit_overflow_is_reported_without_deleting_user_links() {
        let explicit: Vec<_> =
            (1..=9).map(|b| ExplicitEdge { left: key(0), right: key(b) }).collect();
        let r = cap_automatic(&nodes(11), &[edge(0, 10, 1.0)], &explicit, Policy::default())
            .expect("fixture result");
        assert_eq!(r.explicit_pairs.len(), 9);
        assert!(r.automatic_edges.is_empty());
        assert_eq!(
            r.explicit_overflows,
            vec![ExplicitOverflow { key: key(0), explicit_degree: 9, limit: 8 }]
        );
        assert_eq!(r.degrees[&key(0)].automatic, 0);
    }
    #[test]
    fn invalid_scope_hidden_selfloop_and_nan_never_bypass_the_cap() {
        let mut ns = nodes(5);
        ns[3].scope = Scope::Project(99);
        ns[4].eligible = false;
        let mut hide = edge(0, 1, 0.9);
        hide.user_hidden = true;
        let r = cap_automatic(
            &ns,
            &[
                edge(0, 0, 1.0),
                edge(0, 1, f64::NAN),
                edge(0, 2, 0.8),
                edge(0, 3, 0.99),
                edge(0, 4, 0.99),
                edge(0, 9, 0.99),
                edge(0, 1, 0.9),
                hide,
            ],
            &[],
            Policy::default(),
        )
        .expect("fixture result");
        assert_eq!(selected(&r), vec![Pair::new(key(0), key(2))]);
        assert_eq!(r.rejected.automatic_self_loops, 1);
        assert_eq!(r.rejected.automatic_invalid_scores, 1);
        assert_eq!(r.rejected.automatic_out_of_view, 2);
        assert_eq!(r.rejected.automatic_missing_endpoints, 1);
        assert_eq!(r.rejected.automatic_hidden_pairs, 1);
    }
    #[test]
    fn global_current_project_allowed_but_other_project_excluded() {
        let ns = vec![
            Node { key: key(0), scope: Scope::Global, eligible: true },
            Node { key: key(1), scope: Scope::Project(7), eligible: true },
            Node { key: key(2), scope: Scope::Project(8), eligible: true },
        ];
        let r = cap_automatic(
            &ns,
            &[edge(0, 1, 0.8), edge(0, 2, 0.9), edge(1, 2, 0.9)],
            &[],
            Policy { max_degree: 8, current_project: Some(7) },
        )
        .expect("fixture result");
        assert_eq!(selected(&r), vec![Pair::new(key(0), key(1))]);
        assert_eq!(r.degrees.len(), 2);
    }
    #[test]
    fn conflicting_node_metadata_fails_before_selection() {
        let mut ns = nodes(1);
        ns.push(Node { key: key(0), scope: Scope::Project(7), eligible: true });
        assert!(matches!(
            cap_automatic(&ns, &[], &[], Policy::default()),
            Err(CapError::ConflictingNodeDefinition(_))
        ));
    }
}

use crate::canvas::{
    CanvasNode, CanvasProject, CanvasView, Edge, ExplicitKind, NoteKey, Relation, Scope, radius,
};
use crate::*;
use aura_domain_common::{MemoryId, WorkspaceId};
use std::collections::{BTreeMap, BTreeSet};

pub(super) const DRAWN_EDGE_LIMIT: usize = 40_000;
const SELECTED_DRAWN_LIMIT: usize = 512;

pub(super) struct Rendered {
    pub nodes: BTreeMap<GraphNodeId, GraphNode>,
    pub positions: BTreeMap<GraphNodeId, GraphPosition>,
    pub edges: BTreeMap<GraphLinkId, GraphLink>,
    pub raw: BTreeMap<GraphLinkId, Edge>,
    pub selected: Option<GraphNodeId>,
    pub hidden_selection: Option<(GraphNodeId, String)>,
}

pub(super) fn render(
    view: &CanvasView,
    projects: &[CanvasProject],
    open: &GraphOpenRequest,
) -> Rendered {
    let filter = &open.filter;
    let query = filter.search.as_deref().unwrap_or_default().trim().to_lowercase();
    let mut nodes = BTreeMap::new();
    let mut positions = BTreeMap::new();
    let mut edges = BTreeMap::new();
    let mut raw = BTreeMap::new();
    for node in view.nodes.values() {
        if let Some(id) = note_id(&node.key)
            && matches_note(node, filter, &query)
        {
            let mut projected = graph_node(node, id, open.workspace_id);
            projected.pending = node.pending;
            nodes.insert(id, projected);
            positions.insert(id, node.position);
        }
    }
    for edge in &view.edges {
        let Some(a) = note_id(&edge.pair.0) else { continue };
        let Some(b) = note_id(&edge.pair.1) else { continue };
        if !nodes.contains_key(&a) || !nodes.contains_key(&b) {
            continue;
        }
        let facets = facets(edge, a, b, filter);
        if facets.is_empty() {
            continue;
        }
        let id = GraphLinkId { a, b };
        let automatic = edge.auto.get(&Relation::Association);
        edges.insert(
            id,
            GraphLink {
                id,
                facets,
                aggregate: None,
                endpoint_hashes: Some([edge.left_hash.clone(), edge.right_hash.clone()]),
                drawn: false,
                display_tier: None,
                q: automatic.map(|f| f.core),
                display_strength: automatic.map(|f| f.strength),
                degraded: automatic.is_some_and(|f| f.word_only),
            },
        );
        raw.insert(id, edge.clone());
    }
    if open.workspace_id.is_none() && filter.scope != Some(MemoryScope::Global) {
        add_projects(view, projects, filter, &query, &mut nodes, &mut positions, &mut edges);
    }
    let hidden_selection = open.selected.filter(|id| !nodes.contains_key(id)).and_then(|id| {
        view.nodes
            .values()
            .find(|node| {
                note_id(&node.key) == Some(id)
                    && (filter.history || active(node.status))
                    && (filter.project_events
                        || node.key.scope == Scope::Global
                        || node.category != "events")
            })
            .map(|node| (id, node.content_hash.clone()))
    });
    let selected = open.selected.filter(|id| {
        nodes.contains_key(id) || hidden_selection.as_ref().is_some_and(|(key, _)| key == id)
    });
    for node in nodes.values_mut() {
        node.explicit_overflow = view
            .tiers
            .as_ref()
            .and_then(|t| t.tiers.explicit_overflow.get(&node.id))
            .map(|values| values.map(count));
    }
    for link in edges.values_mut() {
        if link.facets.iter().all(|f| f.facet == GraphFacet::Association) {
            let GraphLinkId { a, b } = link.id;
            link.display_tier = Some(
                view.tiers
                    .as_ref()
                    .and_then(|t| t.tiers.tiers.get(&(a.min(b), a.max(b))))
                    .copied()
                    .unwrap_or(4),
            );
        }
    }
    let mut selected_drawn = 0;
    let mut drawn = 0;
    for with_selected in [true, false] {
        for link in edges.values_mut() {
            let is_selected = selected.is_some_and(|s| link.id.a == s || link.id.b == s);
            if is_selected != with_selected {
                continue;
            }
            link.drawn = link.display_tier.is_none()
                || (drawn < DRAWN_EDGE_LIMIT
                    && (!is_selected || selected_drawn < SELECTED_DRAWN_LIMIT));
            drawn += usize::from(link.drawn);
            selected_drawn += usize::from(link.drawn && is_selected);
            for id in [link.id.a, link.id.b] {
                if let Some(node) = nodes.get_mut(&id) {
                    node.neighbors_visible = node.neighbors_visible.saturating_add(1);
                    node.neighbors_drawn =
                        node.neighbors_drawn.saturating_add(u32::from(link.drawn));
                }
            }
        }
    }
    Rendered { nodes, positions, edges, raw, selected, hidden_selection }
}

pub(super) fn contains_placements(
    view: &CanvasView,
    projects: &[CanvasProject],
    open: &GraphOpenRequest,
    places: &[GraphPlace],
) -> bool {
    let filter = &open.filter;
    let query = filter.search.as_deref().unwrap_or_default().trim().to_lowercase();
    let note_matches = |node: &CanvasNode| matches_note(node, filter, &query);
    let mut notes = BTreeMap::<Scope, BTreeSet<String>>::new();
    let mut remaining = 0;
    for place in places {
        let (scope, id) = match place.node {
            GraphNodeId::Workspace { workspace_id } => {
                let shown = open.workspace_id.is_none()
                    && filter.scope != Some(MemoryScope::Global)
                    && projects.iter().find(|p| p.id == workspace_id).is_some_and(|project| {
                        matches_project(project, filter, &query, || {
                            view.cross.get(&workspace_id).into_iter().flatten().any(|pair| {
                                view.nodes.get(&pair.edge.pair.0).is_some_and(note_matches)
                            })
                        })
                    });
                if !shown {
                    return false;
                }
                continue;
            }
            GraphNodeId::Global { memory_id } => (Scope::Global, memory_id),
            GraphNodeId::Project { workspace_id, memory_id } => {
                (Scope::Project(workspace_id.to_string()), memory_id)
            }
        };
        notes.entry(scope).or_default().insert(id.to_string());
        remaining += 1;
    }
    if remaining == 0 {
        return true;
    }
    for node in view.nodes.values() {
        if let Some(ids) = notes.get_mut(&node.key.scope)
            && ids.contains(node.key.id.as_str())
            && note_matches(node)
        {
            ids.remove(node.key.id.as_str());
            remaining -= 1;
            if remaining == 0 {
                return true;
            }
        }
    }
    false
}

fn matches_note(node: &CanvasNode, filter: &GraphFilter, query: &str) -> bool {
    visible(node, filter) && query.split_whitespace().all(|word| node.search.contains(word))
}

fn matches_project(
    project: &CanvasProject,
    filter: &GraphFilter,
    query: &str,
    has_visible_neighbor: impl FnOnce() -> bool,
) -> bool {
    let matching_name = query.is_empty() || project.name.to_lowercase().contains(query);
    let has_note_constraints = filter.status.is_some()
        || filter.category.is_some()
        || filter.updated_since.is_some()
        || filter.updated_until.is_some();
    (matching_name && !has_note_constraints) || has_visible_neighbor()
}

fn visible(node: &CanvasNode, filter: &GraphFilter) -> bool {
    let scope =
        if node.key.scope == Scope::Global { MemoryScope::Global } else { MemoryScope::Project };
    (filter.history || active(node.status))
        && (filter.project_events || scope != MemoryScope::Project || node.category != "events")
        && filter.scope.is_none_or(|wanted| wanted == scope)
        && filter.status.is_none_or(|wanted| wanted == node.status)
        && filter.category.as_ref().is_none_or(|wanted| wanted == &node.category)
        && filter.tag_id.as_ref().is_none_or(|wanted| node.tags.iter().any(|tag| &tag.id == wanted))
        && filter.updated_since.is_none_or(|limit| node.updated_at.is_some_and(|at| at >= limit))
        && filter.updated_until.is_none_or(|limit| node.updated_at.is_some_and(|at| at <= limit))
}

fn graph_node(node: &CanvasNode, id: GraphNodeId, view: Option<WorkspaceId>) -> GraphNode {
    GraphNode {
        id,
        title: node.title.clone(),
        path: Some(node.path.clone()),
        category: Some(node.category.clone()),
        status: Some(node.status),
        updated_at: node.updated_at,
        content_hash: Some(node.content_hash.clone()),
        standing: node.standing,
        pending: node.pending,
        radius: node.radius,
        neighbors_total: count(node.degree),
        neighbors_visible: 0,
        neighbors_drawn: 0,
        dimmed: view.is_some() && node.key.scope == Scope::Global,
        offline: false,
        recovery_action: None,
        weight: node.weight.clone(),
        tags: node.tags.clone(),
        explicit_overflow: None,
    }
}

fn count(n: usize) -> u32 {
    u32::try_from(n).unwrap_or(u32::MAX)
}

fn active(status: MemoryStatus) -> bool {
    matches!(status, MemoryStatus::Active | MemoryStatus::Conflicted)
}

pub(in crate::canvas) fn note_id(key: &NoteKey) -> Option<GraphNodeId> {
    let memory_id = key.id.parse::<MemoryId>().ok()?;
    Some(match &key.scope {
        Scope::Global => GraphNodeId::Global { memory_id },
        Scope::Project(id) => GraphNodeId::Project { workspace_id: id.parse().ok()?, memory_id },
    })
}

fn facet_allowed(filter: &GraphFilter, facet: GraphFacet) -> bool {
    filter.facets.is_empty() || filter.facets.contains(&facet)
}

pub(super) fn as_relation(facet: GraphFacet) -> Option<Relation> {
    match facet {
        GraphFacet::Association => Some(Relation::Association),
        _ => None,
    }
}

fn facets(
    edge: &Edge,
    a: GraphNodeId,
    b: GraphNodeId,
    filter: &GraphFilter,
) -> Vec<GraphFacetDirection> {
    edge.auto
        .keys()
        .map(|relation| GraphFacetDirection {
            facet: match relation {
                Relation::Association => GraphFacet::Association,
            },
            from: None,
        })
        .chain(edge.explicit.iter().map(|(kind, forward)| GraphFacetDirection {
            facet: match kind {
                ExplicitKind::Related => GraphFacet::Related,
                ExplicitKind::Supersedes => GraphFacet::Supersedes,
                ExplicitKind::Conflicts => GraphFacet::Conflicts,
                ExplicitKind::Wikilink => GraphFacet::Wikilink,
                ExplicitKind::ChangedStatement => GraphFacet::ChangedStatement,
            },
            from: Some(if *forward { a } else { b }),
        }))
        .filter(|facet| facet_allowed(filter, facet.facet))
        .collect()
}

fn add_projects(
    view: &CanvasView,
    projects: &[CanvasProject],
    filter: &GraphFilter,
    query: &str,
    nodes: &mut BTreeMap<GraphNodeId, GraphNode>,
    positions: &mut BTreeMap<GraphNodeId, GraphPosition>,
    edges: &mut BTreeMap<GraphLinkId, GraphLink>,
) {
    for project in projects {
        let id = GraphNodeId::Workspace { workspace_id: project.id };
        if !matches_project(project, filter, query, || {
            view.cross
                .get(&project.id)
                .into_iter()
                .flatten()
                .any(|p| note_id(&p.edge.pair.0).is_some_and(|a| nodes.contains_key(&a)))
        }) {
            continue;
        }
        let Some(&at) = view.project_positions.get(&project.id) else { continue };
        let mut by_note = BTreeMap::<GraphNodeId, (u32, BTreeSet<GraphFacet>)>::new();
        let mut degree = 0usize;
        for pair in view.cross.get(&project.id).into_iter().flatten() {
            degree += usize::from(pair.active);
            if (pair.historical && !filter.history)
                || (pair.project_event && !filter.project_events)
            {
                continue;
            }
            let edge = &pair.edge;
            let Some(a) = note_id(&edge.pair.0).filter(|a| nodes.contains_key(a)) else {
                continue;
            };
            let Some(b) = note_id(&edge.pair.1) else {
                continue;
            };
            let visible = facets(edge, a, b, filter);
            if !visible.is_empty() {
                let (total, kinds) = by_note.entry(a).or_default();
                *total += 1;
                kinds.extend(visible.into_iter().map(|f| f.facet));
            }
        }
        let offline = project.online.is_none();
        nodes.insert(
            id,
            GraphNode {
                id,
                title: project.name.chars().take(240).collect(),
                path: None,
                category: None,
                status: None,
                updated_at: None,
                content_hash: None,
                radius: radius(degree),
                neighbors_total: count(degree),
                neighbors_visible: 0,
                neighbors_drawn: 0,
                standing: false,
                pending: view.pending_projects.contains(&project.id),
                dimmed: false,
                offline,
                recovery_action: offline.then(|| "workspace.relocate".into()),
                weight: None,
                tags: Vec::new(),
                explicit_overflow: None,
            },
        );
        positions.insert(id, at);
        for (a, (aggregate, facets)) in by_note {
            let id = GraphLinkId { a, b: id };
            edges.insert(
                id,
                GraphLink {
                    id,
                    aggregate: Some(aggregate),
                    endpoint_hashes: None,
                    drawn: false,
                    display_tier: None,
                    q: None,
                    display_strength: None,
                    degraded: false,
                    facets: facets
                        .into_iter()
                        .map(|facet| GraphFacetDirection { facet, from: None })
                        .collect(),
                },
            );
        }
    }
}

use super::*;
use crate::{MemoryStatus, canvas::CanvasNode};
use aura_domain_common::{ArtifactId, MemoryId};
use aura_memory_canvas_core::{Edge, ExplicitKind, NoteKey, Pair, Scope};

fn key(i: usize) -> NoteKey {
    NoteKey {
        scope: Scope::Global,
        vault: "fixture".into(),
        id: MemoryId::from_bytes((i as u128).to_be_bytes()).to_string(),
    }
}

fn node(i: usize) -> CanvasNode {
    CanvasNode {
        key: key(i),
        path: format!("note-{i}.md"),
        title: format!("Fixture note {i}"),
        category: "fact".into(),
        status: MemoryStatus::Active,
        updated_at: None,
        content_hash: "first".into(),
        degree: 2,
        standing: false,
        pending: false,
        radius: crate::canvas::radius(2),
        position: GraphPosition::default(),
        search: String::new(),
        weight: None,
        tags: Vec::new(),
    }
}

fn edges(n: usize) -> Vec<Edge> {
    (1..n)
        .map(|i| Edge {
            pair: Pair::new(&key(i - 1), &key(i)),
            left_hash: String::new(),
            right_hash: String::new(),
            vector_stamps: [String::new(), String::new()],
            fingerprint: String::new(),
            auto: BTreeMap::new(),
            explicit: [(ExplicitKind::Related, true)].into(),
        })
        .collect()
}

fn median(mut values: Vec<f64>) -> f64 {
    values.sort_unstable_by(f64::total_cmp);
    values.get(values.len() / 2).copied().unwrap_or(0.0)
}

fn points(nodes: &BTreeMap<NoteKey, CanvasNode>) -> BTreeMap<NoteKey, GraphPosition> {
    nodes.iter().map(|(key, node)| (key.clone(), node.position)).collect()
}

fn distance(a: GraphPosition, b: GraphPosition) -> f64 {
    (a.x - b.x).hypot(a.y - b.y)
}

fn geometry(nodes: &BTreeMap<NoteKey, CanvasNode>, links: &[Edge]) {
    let points = points(nodes);
    let n = points.len();
    let mut buckets = BTreeMap::<_, Vec<GraphPosition>>::new();
    let mut bounds = (f64::INFINITY, f64::NEG_INFINITY, f64::INFINITY, f64::NEG_INFINITY);
    for point in points.values().copied() {
        let x = (point.x / 72.0).floor() as i32;
        let y = (point.y / 72.0).floor() as i32;
        for (a, b) in (x - 1..=x + 1).flat_map(|a| (y - 1..=y + 1).map(move |b| (a, b))) {
            for other in buckets.get(&(a, b)).into_iter().flatten() {
                assert!(distance(point, *other) >= 72.0, "n={n} circles overlap");
            }
        }
        buckets.entry((x, y)).or_default().push(point);
        bounds = (
            bounds.0.min(point.x),
            bounds.1.max(point.x),
            bounds.2.min(point.y),
            bounds.3.max(point.y),
        );
    }
    if n < 4 {
        return;
    }
    // Counting the room around the outermost circles, the picture grows with the square root of
    // their number, and is somewhat wider than high like the window.
    let wanted = 120.0 * (n as f64).sqrt();
    for (side, room) in [(bounds.1 - bounds.0, 120.0), (bounds.3 - bounds.2, 86.0)] {
        let share = (side + room) / wanted;
        assert!((0.7..=1.8).contains(&share), "n={n}, side={side}, target={wanted}");
    }
    let linked =
        median(links.iter().map(|e| distance(points[&e.pair.0], points[&e.pair.1])).collect());
    let samples = (0..n).flat_map(|i| (2..=9.min(n - 2)).map(move |gap| (i, (i + gap) % n)));
    let far = median(samples.map(|(a, b)| distance(points[&key(a)], points[&key(b)])).collect());
    assert!(linked < far, "n={n}, connected median={linked}, unconnected median={far}");
}

fn view(n: usize) -> CanvasView {
    CanvasView {
        generation: ArtifactId::new(),
        revision: 1,
        pending: false,
        positions_unavailable: None,
        pins: None,
        busy: false,
        nodes: (0..n).map(|i| (key(i), node(i))).collect(),
        project_positions: BTreeMap::new(),
        edges: edges(n),
        cross: BTreeMap::new(),
        pending_projects: BTreeSet::new(),
        heads: BTreeMap::new(),
        control_revision: 0,
        placement_settings: None,
        tiers: None,
    }
}

#[test]
fn layout_density_neighborhood_and_incremental_stability_scale_to_ten_thousand() {
    for n in [1, 12, 60, 1_000, 10_000] {
        let temp = tempfile::tempdir().expect("isolated positions");
        let pin_file = temp.path().join("pins.json");
        let mut layout = Layouts::default();
        let checkpoint = temp.path().join("automatic.json");
        let mut graph = view(n);
        assert!(layout.place(&pin_file, &checkpoint, None, &mut graph, &[]));
        geometry(&graph.nodes, &graph.edges);
        let first = points(&graph.nodes);

        graph.nodes.insert(key(n), node(n));
        graph.edges = edges(n + 1);
        assert!(layout.place(&pin_file, &checkpoint, None, &mut graph, &[]));
        assert!(
            median(first.iter().map(|(k, p)| distance(*p, graph.nodes[k].position)).collect())
                <= 24.0,
            "after insert, n={n}"
        );
        let added = points(&graph.nodes);
        graph.nodes.get_mut(&key(n / 2)).expect("change a note").content_hash = "changed".into();
        assert!(layout.place(&pin_file, &checkpoint, None, &mut graph, &[]));
        let changed = key(n / 2);
        assert!(
            median(
                added
                    .iter()
                    .filter(|(k, _)| **k != changed)
                    .map(|(k, p)| distance(*p, graph.nodes[k].position))
                    .collect()
            ) <= 24.0,
            "after update, n={n}"
        );
        let updated = points(&graph.nodes);
        graph.nodes.remove(&changed);
        assert!(layout.place(&pin_file, &checkpoint, None, &mut graph, &[]));
        assert!(
            median(
                graph.nodes.iter().map(|(k, node)| distance(node.position, updated[k])).collect()
            ) <= 24.0,
            "after removal, n={n}"
        );
        let last = points(&graph.nodes);
        let mut reopened = Layouts::default();
        assert!(reopened.place(&pin_file, &checkpoint, None, &mut graph, &[]));
        assert_eq!(points(&graph.nodes), last, "restart after edits, n={n}");
    }
}

#[test]
fn a_pending_view_places_project_circles_but_only_a_settled_view_checkpoints() {
    let temp = tempfile::tempdir().expect("isolated positions");
    let pins = temp.path().join("pins.json");
    let checkpoint = temp.path().join("layout.json");
    let project =
        CanvasProject { id: WorkspaceId::new(), name: "Fixture".into(), online: None, epoch: 1 };
    let id = project.id;
    let mut layout = Layouts::default();
    let mut graph = view(12);
    graph.pending = true;
    assert!(layout.place(&pins, &checkpoint, None, &mut graph, std::slice::from_ref(&project)));
    assert!(!checkpoint.exists());
    assert!(
        graph.nodes.values().all(|n| distance(n.position, graph.project_positions[&id]) >= 72.0)
    );
    graph.pending = false;
    assert!(layout.place(&pins, &checkpoint, None, &mut graph, &[project]));
    assert!(checkpoint.is_file());
}

#[test]
fn saving_over_another_circle_does_not_move_that_circle() {
    let temp = tempfile::tempdir().expect("isolated positions");
    let pins = temp.path().join("pins.json");
    let checkpoint = temp.path().join("layout.json");
    let mut graph = view(12);
    let mut layouts = Layouts::default();
    assert!(layouts.place(&pins, &checkpoint, None, &mut graph, &[]));
    let covered = graph.nodes[&key(1)].position;
    let id = note_id(&key(0)).expect("fixture circle");
    let original_home = graph.nodes[&key(0)].position.home;
    let receipts = layouts
        .save_placements(
            &pins,
            None,
            &[GraphPlace {
                node: id,
                expected_pin_revision: GraphCounter::new(0),
                at: Some(covered.home),
                fixed: false,
            }],
        )
        .expect("save at the overlapping position");
    assert_eq!(receipts[0].position.home, original_home);
    assert!(layouts.place(&pins, &checkpoint, None, &mut graph, &[]));
    assert_eq!(graph.nodes[&key(1)].position, covered);
}

#[test]
fn new_circles_make_room_for_an_existing_placement() {
    let temp = tempfile::tempdir().expect("isolated positions");
    let pins = temp.path().join("pins.json");
    let plan = temp.path().join("plan.json");
    let checkpoint = temp.path().join("layout.json");
    let mut hypothetical = Layouts::default();
    let mut graph = view(12);
    assert!(hypothetical.place(&pins, &plan, None, &mut graph, &[]));
    graph.nodes.insert(key(12), node(12));
    graph.edges = edges(13);
    assert!(hypothetical.place(&pins, &plan, None, &mut graph, &[]));
    let obstacle = graph.nodes[&key(12)].position;

    let mut actual = Layouts::default();
    let mut graph = view(12);
    assert!(actual.place(&pins, &checkpoint, None, &mut graph, &[]));
    let id = note_id(&key(0)).expect("fixture circle");
    let receipts = actual
        .save_placements(
            &pins,
            None,
            &[GraphPlace {
                node: id,
                expected_pin_revision: GraphCounter::new(0),
                at: Some(obstacle.home),
                fixed: false,
            }],
        )
        .expect("place a circle where the new one would join");
    let blocked = receipts[0].position;
    graph.nodes.insert(key(12), node(12));
    graph.edges = edges(13);
    assert!(actual.place(&pins, &checkpoint, None, &mut graph, &[]));
    let still_placed = graph.nodes[&key(0)].position;
    assert_eq!((still_placed.x, still_placed.y), (blocked.x, blocked.y));
    assert_eq!(still_placed.pin_revision, blocked.pin_revision);
    assert!(distance(graph.nodes[&key(12)].position, blocked) >= 72.0);
}

#[test]
fn the_same_circle_keeps_independent_positions_and_revisions_in_each_view() {
    let temp = tempfile::tempdir().expect("isolated positions");
    let file = |name: &str| temp.path().join(name);
    let pins = file("pins.json");
    let first = WorkspaceId::new();
    let second = WorkspaceId::new();
    let views = [
        (None, file("global.json")),
        (Some(first), file("first.json")),
        (Some(second), file("second.json")),
    ];
    let node = note_id(&key(0)).expect("fixture circle");
    let mut layouts = Layouts::default();
    let mut saved = Vec::new();
    for (i, (scope, checkpoint)) in views.iter().enumerate() {
        let mut graph = view(1);
        assert!(layouts.place(&pins, checkpoint, *scope, &mut graph, &[]));
        assert!(!graph.nodes[&key(0)].position.placed);
        let receipts = layouts
            .save_placements(
                &pins,
                *scope,
                &[GraphPlace {
                    node,
                    expected_pin_revision: GraphCounter::new(0),
                    at: Some(GraphPoint { x: 12. + i as f64, y: 18. }),
                    fixed: i == 1,
                }],
            )
            .expect("save an independent position");
        saved.push(receipts[0].position);
    }
    let mut reopened = Layouts::default();
    for ((scope, checkpoint), expected) in views.iter().zip(saved) {
        let mut graph = view(1);
        assert!(reopened.place(&pins, checkpoint, *scope, &mut graph, &[]));
        assert_eq!(graph.nodes[&key(0)].position, expected);
    }
}

#[test]
fn clearing_the_last_pin_relays_out_without_obstacles_and_persists_clean_flag() {
    let temp = tempfile::tempdir().expect("isolated positions");
    let pins = temp.path().join("pins.json");
    let checkpoint = temp.path().join("global.json");
    let mut graph = view(12);
    let mut layouts = Layouts::default();
    assert!(layouts.place(&pins, &checkpoint, None, &mut graph, &[]));
    let id = note_id(&key(0)).expect("fixture circle");
    let other_home = graph.nodes[&key(1)].position.home;
    layouts
        .save_placements(
            &pins,
            None,
            &[GraphPlace {
                node: id,
                expected_pin_revision: GraphCounter::new(0),
                at: Some(other_home),
                fixed: false,
            }],
        )
        .expect("pin circle over another home");

    // Reopen and place with active pins so the checkpoint records `with_pins = true`.
    let mut with_pin = Layouts::default();
    let mut pinned_graph = view(12);
    assert!(with_pin.place(&pins, &checkpoint, None, &mut pinned_graph, &[]));
    // Add one node to force `lay_out` to observe the active pin and record `with_pins = true`.
    pinned_graph.nodes.insert(key(12), node(12));
    pinned_graph.edges = edges(13);
    assert!(with_pin.place(&pins, &checkpoint, None, &mut pinned_graph, &[]));
    let saved_with_pin: Checkpoint =
        persistence::read(&checkpoint).expect("read checkpoint").expect("checkpoint exists");
    assert!(saved_with_pin.with_pins);

    // Clear the pin back to automatic layout.
    with_pin
        .save_placements(
            &pins,
            None,
            &[GraphPlace {
                node: id,
                expected_pin_revision: GraphCounter::new(1),
                at: None,
                fixed: false,
            }],
        )
        .expect("clear pin");
    assert!(with_pin.place(&pins, &checkpoint, None, &mut pinned_graph, &[]));
    let saved_cleared: Checkpoint =
        persistence::read(&checkpoint).expect("read checkpoint").expect("checkpoint exists");
    assert!(!saved_cleared.with_pins);
    let clean_positions = points(&pinned_graph.nodes);

    // Reopening does not re-trigger layout once `with_pins` is false.
    let mut reopened = Layouts::default();
    let mut next_graph = view(13);
    assert!(reopened.place(&pins, &checkpoint, None, &mut next_graph, &[]));
    assert_eq!(points(&next_graph.nodes), clean_positions);
}

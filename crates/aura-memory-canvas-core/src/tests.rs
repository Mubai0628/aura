use super::*;

fn note(scope: Scope, id: &str, body: &str) -> Note {
    let mut note = Note::new(
        NoteKey { vault: format!("{scope:?}"), scope, id: id.into() },
        format!("{id}-first"),
        true,
    );
    note.extract("", body);
    note
}

fn settle(graph: &mut Projection) {
    while graph.pending() {
        let batch = graph.advance();
        assert!(batch.owners <= OWNER_BATCH);
        assert!(batch.candidates.distances <= 512);
    }
}

#[test]
fn engineering_words_and_scope_pairs_precede_context() {
    let scope = Scope::Project("x".into());
    let local = note(scope.clone(), "local", "Use `src/rulebook.rs` for exports.");
    let global = note(Scope::Global, "global", "Archive `src/rulebook.rs`.");
    let other = note(Scope::Project("y".into()), "other", "Inspect `src/rulebook.rs`.");
    let keys = (local.key.clone(), global.key.clone(), other.key.clone());
    let mut graph = Projection::new(scope, Policy::default());
    for row in [local, global, other] {
        graph.upsert(row);
    }
    settle(&mut graph);
    assert!(
        graph
            .edge(&keys.0, &keys.1)
            .expect("shared path")
            .auto
            .contains_key(&Relation::Association)
    );
    assert!(graph.edge(&keys.0, &keys.2).is_none());
}

#[test]
fn invalidation_hides_edges_before_work_and_never_revives_deleted_notes() {
    let a = note(Scope::Global, "a", "Read `src/gate.rs`.");
    let b = note(Scope::Global, "b", "Test `src/gate.rs`.");
    let (ka, kb) = (a.key.clone(), b.key.clone());
    let mut graph = Projection::new(Scope::Global, Policy::default());
    graph.upsert(a);
    graph.upsert(b);
    settle(&mut graph);
    assert_eq!(graph.degree(&ka), 1);
    graph.remove(&kb);
    assert!(graph.edge(&ka, &kb).is_none());
    assert_eq!(graph.degree(&ka), 0);
    settle(&mut graph);
    assert!(graph.edge(&ka, &kb).is_none());
}

#[test]
fn common_words_cannot_open_a_degraded_edge() {
    let a = note(Scope::Global, "a", "common database replica");
    let b = note(Scope::Global, "b", "common database replica");
    let (ka, kb) = (a.key.clone(), b.key.clone());
    let mut graph = Projection::new(Scope::Global, Policy::default());
    graph.upsert(a);
    graph.upsert(b);
    settle(&mut graph);
    assert!(graph.edge(&ka, &kb).is_none());
}

#[test]
fn ordinary_rare_switch_preserves_engineering_anchors() {
    let a = note(Scope::Global, "a", "由周岚负责画廊预算，联系 Release 小组。");
    let b = note(Scope::Global, "b", "找周岚讨论木刻，请 Release 小组校对。");
    let c = note(Scope::Global, "c", "Check `src/atlas.rs`.");
    let d = note(Scope::Global, "d", "Own `src/atlas.rs`.");
    let mut graphs = [true, false].map(|ordinary_rare_words| {
        Projection::new(Scope::Global, Policy { ordinary_rare_words, ..Policy::default() })
    });
    for graph in &mut graphs {
        for node in [&a, &b, &c, &d] {
            graph.upsert(node.clone());
        }
        settle(graph);
        assert!(graph.edge(&c.key, &d.key).is_some());
    }
    assert!(graphs[0].edge(&a.key, &b.key).is_some());
    assert!(graphs[1].edge(&a.key, &b.key).is_none());
}

#[test]
fn changing_one_word_matches_a_rebuild_at_the_same_size() {
    let a = note(Scope::Global, "a", "Use `src/report.rs`.");
    let b = note(Scope::Global, "b", "Review `src/report.rs`.");
    let c = note(Scope::Global, "c", "Go to `src/parser.rs`.");
    let mut incremental = Projection::new(Scope::Global, Policy::default());
    for row in [&a, &b, &c] {
        incremental.upsert(row.clone());
    }
    settle(&mut incremental);
    let mut updated = note(Scope::Global, "c", "Use `src/report.rs`.");
    updated.content_hash = "updated".into();
    incremental.upsert(updated.clone());
    settle(&mut incremental);
    let mut fresh = Projection::new(Scope::Global, Policy::default());
    for row in [a, b, updated] {
        fresh.upsert(row);
    }
    settle(&mut fresh);
    assert_eq!(incremental.cached_edges(), fresh.cached_edges());
}

#[test]
fn radius_is_monotone_bounded_and_keeps_singletons_visible() {
    assert_eq!(radius(0), 6.0);
    assert!(radius(2) > radius(1));
    assert_eq!(radius(64), 24.0);
    assert_eq!(radius(100_000), 24.0);
}

#[test]
fn a_df_delta_and_a_cold_rebuild_agree_outside_hysteresis() {
    fn build_note(id: &str, body: &str) -> Note {
        let key = NoteKey { scope: Scope::Global, vault: "synthetic".into(), id: id.into() };
        let mut note = Note::new(key, format!("{id}:{body}"), true);
        note.extract(id, body);
        note
    }
    fn publish(projection: &mut Projection) -> Vec<(Pair, f32)> {
        for _ in 0..128 {
            if !projection.pending() {
                return projection
                    .edges()
                    .map(|e| (e.pair.clone(), e.auto[&Relation::Association].core))
                    .collect();
            }
            projection.advance();
        }
        panic!("fixture graph remained pending");
    }
    let a = build_note("alpha", "src/shield-trace.rs records a route.");
    let b = build_note("beta", "Probe src/shield-trace.rs here.");
    let c = build_note("gamma", "A different src/readiness.rs check.");
    let d = build_note("gamma", "A more recent unrelated src/checksum.rs check.");
    let mut incremental = Projection::new(Scope::Global, Policy::default());
    for note in [a.clone(), b.clone(), c] {
        incremental.upsert(note);
    }
    assert_eq!(publish(&mut incremental).len(), 1);
    incremental.upsert(d.clone());
    let mut cold = Projection::new(Scope::Global, Policy::default());
    for note in [a, b, d] {
        cold.upsert(note);
    }
    assert_eq!(publish(&mut incremental), publish(&mut cold));
}

#[test]
fn candidate_statement_inference_survives_a_rejected_edge_and_invalidates_on_edit() {
    let profile = TopicPolicy {
        space: "deterministic-fixture".into(),
        calibration: aura_memory_association_core::Calibration {
            association_on: 1.0,
            association_off: 0.99,
            update_on: 0.70,
            cluster_join: 0.95,
        },
    };
    let semantic = |id: &str, body: &str, day: i64, unit: Vec<f32>| {
        let mut row = note(Scope::Global, id, body);
        row.day = Some(day);
        row.vector = VectorEvidence::Current {
            space: profile.space.clone(),
            revision: id.into(),
            unit: unit.clone(),
            segments: vec![Segment {
                input_hash: id.into(),
                start: 0,
                end: body.len(),
                vector: unit,
            }]
            .into(),
        };
        row
    };
    let old =
        semantic("earlier", "Read `src/opal_circuit.rs` before restarting.", 100, vec![1.0, 0.0]);
    let new = semantic(
        "recent",
        "Verify `src/opal_circuit.rs` before restarting.",
        101,
        vec![0.9, 0.19_f32.sqrt()],
    );
    let different = semantic(
        "other",
        "Verify `src/distant_circuit.rs` before restarting.",
        102,
        vec![0.9, 0.19_f32.sqrt()],
    );
    assert!(
        recommend_revision(&new, &old, &profile).expect("calibrated similarity").rank_score > 0.7
    );
    assert!(recommend_revision(&new, &different, &profile).is_none());
    let mut graph =
        Projection::new(Scope::Global, Policy { topic: Some(profile), ..Policy::default() });
    graph.upsert(old.clone());
    graph.upsert(new.clone());
    settle(&mut graph);
    assert!(graph.edge(&old.key, &new.key).is_none());
    assert!(
        graph
            .inferred_changes()
            .any(|(key, newer, strength)| key == &old.key && newer == &new.key && strength > 0.7)
    );
    let mut edited = note(Scope::Global, "recent", "Switch to an unrelated process.");
    edited.content_hash = "edited".into();
    graph.upsert(edited);
    assert!(graph.inferred_changes().next().is_none());
}

fn owners_until_settled(graph: &mut Projection) -> usize {
    let mut owners = 0;
    while graph.pending() {
        owners += graph.advance().owners;
    }
    owners
}

#[test]
fn a_new_note_rescores_only_its_dependents_until_the_common_threshold_moves() {
    let row = |i: usize| {
        note(Scope::Global, &format!("n{i:03}"), &format!("Read `src/unit_{i}.rs` today."))
    };
    let mut graph = Projection::new(Scope::Global, Policy::default());
    // 120 and 121 notes share the common-word threshold; 122 moves it.
    for i in 0..120 {
        graph.upsert(row(i));
    }
    settle(&mut graph);
    graph.upsert(row(120));
    let unrelated = owners_until_settled(&mut graph);
    assert!(unrelated <= 2, "one unrelated note rescored {unrelated} owners");
    graph.upsert(row(121));
    let refreshed = owners_until_settled(&mut graph);
    assert!(refreshed >= 120, "a threshold change rescored only {refreshed} owners");
}

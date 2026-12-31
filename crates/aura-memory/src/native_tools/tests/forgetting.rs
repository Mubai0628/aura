use super::*;
use crate::{GraphPoint, MemoryForgetAction::*, recall};

#[test]
fn model_forget_and_desktop_restore_update_current_retrieval_hints_and_canvas() {
    let f = TestMemory::new();
    let body = "# Alder register\nRelease uses src/alder_latch.rs and src/alder_calendar.rs.";
    for txt in [
        body,
        "# Adjacent record\nReferences src/alder_latch.rs and src/alder_calendar.rs in winter.",
    ] {
        assert_eq!(f.create(txt, json!({}))["entries"][0]["state"], "applied");
    }
    for n in 0..8 {
        assert_eq!(
            f.create(&format!("# Unrelated {n}\nUses fixtures/synthetic-{n}.txt"), json!({}))["entries"]
                [0]["state"],
            "applied"
        );
    }
    let session = f.actor.session_id.expect("session");
    let vault = f.memory.global_vault().expect("fixture");
    let first = f
        .memory
        .references
        .resolve(session, "n1")
        .expect("reference")
        .id_in(vault.scope())
        .expect("same Vault");
    let other = f
        .memory
        .references
        .resolve(session, "n2")
        .expect("reference")
        .id_in(vault.scope())
        .expect("same Vault");
    let old = vault.read_id(first).expect("seed");
    vault.set_standing(first, &old.hash, true).expect("standing");
    f.read("n1");
    f.setting(|s| s.associated_recall = true);
    let search =
        MemorySearch { query: "src/alder_latch.rs".into(), limit: Some(12), ..Default::default() };
    let direct = || recall::search(&[vault.as_ref()], &search, &[], None);
    let original = direct();
    assert!(original.hits.iter().any(|h| h.note.metadata.id == first));
    let search_visible = || {
        f.tool(
            "memory.search",
            json!({"scope":"global","queries":[{"fields":["body"],"query":"src/alder_latch.rs"}]}),
        )["results"][0]["hits"]
            .as_array()
            .expect("verified search hits")
            .iter()
            .any(|v| v["reference"] == "n1")
    };
    let standing = || f.memory.standing_for_context(None).notes.iter().any(|n| n.note.id == first);
    let hints = || {
        !super::super::similar::find(&f.memory, &vault, session, body, None)
            .expect("similar candidates")
            .is_empty()
    };
    assert!(search_visible() && standing() && hints());
    let graph = f.settle();
    let key = graph.nodes.keys().find(|k| k.id == first.to_string()).expect("visible node").clone();
    assert!(graph.edges.iter().any(|e| e.pair.0 == key || e.pair.1 == key));
    let current = graph.nodes[&key].position.pin_revision;
    let fixed = f
        .memory
        .canvas_place_fixture(&key, current, Some(GraphPoint { x: 47., y: 91. }), true)
        .expect("save fixed position");
    let seeds: Vec<_> =
        original.hits.iter().filter(|h| h.note.metadata.id == other).cloned().collect();
    assert_eq!(seeds.len(), 1);
    let associated = || f.augmented(&vault, &search.query, &seeds);
    let before = associated();
    assert!(before.iter().any(|h| h.associated && h.note.metadata.id == first));
    assert_eq!(
        f.tool("memory.forget", json!({"scope":"global","targets":["n1"]}))["entries"][0]["state"],
        "applied"
    );
    let page = vault.forgotten_page(None).expect("model note on desktop").notes;
    assert_eq!(page.len(), 1);
    assert_eq!(page[0].id, first);
    assert!(!search_visible() && !standing() && !hints());
    let formerly_cached = recall::search(&[vault.as_ref()], &search, &[], original.cached());
    assert!(!formerly_cached.hits.iter().any(|h| h.note.metadata.id == first));
    assert!(associated().iter().all(|h| h.note.metadata.id != first));
    let hidden = f.settle();
    assert!(hidden.revision > graph.revision && !hidden.nodes.contains_key(&key));
    assert!(hidden.edges.iter().all(|e| e.pair.0 != key && e.pair.1 != key));
    let user = WriteActor { kind: "user".into(), ..Default::default() };
    vault
        .change_forgotten(first, &page[0].hash, Restore, &user)
        .expect("desktop restores model-forgotten note");
    assert!(search_visible() && standing() && hints());
    assert!(direct().hits.iter().any(|h| h.note.metadata.id == first));
    let restored = f.settle();
    let position = &restored.nodes[&key].position;
    assert!(position.placed && position.fixed);
    assert_eq!(position.pin_revision, fixed.pin_revision);
    assert_eq!((position.x, position.y), (47.0, 91.0));
    assert!(restored.edges.iter().any(|e| e.pair.0 == key || e.pair.1 == key));
    // Reproduce a watcher batch between publishing a graph and reading its neighbors.
    // A bounded lock holder makes a blocking regression fail instead of hanging the test.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel();
    let holder = {
        let vault = vault.clone();
        std::thread::spawn(move || {
            let _state = vault.lock();
            held_tx.send(()).expect("held");
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        })
    };
    held_rx.recv().expect("watcher holds Vault");
    let mut blocked = seeds.clone();
    let (_, _, stages) = crate::search_probe::measure(|| {
        f.memory.augment_native_recall(
            f.workspace.workspace_id,
            std::slice::from_ref(&vault),
            &search.query,
            &mut blocked,
        )
    });
    done_tx.send(()).expect("optional recall did not wait for a watcher");
    holder.join().expect("holder released Vault");
    assert_eq!(blocked.len(), 1);
    assert_eq!(blocked[0].note.metadata.id, other);
    println!("restored busy view: seeds={}, stages={stages:?}", blocked.len());
    assert!(stages.iter().any(|(stage, _)| *stage == "view_busy"));
    assert!(associated().iter().any(|h| h.associated && h.note.metadata.id == first));
    let pair = GraphLinkId {
        a: GraphNodeId::Global { memory_id: first },
        b: GraphNodeId::Global { memory_id: other },
    };
    f.memory
        .canvas_visibility(
            GraphVisibilityRequest { workspace_id: None, link: pair, hidden: true },
            &[],
        )
        .expect("hide automatic edge");
    let hidden_edges = || {
        f.memory
            .canvas_hidden(GraphHiddenRequest { workspace_id: None }, &[])
            .expect("control state")
            .links
    };
    let saved = hidden_edges();
    assert_eq!(saved.len(), 1);
    let note = vault.read_id(first).expect("restored revision");
    let (hash, _) =
        vault.change_forgotten(first, &note.hash, Forget, &user).expect("forget with hidden edge");
    assert_eq!(hidden_edges(), saved);
    vault.change_forgotten(first, &hash, Restore, &user).expect("restore with hidden edge");
    assert_eq!(hidden_edges(), saved);
}

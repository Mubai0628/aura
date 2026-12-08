use crate::*;
use aura_domain_common::WorkspacePath;

#[test]
fn shared_engineering_words_form_an_association_without_vectors_or_declared_identity() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture Vault");
    write_note(&vault, "rotation.md", "# Rotation\nThe entry is in `src/cedar_nonce.rs`.");
    write_note(&vault, "testing.md", "# Testing\nFixture loads `src/cedar_nonce.rs`.");
    memory.canvas_view(None, &[]).expect("open graph");
    wait_for_projection(&memory);
    let view = current_view(&memory);
    assert_eq!(view.edges.len(), 1);
    assert_eq!(view.edges[0].auto.len(), 1);
    assert!(view.edges[0].explicit.is_empty());
}

#[test]
fn graph_rebuild_reads_markdown_and_delete_invalidates_explicit_edges() {
    let temp = tempfile::tempdir().expect("isolated TEMP directory");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture operation");
    let (source, target) = write_pair(&vault);
    memory.canvas_view(None, &[]).expect("fixture operation");
    let view = || current_view(&memory);
    wait_for_projection(&memory);
    let before = view();
    assert_eq!(before.nodes.len(), 2);
    assert_eq!(before.edges.len(), 1);
    assert_eq!(before.nodes.values().map(|n| n.degree).sum::<usize>(), 2);
    assert_eq!(std::fs::read(vault.root().join("source.md")).expect("fixture operation"), source);
    vault
        .delete(&[(target.note.metadata.id, target.hash)], &WriteActor::default())
        .expect("fixture operation");
    let after = view();
    assert!(after.edges.is_empty());
}

#[test]
fn an_index_change_keeps_unaffected_edges_visible_while_the_worker_catches_up() {
    let temp = tempfile::tempdir().expect("isolated TEMP directory");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture Vault");
    write_pair(&vault);
    memory.canvas_view(None, &[]).expect("initialize graph");
    wait_for_projection(&memory);
    let before = current_view(&memory);
    assert_eq!(before.edges.len(), 1);

    let engine = crate::semantic::SemanticEngine::configured(|| Ok(None));
    engine.set_canvas_worker(|| false);
    memory.install_semantic_engine(engine);
    write_note(&vault, "unrelated.md", "# An independent note");
    let during = current_view(&memory);
    assert!(during.pending);
    assert_eq!(during.nodes.len(), 2);
    assert_eq!(during.edges[0].pair, before.edges[0].pair);
}

#[test]
fn a_busy_vault_never_clears_the_canvas_stream() {
    use aura_domain_common::IpcChannelId;
    let temp = tempfile::tempdir().expect("isolated TEMP directory");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture Vault");
    write_pair(&vault);
    memory.canvas_view(None, &[]).expect("initialize graph");
    wait_for_projection(&memory);
    let owner = IpcChannelId::new();
    let session = memory.canvas_open(owner, GraphOpenRequest::default(), &[]).expect("open stream");
    let pull = |through: GraphCounter, base: Option<GraphCounter>| {
        memory
            .canvas_pull(
                owner,
                GraphPullRequest {
                    session,
                    acknowledge_through: through,
                    base_graph_revision: base,
                },
                &[],
            )
            .expect("pull")
    };
    let snapshot = pull(GraphCounter::new(0), None);
    let end = snapshot.envelopes.last().expect("snapshot");
    assert!(matches!(end.payload, GraphPayload::End { item_count } if item_count > 0));
    let (through, revision) = (end.sequence, end.graph_revision);

    // Stands in for a watcher batch; released after a bound so a blocking read fails, not hangs.
    let (held_tx, held_rx) = std::sync::mpsc::channel();
    let (done_tx, done_rx) = std::sync::mpsc::channel::<()>();
    let holder = {
        let vault = vault.clone();
        std::thread::spawn(move || {
            let _state = vault.lock();
            held_tx.send(()).expect("lock held");
            let _ = done_rx.recv_timeout(std::time::Duration::from_secs(2));
        })
    };
    held_rx.recv().expect("lock held");
    let view = memory.canvas_view(None, &[]).expect("view while the Vault is busy");
    let during = pull(through, Some(revision));
    let _ = done_tx.send(());
    holder.join().expect("holder thread");
    assert!(view.busy && view.pending);
    let removed = |envelopes: &[GraphEnvelope]| {
        envelopes.iter().any(|envelope| {
            matches!(&envelope.payload, GraphPayload::Chunk { items }
                if items.iter().any(|item| matches!(item, GraphItem::RemoveNode { .. })))
        })
    };
    assert!(during.resync.is_none());
    assert!(!removed(&during.envelopes), "a busy Vault must not clear the canvas");
    let after = pull(through, Some(revision));
    assert!(!removed(&after.envelopes));
}

#[test]
fn a_wikilink_resolves_when_its_target_is_added_later() {
    let temp = tempfile::tempdir().expect("isolated TEMP directory");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture Vault");
    write_note(&vault, "source.md", "# Source\nSee [[future|reference]].");
    memory.canvas_view(None, &[]).expect("initialize graph");
    wait_for_projection(&memory);
    assert!(current_view(&memory).edges.is_empty());
    let original = std::fs::read(vault.root().join("source.md")).expect("original Markdown");

    write_note(&vault, "future.md", "# New target");
    wait_for_projection(&memory);
    let view = current_view(&memory);
    assert_eq!(view.edges.len(), 1);
    assert_eq!(view.edges[0].explicit.len(), 1);
    assert_eq!(std::fs::read(vault.root().join("source.md")).expect("updated Markdown"), original);
}

#[test]
fn hidden_automatic_association_survives_rebuild_reopen_and_can_be_restored() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let memory = MemoryService::new(roots.clone());
    let vault = memory.global_vault().expect("open fixture");
    write_note(
        &vault,
        "rotation.md",
        "# Rotation\nSee §2 and the implementation in src/cedar_nonce.rs.",
    );
    write_note(&vault, "testing.md", "# Testing\nThe fixture checks src/cedar_nonce.rs.");
    memory.canvas_view(None, &[]).expect("open graph");
    wait_for_projection(&memory);
    let initial = current_view(&memory);
    assert_eq!(initial.edges.len(), 1);
    let pair = &initial.edges[0].pair;
    let link = GraphLinkId {
        a: GraphNodeId::Global { memory_id: pair.0.id.parse().expect("note id") },
        b: GraphNodeId::Global { memory_id: pair.1.id.parse().expect("note id") },
    };
    let hidden = memory
        .canvas_visibility(GraphVisibilityRequest { workspace_id: None, link, hidden: true }, &[])
        .expect("hide edge");
    assert!(hidden.changed);
    let undo = hidden.undo.expect("inverse visibility");
    vault.rebuild().expect("rebuild derived index");
    wait_for_projection(&memory);
    assert!(current_view(&memory).edges.is_empty());
    drop(vault);
    drop(memory);

    let memory = MemoryService::new(roots);
    memory.canvas_view(None, &[]).expect("reopen graph");
    wait_for_projection(&memory);
    assert_eq!(
        memory
            .canvas_hidden(GraphHiddenRequest { workspace_id: None }, &[])
            .expect("durable settings")
            .links,
        vec![link]
    );
    assert!(current_view(&memory).edges.is_empty());
    memory.canvas_visibility(undo, &[]).expect("restore");
    assert_eq!(current_view(&memory).edges.len(), 1);
}

#[test]
fn archive_restore_projects_the_same_base_graph_without_rewriting_notes() {
    use crate::canvas::SourceState;
    use aura_config::{AuraPaths, SettingsFacade};
    use aura_domain_common::SessionId;
    use std::{
        collections::BTreeMap,
        sync::{
            Arc,
            atomic::{AtomicBool, Ordering},
        },
    };
    let temp = tempfile::tempdir().expect("isolated Vault");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let settings = Arc::new(
        SettingsFacade::open(AuraPaths::from_roots(
            temp.path().join("config"),
            temp.path().join("data"),
        ))
        .expect("settings"),
    );
    let session = SessionId::new();
    let archive = Arc::new(AtomicBool::new(false));
    let state = archive.clone();
    memory.configure_native_association(&settings, move || {
        Some(BTreeMap::from([(
            session.to_string(),
            if state.load(Ordering::Acquire) { SourceState::Archived } else { SourceState::Active },
        )]))
    });
    let vault = memory.global_vault().expect("fixture Vault");
    let mut note = MemoryMetadata::new(MemoryScope::Global, "fact".into());
    note.source_sessions.push(session);
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("rotation.md").expect("fixture path"),
                note: MemoryDocument {
                    metadata: note,
                    body: "# Rotation\nUses src/cedar_nonce.rs.".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("write source");
    write_note(&vault, "testing.md", "# Testing\nChecks src/cedar_nonce.rs.");
    memory.canvas_view(None, &[]).expect("open graph");
    wait_for_projection(&memory);
    let bytes = std::fs::read(vault.root().join("rotation.md")).expect("read source");
    let before = current_view(&memory);
    assert_eq!(before.edges.len(), 1);
    archive.store(true, Ordering::Release);
    memory.native_archive_changed();
    let archived = current_view(&memory);
    assert!(archived.edges.is_empty());
    assert!(
        archived
            .nodes
            .values()
            .any(|node| node.weight.as_ref().is_some_and(|w| w.archived_sources == 1))
    );
    archive.store(false, Ordering::Release);
    memory.native_archive_changed();
    let restored = current_view(&memory);
    assert_eq!(before.edges, restored.edges);
    assert_eq!(std::fs::read(vault.root().join("rotation.md")).expect("read original"), bytes);
}

/// A view read while no watcher batch holds the Vault; a busy read leaves every note out.
fn current_view(memory: &MemoryService) -> crate::canvas::CanvasView {
    for _ in 0..200 {
        let view = memory.canvas_view(None, &[]).expect("graph view");
        if !view.busy {
            return view;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("the fixture Vault stayed busy");
}

fn wait_for_projection(memory: &MemoryService) {
    for _ in 0..200 {
        if !memory.advance_canvas().expect("advance graph") {
            return;
        }
        std::thread::sleep(std::time::Duration::from_millis(5));
    }
    panic!("fixture graph never settled");
}

fn write_note(vault: &Vault, path: &str, body: &str) {
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse(path).expect("fixture path"),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
                    body: body.into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("write fixture note");
}

fn write_pair(vault: &Vault) -> (Vec<u8>, MemoryRead) {
    let path = WorkspacePath::parse("target.md").expect("fixture operation");
    vault
        .write(
            &[MemoryWrite {
                path: path.clone(),
                expected_hash: None,
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
                    body: "# Target\n".into(),
                },
            }],
            &WriteActor::default(),
        )
        .expect("fixture operation");
    let target = vault.read_path(&path).expect("fixture operation");
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, "fact".into());
    metadata.related_ids.push(target.note.metadata.id);
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("source.md").expect("fixture operation"),
                expected_hash: None,
                note: MemoryDocument { metadata, body: "# Source\nAn explicit relation".into() },
            }],
            &WriteActor::default(),
        )
        .expect("fixture operation");
    (std::fs::read(vault.root().join("source.md")).expect("fixture operation"), target)
}

#[test]
fn an_unreadable_pin_file_reports_its_scope_and_loads_repaired_positions_on_retry() {
    let temp = tempfile::tempdir().expect("isolated state");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let pins = temp.path().join("memory-canvas-pins.v1.json");
    let memory = MemoryService::new(roots.clone());
    let vault = memory.global_vault().expect("global");
    write_note(&vault, "folio.md", "# Folio\nAn ordinary note.");
    write_note(&vault, "map.md", "# Map\nAnother note.");
    current_view(&memory);
    wait_for_projection(&memory);
    let key = current_view(&memory).nodes.keys().next().expect("fixture node").clone();
    memory
        .canvas_place_fixture(&key, GraphCounter::new(0), Some(GraphPoint { x: 30., y: 45. }), true)
        .expect("save a fixed circle");
    let backup = std::fs::read(&pins).expect("valid pin record");
    drop(memory);
    std::fs::write(&pins, b"{").expect("invalid fixture state");
    let memory = MemoryService::new(roots);
    current_view(&memory);
    wait_for_projection(&memory);
    let owner = aura_domain_common::IpcChannelId::new();
    let session = memory
        .canvas_open(owner, GraphOpenRequest::default(), &[])
        .expect("open the graph channel");
    let pull = |ack, base| {
        for _ in 0..200 {
            let request = GraphPullRequest {
                session,
                acknowledge_through: GraphCounter::new(ack),
                base_graph_revision: base,
            };
            let reply = memory.canvas_pull(owner, request, &[]).expect("live stream");
            assert!(reply.resync.is_none());
            if !reply.envelopes.is_empty() {
                return reply.envelopes;
            }
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("missing graph transaction");
    };
    let degraded = pull(0, None);
    let begin = serde_json::to_value(&degraded[0].payload).expect("encode degraded snapshot");
    let warning = begin["positions_unavailable"].as_str().expect("pin status in the snapshot");
    assert!(warning.contains("固定") && warning.contains("自动布局") && warning.contains("恢复"));
    let view = current_view(&memory);
    assert_eq!(view.nodes.len(), 2);
    assert!(view.nodes.values().all(|n| !n.position.placed && n.position.x.is_finite()));
    let sent = degraded
        .iter()
        .filter_map(|envelope| match &envelope.payload {
            GraphPayload::Chunk { items } => Some(items),
            _ => None,
        })
        .flatten()
        .filter(|item| matches!(item, GraphItem::PutNode { .. }))
        .count();
    assert_eq!(sent, 2);
    for at in [Some(GraphPoint { x: 4., y: 5. }), None] {
        assert!(matches!(
            memory.canvas_stream_place(
                owner,
                GraphPlaceRequest {
                    session,
                    graph_revision: GraphCounter::new(0),
                    places: vec![GraphPlace {
                        node: GraphNodeId::Global {
                            memory_id: key.id.parse().expect("fixture memory ID")
                        },
                        expected_pin_revision: GraphCounter::new(0),
                        at,
                        fixed: false,
                    }],
                },
                &[]
            ),
            Err(MemoryError::CanvasPositions)
        ));
    }
    assert_eq!(std::fs::read(&pins).expect("preserved damage"), b"{");
    std::fs::write(&pins, backup).expect("restore isolated pin file");
    let end = degraded.last().expect("end of degraded transaction");
    let restored = pull(end.sequence.value(), Some(end.graph_revision));
    let healthy = serde_json::to_value(&restored[0].payload).expect("encode restored snapshot");
    assert!(healthy.get("positions_unavailable").is_none());
    let position = current_view(&memory).nodes[&key].position;
    assert!(position.placed && position.fixed);
    assert_eq!((position.x, position.y), (30., 45.));
}

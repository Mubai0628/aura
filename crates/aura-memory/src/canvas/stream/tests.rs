use super::*;
use aura_domain_common::{MemoryId, WorkspacePath};
use std::collections::BTreeMap;

#[test]
fn stream_chunks_are_bounded_and_have_four_credits() {
    let mut nodes = BTreeMap::new();
    for i in 0..3_000u32 {
        let mut bytes = [0; 16];
        bytes[..4].copy_from_slice(&i.to_be_bytes());
        let id = GraphNodeId::Global { memory_id: MemoryId::from_bytes(bytes) };
        nodes.insert(
            id,
            GraphNode {
                id,
                title: "filler".repeat(36),
                path: Some(format!("n-{i}.md")),
                category: Some("rules".into()),
                status: Some(MemoryStatus::Active),
                updated_at: None,
                content_hash: Some("a".repeat(64)),
                radius: 6.0,
                neighbors_total: 0,
                neighbors_visible: 0,
                neighbors_drawn: 0,
                dimmed: false,
                offline: false,
                recovery_action: None,
                standing: false,
                pending: false,
                weight: None,
                tags: Vec::new(),
                explicit_overflow: None,
            },
        );
    }
    let snapshot = Snapshot {
        pins: None,
        pending: false,
        positions_unavailable: None,
        placement_settings: None,
        source_revision: 1,
        control_revision: 0,
        heads: BTreeMap::new(),
        version: Version {
            generation: ArtifactId::new(),
            view: None,
            layout_generation: ArtifactId::new(),
            graph: 0,
            layout: 0,
        },
        rendered: projection::Rendered {
            nodes,
            positions: BTreeMap::new(),
            edges: BTreeMap::new(),
            raw: BTreeMap::new(),
            selected: None,
            hidden_selection: None,
        },
    };
    let memory = tempfile::tempdir().expect("isolated canvas fixture");
    let service = MemoryService::new(VaultRoots::new(
        memory.path().join("notes"),
        memory.path().join("cache"),
    ));
    let owner = IpcChannelId::new();
    let session = service
        .canvas_open(owner, GraphOpenRequest::default(), &[])
        .expect("isolated canvas fixture");
    {
        let mut channels = service.canvas_streams.0.lock().expect("isolated canvas fixture");
        let stream = channels.by_owner.get_mut(&owner).expect("isolated canvas fixture");
        stream.transfer =
            Transfer::build(None, snapshot, stream.snapshot_id).expect("isolated canvas fixture");
    }
    let pull = |seq, rev: Option<u64>| {
        service
            .canvas_pull(
                owner,
                GraphPullRequest {
                    interacting: None,
                    session,
                    acknowledge_through: GraphCounter::new(seq),
                    base_graph_revision: rev.map(GraphCounter::new),
                },
                &[],
            )
            .expect("isolated canvas fixture")
    };
    let first = pull(0, None::<u64>);
    assert_eq!(first.envelopes.len(), 4);
    assert!(pull(0, None).envelopes.is_empty(), "no extra chunks without acknowledgment");
    assert!(pull(5, None).resync.is_some(), "acknowledging unsent data requires resync");
    let mut count = 0;
    let mut next = first;
    let mut sequence = 0;
    let mut complete = false;
    while !complete {
        assert!(!next.envelopes.is_empty());
        for envelope in next.envelopes {
            sequence += 1;
            assert_eq!(envelope.sequence.value(), sequence);
            assert!(
                serde_json::to_vec(&envelope).expect("isolated canvas fixture").len()
                    <= wire::CHUNK_BYTES
            );
            match envelope.payload {
                GraphPayload::Chunk { items } => count += items.len(),
                GraphPayload::End { item_count } => {
                    assert_eq!(count, item_count as usize);
                    complete = true;
                }
                _ => {}
            }
        }
        if !complete {
            next = pull(sequence, None);
        } else {
            break;
        }
    }
    assert_eq!(count, 3000);
    assert!(pull(sequence, Some(0)).resync.is_some());
}

#[test]
fn scope_switch_and_placement_races_cannot_apply_an_old_request() {
    let sandbox = tempfile::tempdir().expect("isolated canvas fixture");
    let memory = MemoryService::new(VaultRoots::new(
        sandbox.path().join("notes"),
        sandbox.path().join("cache"),
    ));
    let vault = memory.global_vault().expect("isolated canvas fixture");
    let meta = MemoryMetadata::new(MemoryScope::Global, "fact".into());
    let node = GraphNodeId::Global { memory_id: meta.id };
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("paper.md").expect("isolated canvas fixture"),
                note: MemoryDocument { metadata: meta, body: "# Paper\nA synthetic note.".into() },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("isolated canvas fixture");
    let owner = IpcChannelId::new();
    memory.canvas_view(None, &[]).expect("isolated canvas fixture");
    for _ in 0..4 {
        memory.advance_canvas().expect("isolated canvas fixture");
    }
    let session = memory
        .canvas_open(owner, GraphOpenRequest::default(), &[])
        .expect("isolated canvas fixture");
    let starting = memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: GraphCounter::new(0),
                base_graph_revision: None,
            },
            &[],
        )
        .expect("isolated canvas fixture");
    let end = starting.envelopes.last().expect("isolated canvas fixture");
    assert!(matches!(end.payload, GraphPayload::End { .. }));
    let graph_revision = end.graph_revision;
    memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: end.sequence,
                base_graph_revision: Some(graph_revision),
            },
            &[],
        )
        .expect("isolated canvas fixture");
    let place = |n, at| {
        memory.canvas_stream_place(
            owner,
            GraphPlaceRequest {
                session,
                graph_revision,
                places: vec![GraphPlace {
                    node,
                    expected_pin_revision: GraphCounter::new(n),
                    at,
                    fixed: false,
                }],
            },
            &[],
        )
    };
    let at = Some(GraphPoint { x: 3.0, y: 4.0 });
    let end = place(0, at).expect("save the new placement");
    assert_eq!(end.places[0].position.pin_revision.value(), 1);
    assert!(matches!(place(0, at), Err(MemoryError::CanvasPinConflict { .. })));
    assert_eq!(end.places[0].position.x, 3.0);
    let layout = memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: starting.envelopes.last().expect("begin and end").sequence,
                base_graph_revision: Some(graph_revision),
            },
            &[],
        )
        .expect("placement changes only layout");
    assert!(layout.envelopes.iter().all(|envelope| envelope.graph_revision == graph_revision));
    assert!(layout.envelopes.iter().any(|envelope| matches!(&envelope.payload,
        GraphPayload::Chunk { items } if items.iter().any(|item| matches!(item, GraphItem::Position {
            id, position, ..
        } if id == &node && position.x == 3.0)))));
    let switched = memory
        .canvas_open(owner, GraphOpenRequest::default(), &[])
        .expect("isolated canvas fixture");
    assert_ne!(session, switched);
    let stale = memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: GraphCounter::new(0),
                base_graph_revision: None,
            },
            &[],
        )
        .expect("isolated canvas fixture");
    assert_eq!(stale.resync.as_deref(), Some("scope_changed"));
    assert!(matches!(place(1, None), Err(MemoryError::CanvasViewChanged)));
    let nodes = memory.canvas_view(None, &[]).expect("isolated canvas fixture").nodes;
    assert_eq!(nodes.values().next().expect("isolated canvas fixture").position.x, 3.0);
}

#[test]
fn cold_canvas_stream_leaves_vault_opening_to_the_background() {
    let sandbox = tempfile::tempdir().expect("isolated canvas fixture");
    let root = sandbox.path().join("notes");
    std::fs::create_dir(&root).expect("fixture vault");
    let note = MemoryDocument {
        metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
        body: "# Cold canvas fixture\n".into(),
    };
    std::fs::write(
        root.join("cold.md"),
        aura_memory_domain::render(&note).expect("serialize fixture note"),
    )
    .expect("write fixture note");
    let memory = MemoryService::new(VaultRoots::new(root, sandbox.path().join("cache")));
    let engine = crate::semantic::SemanticEngine::configured(|| Ok(None));
    // Pause the worker so the test can observe exactly what the request opens.
    engine.set_canvas_worker(|_| false);
    memory.install_semantic_engine(engine);
    let owner = IpcChannelId::new();
    let session = memory
        .canvas_open(
            owner,
            GraphOpenRequest {
                filter: GraphFilter {
                    tag_id: Some("automatic:previous:folio".into()),
                    ..Default::default()
                },
                ..Default::default()
            },
            &[],
        )
        .expect("open stream");
    let first = memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: GraphCounter::new(0),
                base_graph_revision: None,
            },
            &[],
        )
        .expect("receive pending stream");
    assert!(matches!(
        first.envelopes[0].payload,
        GraphPayload::Begin { pending: true, item_count: 0, .. }
    ));
    assert!(memory.live.lock().expect("live vaults").is_empty());
    for _ in 0..4 {
        memory.advance_canvas().expect("work item opens and indexes the Vault");
    }
    let view = memory.canvas_view(None, &[]).expect("current view");
    assert!(!view.pending);
    assert_eq!(view.nodes.len(), 1);
}

#[test]
fn archived_or_offline_projects_never_lend_notes_to_a_view() {
    let sandbox = tempfile::tempdir().expect("isolated canvas fixture");
    let memory = MemoryService::new(VaultRoots::new(
        sandbox.path().join("notes"),
        sandbox.path().join("cache"),
    ));
    let id = WorkspaceId::new();
    let root = sandbox.path().join("project");
    std::fs::create_dir(&root).expect("fixture project directory");
    let workspace = MemoryWorkspace { workspace_id: id, root };
    let global = memory.global_vault().expect("global fixture Vault");
    let project = memory.vault(MemoryScope::Project, &workspace).expect("project fixture Vault");
    let global_meta = MemoryMetadata::new(MemoryScope::Global, "rules".into());
    let global_key = GraphNodeId::Global { memory_id: global_meta.id };
    let mut project_meta = MemoryMetadata::new(MemoryScope::Project, "rules".into());
    project_meta.related_ids.push(global_meta.id);
    // The managed writer enforces same-Vault links. A Markdown author can declare this link.
    for (vault, metadata, title) in
        [(&global, global_meta, "Global fixture"), (&project, project_meta, "Project fixture")]
    {
        std::fs::create_dir_all(vault.root()).expect("create fixture Vault");
        let note = MemoryDocument { metadata, body: format!("# {title}\n") };
        std::fs::write(
            vault.root().join("rule.md"),
            aura_memory_domain::render(&note).expect("render fixture note"),
        )
        .expect("write fixture note");
        vault.reconcile().expect("index externally authored note");
    }
    let online =
        [CanvasProject { id, name: "Project fixture".into(), online: Some(workspace), epoch: 1 }];
    let mut current = memory.canvas_view(Some(id), &online).expect("open the projection");
    // A Vault its watcher holds lends no notes until a later round.
    for _ in 0..200 {
        if !current.pending && current.nodes.len() == 2 {
            break;
        }
        memory.advance_canvas().expect("advance projection");
        std::thread::sleep(Duration::from_millis(5));
        current = memory.canvas_view(Some(id), &online).expect("online projection");
    }
    assert_eq!(current.nodes.len(), 2);
    assert_eq!(current.edges.len(), 1);

    let off = [CanvasProject { id, name: "Project fixture".into(), online: None, epoch: 2 }];
    let owner = IpcChannelId::new();
    let online_session = memory
        .canvas_open(owner, GraphOpenRequest::default(), &online)
        .expect("online global view");
    assert!(
        memory
            .canvas_open(
                owner,
                GraphOpenRequest { workspace_id: Some(id), ..Default::default() },
                &off
            )
            .is_err()
    );
    assert_eq!(
        memory
            .canvas_pull(
                owner,
                GraphPullRequest {
                    interacting: None,
                    session: online_session,
                    acknowledge_through: GraphCounter::new(0),
                    base_graph_revision: None,
                },
                &off
            )
            .expect("offline transition")
            .resync
            .as_deref(),
        Some("scope_changed")
    );
    let view = memory.canvas_view(None, &off).expect("offline project is omitted from graph");
    let rendered = projection::render(&view, &off, &GraphOpenRequest::default());
    assert_eq!(rendered.nodes[&global_key].neighbors_total, 0);
    let offline = &rendered.nodes[&GraphNodeId::Workspace { workspace_id: id }];
    assert!(offline.offline);
    assert_eq!(offline.recovery_action.as_deref(), Some("workspace.relocate"));
    assert!(rendered.edges.is_empty());
    let view = memory.canvas_view(None, &[]).expect("archived project is absent from registry");
    assert_eq!(projection::render(&view, &[], &GraphOpenRequest::default()).nodes.len(), 1);
}

#[test]
fn active_automatic_tag_in_a_settled_view_is_delivered_in_the_snapshot() {
    let temp = tempfile::tempdir().expect("temporary graph data");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("global fixture Vault");
    let metadata = MemoryMetadata::new(MemoryScope::Global, "fact".into());
    let node = GraphNodeId::Global { memory_id: metadata.id };
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("folio.md").expect("fixture path"),
                note: MemoryDocument { metadata, body: "# Folio".into() },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("write the graph node");
    let mut view = memory.canvas_view(None, &[]).expect("open the graph");
    for _ in 0..200 {
        if !view.pending && view.nodes.len() == 1 {
            break;
        }
        memory.advance_canvas().expect("publish a graph batch");
        std::thread::sleep(Duration::from_millis(5));
        view = memory.canvas_view(None, &[]).expect("read the published graph");
    }
    assert!(!view.pending);
    let tag = GraphTag {
        id: "automatic:current:folio".into(),
        label: "Folio".into(),
        source: GraphTagSource::Automatic,
        epoch: Some("current".into()),
    };
    view.nodes.values_mut().next().expect("published note").tags.push(tag.clone());
    let channel = IpcChannelId::new();
    memory
        .canvas_open(
            channel,
            GraphOpenRequest {
                filter: GraphFilter { tag_id: Some(tag.id.clone()), ..Default::default() },
                ..Default::default()
            },
            &[],
        )
        .expect("open filtered graph");
    let channels = memory.canvas_streams.0.lock().expect("active stream");
    let stream = &channels.by_owner[&channel];
    let snapshot = stream.snapshot(&view, &[]).expect("current tag");
    assert_eq!(snapshot.rendered.nodes[&node].tags, [tag]);
}

#[test]
fn pin_health_changes_are_delivered_even_without_graph_or_position_changes() {
    let temp = tempfile::tempdir().expect("temporary pin store");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let pins = temp.path().join("memory-canvas-pins.v1.json");
    memory.canvas_view(None, &[]).expect("initialize graph");
    for _ in 0..10 {
        if !memory.advance_canvas().expect("publish graph") {
            break;
        }
    }
    let channel = IpcChannelId::new();
    let session =
        memory.canvas_open(channel, GraphOpenRequest::default(), &[]).expect("open stream");
    let pull = |ack, base| {
        memory
            .canvas_pull(
                channel,
                GraphPullRequest {
                    interacting: None,
                    session,
                    acknowledge_through: GraphCounter::new(ack),
                    base_graph_revision: base,
                },
                &[],
            )
            .expect("pull transaction")
            .envelopes
    };
    let mut tx = pull(0, None);
    for (contents, withheld) in [(b"{".as_slice(), true), (b"{}".as_slice(), false)] {
        let done = tx.last().expect("committed transaction");
        std::fs::write(&pins, contents).expect("change the fixture pin file");
        tx = pull(done.sequence.value(), Some(done.graph_revision));
        let begin = serde_json::to_value(&tx.first().expect("status-only delta").payload)
            .expect("encoded transaction begin");
        assert_eq!(begin["kind"], "begin");
        assert_eq!(begin["item_count"], 0);
        assert_eq!(begin.get("positions_unavailable").is_some(), withheld);
    }
}

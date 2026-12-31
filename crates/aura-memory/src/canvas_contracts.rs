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
    engine.set_canvas_worker(|_| false);
    memory.install_semantic_engine(engine);
    write_note(&vault, "unrelated.md", "# An independent note");
    let during = current_view(&memory);
    assert!(during.pending);
    assert_eq!(during.nodes.len(), 2);
    assert_eq!(during.edges[0].pair, before.edges[0].pair);
}

#[test]
fn an_interactive_backfill_retains_its_cursor_then_drains_without_lost_changes() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("notes"), temp.path().join("cache")));
    let vault = memory.global_vault().expect("fixture Vault");
    let engine = crate::semantic::SemanticEngine::configured(|| Ok(None));
    engine.set_canvas_worker(|_| false);
    memory.install_semantic_engine(engine);
    for i in 0..11 {
        write_note(&vault, &format!("note-{i}.md"), &format!("# Sample {i}"));
    }
    let started = std::time::Instant::now();
    memory.canvas_view(None, &[]).expect("request graph");
    let advance_to = |previous: usize, expected: usize| {
        // A watcher can hold the Vault in the middle of a page. Such a turn yields
        // without advancing the page cursor. It must not skip ahead or drop a note.
        let mut prior = previous;
        for attempt in 1..=200 {
            let more = memory.advance_canvas_batch(4).expect("small batch");
            let view = current_view(&memory);
            let count = view.nodes.len();
            println!(
                "canvas_input elapsed_ms={:.2} attempt={attempt} checked={count} pending={} more={more}",
                started.elapsed().as_secs_f64() * 1000.0,
                view.pending
            );
            assert!((prior..=expected).contains(&count));
            if count == expected {
                return view;
            }
            assert!(more, "stopped before the requested page completed");
            prior = count;
            std::thread::sleep(std::time::Duration::from_millis(5));
        }
        panic!("canvas did not finish the page through {expected}");
    };
    advance_to(0, 4);
    advance_to(4, 8);
    advance_to(8, 11);
    wait_for_projection(&memory);
    for i in 0..9 {
        write_note(&vault, &format!("more-{i}.md"), &format!("# Additional {i}"));
    }
    let partial = advance_to(11, 15);
    assert!(partial.pending);
    assert_eq!(partial.nodes.len(), 15);
    wait_for_projection(&memory);
    let ready = current_view(&memory);
    assert_eq!(ready.nodes.len(), 20);
    println!(
        "canvas_idle elapsed_ms={:.2} checked={} pending={}",
        started.elapsed().as_secs_f64() * 1000.0,
        ready.nodes.len(),
        ready.pending
    );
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
                    interacting: None,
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
                interacting: None,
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

#[test]
fn unchanged_vault_reopen_skips_canvas_cache_rewrite_and_preserves_edges() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let memory = MemoryService::new(roots.clone());
    let vault = memory.global_vault().expect("fixture Vault");
    write_note(&vault, "alpha.md", "# Alpha\nCalls `src/amber_router.rs` directly.");
    write_note(&vault, "beta.md", "# Beta\nTests `src/amber_router.rs` behavior.");
    memory.canvas_view(None, &[]).expect("open graph");
    wait_for_projection(&memory);
    let initial = current_view(&memory);
    assert_eq!(initial.edges.len(), 1);
    let cache_file = vault.cache.with_extension("canvas-v2.json");
    let saved_bytes = std::fs::read(&cache_file).expect("v3 cache written");
    let saved_mtime =
        std::fs::metadata(&cache_file).expect("cache metadata").modified().expect("mtime");
    drop(vault);
    drop(memory);

    std::thread::sleep(std::time::Duration::from_millis(25));
    let reopened = MemoryService::new(roots.clone());
    reopened.canvas_view(None, &[]).expect("reopen graph");
    wait_for_projection(&reopened);
    let after = current_view(&reopened);
    assert_eq!(after.edges.len(), 1);
    assert_eq!(after.edges[0].pair, initial.edges[0].pair);
    assert_eq!(std::fs::read(&cache_file).expect("cache untouched"), saved_bytes);
    assert_eq!(
        std::fs::metadata(&cache_file).expect("cache metadata").modified().expect("mtime"),
        saved_mtime
    );

    // Editing or adding a note invalidates corpus_hash and updates the cache.
    let vault = reopened.global_vault().expect("reopened vault");
    write_note(&vault, "gamma.md", "# Gamma\nAlso references `src/amber_router.rs`.");
    wait_for_projection(&reopened);
    assert_eq!(current_view(&reopened).edges.len(), 3);
    let updated_bytes = std::fs::read(&cache_file).expect("cache updated");
    assert_ne!(updated_bytes, saved_bytes);
    drop(vault);
    drop(reopened);

    // Corrupting the cache file forces a clean rebuild without error.
    std::fs::write(&cache_file, b"{corrupt").expect("corrupt cache");
    let rebuilt = MemoryService::new(roots);
    rebuilt.canvas_view(None, &[]).expect("open after corrupt cache");
    wait_for_projection(&rebuilt);
    assert_eq!(current_view(&rebuilt).edges.len(), 3);
    assert!(std::fs::read(&cache_file).expect("rebuilt cache").len() > 20);
}

#[test]
fn unchanged_restart_with_calibrated_embeddings_and_projects_skips_recompute_and_writes() {
    use aura_config::{AuraPaths, SettingsFacade};
    use aura_domain_common::WorkspaceId;
    use aura_memory_embedding::{
        EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingSource, EmbeddingSpace,
        EncodedInput, SpaceSpec,
    };
    use std::{
        collections::BTreeMap,
        path::PathBuf,
        sync::{
            Arc,
            atomic::{AtomicBool, AtomicUsize, Ordering},
        },
        time::{Duration, Instant},
    };

    struct CalibratedFixtureSource {
        space: EmbeddingSpace,
        encode_calls: Arc<AtomicUsize>,
        prepare_calls: Arc<AtomicUsize>,
        prepare_pending: Arc<AtomicBool>,
    }

    impl EmbeddingSource for CalibratedFixtureSource {
        fn space(&self) -> &EmbeddingSpace {
            &self.space
        }

        fn prepare(&self) -> Result<(), EmbeddingError> {
            self.prepare_calls.fetch_add(1, Ordering::AcqRel);
            if self.prepare_pending.load(Ordering::Acquire) {
                Err(EmbeddingError::Pending)
            } else {
                Ok(())
            }
        }

        fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
            let encoded = inputs
                .iter()
                .map(|&input| {
                    self.encode_calls.fetch_add(1, Ordering::AcqRel);
                    let harbor = input.text.to_lowercase().contains("harbor")
                        || input.text.to_lowercase().contains("pier");
                    let vector = if harbor { vec![1.0, 0.0] } else { vec![0.0, 1.0] };
                    Ok(EncodedInput::whole(input, vector))
                })
                .collect::<Result<Vec<_>, EmbeddingError>>()?;
            Ok(EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded })
        }
    }

    fn snapshot_derived(
        cache_dir: &std::path::Path,
    ) -> BTreeMap<PathBuf, (Vec<u8>, std::time::SystemTime)> {
        let mut files = BTreeMap::new();
        for entry in std::fs::read_dir(cache_dir).expect("cache dir") {
            let path = entry.expect("cache entry").path();
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else { continue };
            if name.ends_with(".vectors.db") || name.ends_with(".canvas-v2.json") {
                let bytes = std::fs::read(&path).expect("derived bytes");
                let mtime = std::fs::metadata(&path).expect("metadata").modified().expect("mtime");
                files.insert(path, (bytes, mtime));
            }
        }
        files
    }

    fn write_scoped(vault: &Vault, scope: MemoryScope, path: &str, body: &str) {
        vault
            .write(
                &[MemoryWrite {
                    path: WorkspacePath::parse(path).expect("fixture path"),
                    note: MemoryDocument {
                        metadata: MemoryMetadata::new(scope, "fact".into()),
                        body: body.into(),
                    },
                    expected_hash: None,
                }],
                &WriteActor::default(),
            )
            .expect("write scoped note");
    }

    let temp = tempfile::tempdir().expect("isolated multi-workspace root");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let settings = Arc::new(
        SettingsFacade::open(AuraPaths::from_roots(
            temp.path().join("config"),
            temp.path().join("data"),
        ))
        .expect("settings"),
    );
    {
        let mut snapshot = settings.memory_settings();
        snapshot.settings.native_association.auto_tags = true;
        snapshot.settings.native_association.ordinary_rare_words = false;
        settings
            .update_memory_settings(snapshot.revision.unwrap_or(0), &snapshot.settings)
            .expect("enable auto_tags");
    }

    let proj_a_id = WorkspaceId::new();
    let proj_b_id = WorkspaceId::new();
    let proj_a_root = temp.path().join("project-a");
    let proj_b_root = temp.path().join("project-b");
    std::fs::create_dir_all(VaultRoots::project(&proj_a_root)).expect("proj a vault dir");
    std::fs::create_dir_all(VaultRoots::project(&proj_b_root)).expect("proj b vault dir");
    let proj_a_root = std::fs::canonicalize(&proj_a_root).expect("canonical proj a root");
    let proj_b_root = std::fs::canonicalize(&proj_b_root).expect("canonical proj b root");
    let ws_a = MemoryWorkspace { workspace_id: proj_a_id, root: proj_a_root.clone() };
    let ws_b = MemoryWorkspace { workspace_id: proj_b_id, root: proj_b_root.clone() };
    let projects = vec![
        crate::canvas::CanvasProject {
            id: proj_a_id,
            name: "Project A".into(),
            online: Some(ws_a.clone()),
            epoch: 1,
        },
        crate::canvas::CanvasProject {
            id: proj_b_id,
            name: "Project B".into(),
            online: Some(ws_b.clone()),
            epoch: 1,
        },
    ];

    let space = EmbeddingSpace::new(SpaceSpec {
        source: "fixture:calibrated-canvas".into(),
        model_files: Default::default(),
        tokenizer: "fixture:utf8".into(),
        query_prefix: String::new(),
        note_prefix: String::new(),
        pooling: "fixture".into(),
        normalization: "cosine".into(),
        dimensions: 2,
        quantization: "none".into(),
        numeric_profile: "float32".into(),
        segment_strategy: "utf8-paragraph-without-managed-links-v2".into(),
        max_input_bytes: 512,
        batch: 1,
        runtime_version: "fixture".into(),
        worker_version: None,
    })
    .expect("calibrated fixture space");

    let encode_calls = Arc::new(AtomicUsize::new(0));
    let prepare_calls = Arc::new(AtomicUsize::new(0));
    let prepare_pending = Arc::new(AtomicBool::new(false));

    let build_service = || {
        let memory = Arc::new(MemoryService::new(roots.clone()));
        memory.configure_native_association(&settings, || Some(BTreeMap::new()));
        let source: Arc<dyn EmbeddingSource> = Arc::new(CalibratedFixtureSource {
            space: space.clone(),
            encode_calls: encode_calls.clone(),
            prepare_calls: prepare_calls.clone(),
            prepare_pending: prepare_pending.clone(),
        });
        let engine = crate::semantic::SemanticEngine::configured(move || {
            Ok(Some((source.clone(), crate::semantic::HybridProfile::default())))
        });
        memory.install_semantic_engine(engine);
        let root_a = proj_a_root.clone();
        let root_b = proj_b_root.clone();
        memory.install_project_lifecycle(move |id| {
            if id == proj_a_id {
                Some(root_a.clone())
            } else if id == proj_b_id {
                Some(root_b.clone())
            } else {
                None
            }
        });
        memory.project_online_changed(proj_a_id, true);
        memory.project_online_changed(proj_b_id, true);
        memory
    };

    let wait_settled = |memory: &MemoryService, expected_min_edges: usize| {
        let deadline = Instant::now() + Duration::from_secs(15);
        loop {
            let view = memory.canvas_view(None, &projects).expect("global canvas view");
            if !view.pending
                && !view.busy
                && view.pending_projects.is_empty()
                && view.edges.len() >= expected_min_edges
            {
                return view;
            }
            assert!(
                Instant::now() < deadline,
                "canvas did not settle: pending={} busy={} pending_projects={:?} edges={}",
                view.pending,
                view.busy,
                view.pending_projects,
                view.edges.len()
            );
            std::thread::sleep(Duration::from_millis(15));
        }
    };

    let collect_auto_tags = |view: &crate::canvas::CanvasView| -> BTreeMap<String, Vec<String>> {
        view.nodes
            .iter()
            .filter_map(|(k, n)| {
                let ids: Vec<String> = n
                    .tags
                    .iter()
                    .filter(|t| t.source == crate::GraphTagSource::Automatic)
                    .map(|t| t.id.clone())
                    .collect();
                (!ids.is_empty()).then(|| (k.id.clone(), ids))
            })
            .collect()
    };

    let memory = build_service();
    let global = memory.global_vault().expect("global vault");
    write_scoped(&global, MemoryScope::Global, "g1.md", "# Harbor\nMorning ferry at harbor dock.");
    write_scoped(&global, MemoryScope::Global, "g2.md", "# Pier\nEvening vessel at pier berth.");
    write_scoped(&global, MemoryScope::Global, "g3.md", "# Harbor lamp\nSignal near harbor gate.");
    let va = memory.vault(MemoryScope::Project, &ws_a).expect("project a");
    write_scoped(&va, MemoryScope::Project, "pa1.md", "# Harbor log\nCargo at harbor quay.");
    write_scoped(&va, MemoryScope::Project, "pa2.md", "# Pier log\nInvoice at pier office.");
    let vb = memory.vault(MemoryScope::Project, &ws_b).expect("project b");
    write_scoped(&vb, MemoryScope::Project, "pb1.md", "# Garden\nQuiet cedar trees in autumn.");

    let initial = wait_settled(&memory, 3);
    assert!(initial.cross.get(&proj_a_id).is_some_and(|rows| !rows.is_empty()));
    let initial_auto_tags = collect_auto_tags(&initial);
    assert!(!initial_auto_tags.is_empty(), "expected automatic topic tags from embeddings");
    let initial_encode_calls = encode_calls.load(Ordering::Acquire);
    assert_eq!(initial_encode_calls, 6);
    let initial_files = snapshot_derived(&roots.cache);
    assert_eq!(initial_files.len(), 6, "expected 3 vectors.db and 3 canvas-v2.json files");
    drop(global);
    drop(va);
    drop(vb);
    drop(memory);

    // Restart with prepare() returning Pending to prove zero warmup or writes occur.
    std::thread::sleep(Duration::from_millis(30));
    prepare_pending.store(true, Ordering::Release);
    prepare_calls.store(0, Ordering::Release);
    let reopened = build_service();
    let after = wait_settled(&reopened, 3);
    assert_eq!(prepare_calls.load(Ordering::Acquire), 0);
    assert_eq!(encode_calls.load(Ordering::Acquire), initial_encode_calls);
    assert_eq!(after.edges.len(), initial.edges.len());
    assert_eq!(
        after.cross.get(&proj_a_id).map(Vec::len),
        initial.cross.get(&proj_a_id).map(Vec::len)
    );
    assert_eq!(collect_auto_tags(&after), initial_auto_tags);
    let after_files = snapshot_derived(&roots.cache);
    assert_eq!(after_files, initial_files);

    // Writing one new note triggers incremental encode and cache update only.
    prepare_pending.store(false, Ordering::Release);
    let global = reopened.global_vault().expect("reopened global vault");
    let global_cache = global.cache.with_extension("canvas-v2.json");
    let before_global_bytes = std::fs::read(&global_cache).expect("global cache before edit");
    write_scoped(&global, MemoryScope::Global, "g4.md", "# Harbor crane\nWinch at harbor crane.");
    let grown = wait_settled(&reopened, 6);
    assert_eq!(encode_calls.load(Ordering::Acquire), initial_encode_calls + 1);
    assert!(grown.edges.len() > initial.edges.len());
    let updated_global_bytes = std::fs::read(&global_cache).expect("global cache after edit");
    assert_ne!(updated_global_bytes, before_global_bytes);
    let grown_files = snapshot_derived(&roots.cache);
    drop(global);
    drop(reopened);

    // Third restart with the updated vault again performs zero warmup, encodes, or writes.
    std::thread::sleep(Duration::from_millis(30));
    prepare_pending.store(true, Ordering::Release);
    prepare_calls.store(0, Ordering::Release);
    let third = build_service();
    let third_view = wait_settled(&third, 6);
    assert_eq!(prepare_calls.load(Ordering::Acquire), 0);
    assert_eq!(encode_calls.load(Ordering::Acquire), initial_encode_calls + 1);
    assert_eq!(third_view.edges.len(), grown.edges.len());
    assert_eq!(snapshot_derived(&roots.cache), grown_files);
}

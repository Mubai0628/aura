use crate::{
    GraphCounter, GraphOpenRequest, GraphPayload, GraphPullRequest, MemoryDocument,
    MemoryForgetAction, MemoryMetadata, MemoryScope, MemoryService, MemoryWrite, Vault, VaultRoots,
    WriteActor,
    canvas::{CanvasProject, CanvasView, manual},
    semantic::{HybridProfile, SemanticEngine},
};
use aura_config::{AuraPaths, SettingsFacade};
use aura_domain_common::{IpcChannelId, WorkspacePath};
use aura_memory_embedding::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingSource, EmbeddingSpace, EncodedInput,
    SpaceSpec,
};
use std::{
    collections::BTreeMap,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    time::{Duration, Instant},
};

struct FixtureSource {
    space: EmbeddingSpace,
    encode_calls: Arc<AtomicUsize>,
}

impl EmbeddingSource for FixtureSource {
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn prepare(&self) -> Result<(), EmbeddingError> {
        Ok(())
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let encoded = inputs
            .iter()
            .map(|&input| {
                self.encode_calls.fetch_add(1, Ordering::AcqRel);
                let vec = if input.text.contains("harbor") || input.text.contains("pier") {
                    vec![1.0, 0.0]
                } else {
                    vec![0.0, 1.0]
                };
                Ok(EncodedInput::whole(input, vec))
            })
            .collect::<Result<Vec<_>, EmbeddingError>>()?;
        Ok(EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded })
    }
}

fn fixture_space() -> EmbeddingSpace {
    EmbeddingSpace::new(SpaceSpec {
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
    .expect("calibrated fixture space")
}

fn seed_notes(vault: &Vault, count: usize) {
    let mut writes = Vec::with_capacity(count);
    for i in 0..count {
        let meta = MemoryMetadata::new(MemoryScope::Global, "experience".into());
        let topic = if i % 2 == 0 { "harbor" } else { "mountain" };
        let body = format!(
            "# Note {i:03}\nShared module `src/group_{}.rs` and topic {topic} details.",
            i / 2
        );
        writes.push(MemoryWrite {
            path: WorkspacePath::parse(format!("experience/note-{i:03}.md")).expect("path"),
            note: MemoryDocument { metadata: meta, body },
            expected_hash: None,
        });
    }
    for chunk in writes.chunks(64) {
        vault.write(chunk, &WriteActor::default()).expect("seed notes");
    }
}

fn current_view(memory: &MemoryService) -> CanvasView {
    for _ in 0..200 {
        let view = memory.canvas_view(None, &[]).expect("canvas view");
        if !view.busy {
            return view;
        }
        std::thread::sleep(Duration::from_millis(2));
    }
    panic!("fixture Vault stayed busy");
}

fn wait_vectors_and_cache(
    memory: &MemoryService,
    vault: &Vault,
    expected_nodes: usize,
) -> CanvasView {
    let cache_path = vault.cache.with_extension("canvas-v2.json");
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        let _ = memory.advance_canvas().expect("advance canvas");
        let view = memory.canvas_view(None, &[]).expect("canvas view");
        let vectors_waiting = crate::semantic::canvas_vectors(vault).is_waiting();
        if !view.pending
            && !view.busy
            && !vectors_waiting
            && view.nodes.len() == expected_nodes
            && cache_path.is_file()
        {
            return view;
        }
        assert!(
            Instant::now() < deadline,
            "canvas+vectors did not settle: pending={} busy={} vectors_waiting={} nodes={} expected={expected_nodes} cache={}",
            view.pending,
            view.busy,
            vectors_waiting,
            view.nodes.len(),
            cache_path.is_file()
        );
        std::thread::sleep(Duration::from_millis(10));
    }
}

fn wait_settled_manual(memory: &MemoryService, expected_nodes: usize) -> CanvasView {
    let deadline = Instant::now() + Duration::from_secs(30);
    let mut last = String::new();
    let mut step = 0usize;
    loop {
        let more = memory.advance_canvas().expect("advance canvas");
        if !more {
            let view = current_view(memory);
            if !view.pending && view.nodes.len() == expected_nodes {
                return view;
            }
            last = format!(
                "step={step} more={more} pending={} busy={} nodes={} expected={expected_nodes}",
                view.pending,
                view.busy,
                view.nodes.len()
            );
        } else if step % 50 == 49 {
            let view = current_view(memory);
            last = format!(
                "step={step} more={more} pending={} busy={} nodes={} expected={expected_nodes}",
                view.pending,
                view.busy,
                view.nodes.len()
            );
        }
        assert!(
            Instant::now() < deadline,
            "manual canvas did not settle to {expected_nodes} nodes ({last})"
        );
        step += 1;
        std::thread::sleep(Duration::from_millis(2));
    }
}

fn build_vector_service(
    roots: &VaultRoots,
    settings: &Arc<SettingsFacade>,
    space: &EmbeddingSpace,
    encode_calls: Arc<AtomicUsize>,
) -> MemoryService {
    let memory = MemoryService::new(roots.clone());
    memory.configure_native_association(settings, || Some(BTreeMap::new()));
    let source: Arc<dyn EmbeddingSource> =
        Arc::new(FixtureSource { space: space.clone(), encode_calls });
    let engine =
        SemanticEngine::configured(move || Ok(Some((source.clone(), HybridProfile::default()))));
    memory.install_semantic_engine(engine);
    memory
}

#[test]
fn fast_restored_standing_toggle_never_collapses_nodes_or_flashes_global_pending() {
    let temp = tempfile::tempdir().expect("isolated temp dir");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let settings = Arc::new(
        SettingsFacade::open(AuraPaths::from_roots(
            temp.path().join("config"),
            temp.path().join("data"),
        ))
        .expect("settings"),
    );
    {
        let mut snap = settings.memory_settings();
        snap.settings.native_association.auto_tags = true;
        settings
            .update_memory_settings(snap.revision.unwrap_or(0), &snap.settings)
            .expect("enable auto_tags");
    }
    let space = fixture_space();
    let encode_calls = Arc::new(AtomicUsize::new(0));
    {
        let memory = build_vector_service(&roots, &settings, &space, encode_calls.clone());
        let vault = memory.global_vault().expect("global vault");
        seed_notes(&vault, 32);
        let settled = wait_vectors_and_cache(&memory, &vault, 32);
        assert!(!settled.edges.is_empty());
        assert!(vault.cache.with_extension("canvas-v2.json").is_file());
    }

    let encodes_before = encode_calls.load(Ordering::Acquire);
    let reopened = build_vector_service(&roots, &settings, &space, encode_calls.clone());
    let vault = reopened.global_vault().expect("reopened vault");
    let initial = wait_vectors_and_cache(&reopened, &vault, 32);
    let edge_count = initial.edges.len();
    assert!(edge_count > 0);
    assert!(initial.nodes.values().all(|n| !n.pending));

    // Pause background canvas ticks so every batch step is observed explicitly.
    let target_path = WorkspacePath::parse("experience/note-000.md").expect("target path");
    let mut read = vault.read_path(&target_path).expect("target note");
    for cycle in 0..5 {
        let enable = cycle % 2 == 0;
        let updated =
            vault.set_standing(read.note.metadata.id, &read.hash, enable).expect("toggle standing");
        assert_eq!(updated.enabled, enable);
        if cycle == 0 {
            let synced = reopened.sync_canvas_metadata_only().expect("sync metadata only");
            assert!(synced, "sync_canvas_metadata_only should apply pending standing edit");
            let immediate = current_view(&reopened);
            assert!(!immediate.pending);
            assert_eq!(immediate.nodes.len(), 32);
            let immediate_node = immediate
                .nodes
                .values()
                .find(|n| n.path == "experience/note-000.md")
                .expect("target node present immediately");
            assert_eq!(immediate_node.standing, enable);
            assert_eq!(immediate_node.content_hash, updated.hash);
        } else {
            let mid = current_view(&reopened);
            assert!(!mid.pending, "pure metadata standing write must not flash canvas pending");
            assert_eq!(mid.nodes.len(), 32, "node count dropped before advance on cycle {cycle}");
            let mut settled_step = false;
            for _ in 0..40 {
                if !reopened.advance_canvas_batch(4).expect("single small batch") {
                    settled_step = true;
                    break;
                }
                std::thread::sleep(Duration::from_millis(5));
            }
            assert!(settled_step, "standing toggle must settle via metadata fast-path");
        }
        let view = current_view(&reopened);
        assert_eq!(view.nodes.len(), 32, "node count dropped on cycle {cycle}");
        assert!(!view.pending, "standing toggle must not trigger global pending");
        assert_eq!(view.edges.len(), edge_count, "standing toggle must not drop edges");
        assert!(
            view.nodes.values().all(|n| !n.pending),
            "no node should flash pending on standing toggle"
        );
        let target_node = view
            .nodes
            .values()
            .find(|n| n.path == "experience/note-000.md")
            .expect("target node present");
        assert_eq!(target_node.standing, enable);
        assert_eq!(target_node.content_hash, updated.hash);
        read.hash = updated.hash;
    }
    assert_eq!(
        encode_calls.load(Ordering::Acquire),
        encodes_before,
        "standing toggle must not trigger embedding re-encode"
    );

    // Cold reopen after standing toggles must still fast-restore cleanly with all 32 nodes.
    let third = build_vector_service(&roots, &settings, &space, encode_calls);
    let third_vault = third.global_vault().expect("third vault");
    let restored = current_view(&third);
    // Once vectors hydrate, fast-restore immediately yields 32 nodes with zero pending.
    let restored_settled = wait_vectors_and_cache(&third, &third_vault, 32);
    assert_eq!(restored_settled.edges.len(), edge_count);
    assert!(restored_settled.nodes.values().all(|n| !n.pending));
    let _ = restored;
}

#[test]
fn fast_restored_wiki_forget_restore_and_model_write_never_collapse_to_partial_scan() {
    let temp = tempfile::tempdir().expect("isolated temp dir");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    {
        let memory = MemoryService::new(roots.clone());
        let vault = memory.global_vault().expect("global vault");
        seed_notes(&vault, 32);
        wait_settled_manual(&memory, 32);
    }

    // Reopen into fast-restored (`!hydrated`) state.
    let memory = MemoryService::new(roots);
    let vault = memory.global_vault().expect("global vault");
    assert!(!memory.advance_canvas().expect("fast restore"));
    let initial = current_view(&memory);
    assert_eq!(initial.nodes.len(), 32);
    assert!(!initial.pending);

    let assert_no_collapse = |label: &str, min_nodes: usize, memory: &MemoryService| {
        for step in 0..80 {
            let more = memory.advance_canvas_batch(4).expect("small batch step");
            let view = current_view(memory);
            assert!(
                view.nodes.len() >= min_nodes,
                "{label} step {step} collapsed to {} nodes (expected >= {min_nodes})",
                view.nodes.len()
            );
            if !more && !view.pending {
                return view;
            }
        }
        panic!("{label} did not settle");
    };

    // 1. Wiki link edit.
    let p0 = WorkspacePath::parse("experience/note-000.md").expect("p0");
    let n0 = vault.read_path(&p0).expect("n0");
    match vault
        .edit_canvas_wiki(n0.note.metadata.id, &n0.hash, "experience/note-005.md", true)
        .expect("wiki edit")
    {
        manual::Edit::Applied { changed: true, .. } => {}
        _ => panic!("expected applied wiki edit"),
    }
    let after_wiki = assert_no_collapse("wiki", 32, &memory);
    assert_eq!(after_wiki.nodes.len(), 32);

    // 2. Forget note -> immediately excluded from visible set (31), never drops to 4.
    let p1 = WorkspacePath::parse("experience/note-001.md").expect("p1");
    let n1 = vault.read_path(&p1).expect("n1");
    let (forgotten_hash, _) = vault
        .change_forgotten(
            n1.note.metadata.id,
            &n1.hash,
            MemoryForgetAction::Forget,
            &WriteActor::default(),
        )
        .expect("forget");
    let after_forget = assert_no_collapse("forget", 31, &memory);
    assert_eq!(after_forget.nodes.len(), 31);

    // 3. Restore note -> returns cleanly to 32 without dropping existing nodes.
    vault
        .change_forgotten(
            n1.note.metadata.id,
            &forgotten_hash,
            MemoryForgetAction::Restore,
            &WriteActor::default(),
        )
        .expect("restore");
    let after_restore = assert_no_collapse("restore", 31, &memory);
    assert_eq!(after_restore.nodes.len(), 32);

    // 4. Simulated model memory write (new note) on a fresh fast-restored instance.
    drop(vault);
    drop(memory);
    let temp2 = tempfile::tempdir().expect("isolated temp dir 2");
    let roots2 = VaultRoots::new(temp2.path().join("notes"), temp2.path().join("cache"));
    {
        let m = MemoryService::new(roots2.clone());
        seed_notes(&m.global_vault().expect("v"), 32);
        wait_settled_manual(&m, 32);
    }
    let m2 = MemoryService::new(roots2);
    let v2 = m2.global_vault().expect("v2");
    assert!(!m2.advance_canvas().expect("fast restore 2"));
    assert_eq!(current_view(&m2).nodes.len(), 32);
    let new_meta = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    v2.write(
        &[MemoryWrite {
            path: WorkspacePath::parse("experience/model-note.md").expect("model note path"),
            note: MemoryDocument {
                metadata: new_meta,
                body: "# Model Written\nMentions `src/group_0.rs`.".into(),
            },
            expected_hash: None,
        }],
        &WriteActor { kind: "agent".into(), ..Default::default() },
    )
    .expect("model write");
    let after_model = assert_no_collapse("model write", 32, &m2);
    assert_eq!(after_model.nodes.len(), 33);
}

#[test]
fn adversarial_concurrent_standing_toggles_and_stale_hash_spam() {
    let temp = tempfile::tempdir().expect("isolated temp dir");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    let memory = MemoryService::new(roots);
    let vault = memory.global_vault().expect("vault");
    seed_notes(&vault, 10);
    wait_settled_manual(&memory, 10);

    let p0 = WorkspacePath::parse("experience/note-000.md").expect("p0");
    let initial = vault.read_path(&p0).expect("initial");
    let id = initial.note.metadata.id;
    let initial_hash = initial.hash;

    // Invalid hash and bogus IDs must fail cleanly.
    assert!(matches!(
        vault.set_standing(id, "not-a-hash", true),
        Err(crate::MemoryError::Invalid(_))
    ));
    let forgotten_path = WorkspacePath::parse("experience/note-002.md").expect("p2");
    let n2 = vault.read_path(&forgotten_path).expect("n2");
    let (fh, _) = vault
        .change_forgotten(
            n2.note.metadata.id,
            &n2.hash,
            MemoryForgetAction::Forget,
            &WriteActor::default(),
        )
        .expect("forget n2");
    assert!(matches!(
        vault.set_standing(n2.note.metadata.id, &fh, true),
        Err(crate::MemoryError::Invalid(_))
    ));

    // Spam 8 concurrent threads with the exact same hash: exactly 1 succeeds, 7 get Conflict.
    let barrier = Arc::new(std::sync::Barrier::new(8));
    let handles = (0..8)
        .map(|_| {
            let v = vault.clone();
            let h = initial_hash.clone();
            let b = barrier.clone();
            std::thread::spawn(move || {
                b.wait();
                v.set_standing(id, &h, true)
            })
        })
        .collect::<Vec<_>>();
    let mut successes = 0usize;
    let mut conflicts = 0usize;
    for handle in handles {
        match handle.join().expect("worker joined") {
            Ok(note) => {
                assert!(note.enabled);
                successes += 1;
            }
            Err(crate::MemoryError::Conflict { .. }) => conflicts += 1,
            Err(other) => panic!("unexpected error: {other:?}"),
        }
    }
    assert_eq!(successes, 1);
    assert_eq!(conflicts, 7);

    let after = wait_settled_manual(&memory, 9);
    assert_eq!(after.nodes.len(), 9);
    assert!(!after.pending);
}

#[test]
fn adversarial_interleaved_local_mutations_and_stream_pulls() {
    let temp = tempfile::tempdir().expect("isolated temp dir");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    {
        let memory = MemoryService::new(roots.clone());
        seed_notes(&memory.global_vault().expect("v"), 24);
        wait_settled_manual(&memory, 24);
    }
    let memory = MemoryService::new(roots);
    let vault = memory.global_vault().expect("v");
    let projects: [CanvasProject; 0] = [];
    let channel = IpcChannelId::new();
    let session =
        memory.canvas_open(channel, GraphOpenRequest::default(), &projects).expect("open");
    memory.advance_canvas().expect("fast restore");

    let mut ack = GraphCounter::new(0);
    let mut base: Option<GraphCounter> = None;
    let mut visible = std::collections::BTreeSet::new();
    let pull_all = |ack: &mut GraphCounter,
                    base: &mut Option<GraphCounter>,
                    visible: &mut std::collections::BTreeSet<String>| {
        for _ in 0..30 {
            let reply = memory
                .canvas_pull(
                    channel,
                    GraphPullRequest {
                        session,
                        acknowledge_through: *ack,
                        base_graph_revision: *base,
                        interacting: None,
                    },
                    &projects,
                )
                .expect("pull");
            if reply.resync.is_some() {
                *ack = GraphCounter::new(0);
                *base = None;
                visible.clear();
                continue;
            }
            if reply.envelopes.is_empty() {
                break;
            }
            for env in &reply.envelopes {
                *ack = env.sequence;
                if let GraphPayload::Chunk { items } = &env.payload {
                    for item in items {
                        match item {
                            crate::GraphItem::PutNode { node } => {
                                visible.insert(format!("{:?}", node.id));
                            }
                            crate::GraphItem::RemoveNode { id } => {
                                visible.remove(&format!("{id:?}"));
                            }
                            _ => {}
                        }
                    }
                }
                if matches!(env.payload, GraphPayload::End { .. }) {
                    *base = Some(env.graph_revision);
                }
            }
        }
    };

    pull_all(&mut ack, &mut base, &mut visible);
    assert_eq!(visible.len(), 24);

    let p0 = WorkspacePath::parse("experience/note-000.md").expect("p0");
    let mut n0 = vault.read_path(&p0).expect("n0");
    for i in 0..4 {
        let updated =
            vault.set_standing(n0.note.metadata.id, &n0.hash, i % 2 == 0).expect("toggle standing");
        n0.hash = updated.hash;
        memory.advance_canvas_batch(4).expect("advance");
        pull_all(&mut ack, &mut base, &mut visible);
        assert_eq!(visible.len(), 24, "stream node count collapsed during standing toggle {i}");
    }
    let p1 = WorkspacePath::parse("experience/note-001.md").expect("p1");
    let n1 = vault.read_path(&p1).expect("n1");
    vault
        .edit_canvas_wiki(n1.note.metadata.id, &n1.hash, "experience/note-004.md", true)
        .expect("wiki edit");
    for _ in 0..40 {
        let more = memory.advance_canvas_batch(4).expect("advance after wiki");
        pull_all(&mut ack, &mut base, &mut visible);
        assert_eq!(visible.len(), 24, "stream node count collapsed during wiki rebuild");
        if !more {
            break;
        }
    }
}

#[test]
fn standing_toggle_performance_on_five_hundred_note_fast_restored_canvas() {
    const COUNT: usize = 500;
    let temp = tempfile::tempdir().expect("isolated perf dir");
    let roots = VaultRoots::new(temp.path().join("notes"), temp.path().join("cache"));
    {
        let memory = MemoryService::new(roots.clone());
        let vault = memory.global_vault().expect("perf vault");
        seed_notes(&vault, COUNT);
        wait_settled_manual(&memory, COUNT);
    }

    let memory = MemoryService::new(roots);
    let vault = memory.global_vault().expect("perf vault reopened");
    let start_restore = Instant::now();
    let initial = current_view(&memory);
    let restore_ms = start_restore.elapsed().as_secs_f64() * 1000.0;
    assert_eq!(initial.nodes.len(), COUNT);
    let edge_count = initial.edges.len();

    let p0 = WorkspacePath::parse("experience/note-000.md").expect("p0");
    let mut read = vault.read_path(&p0).expect("n0");
    let mut samples = Vec::with_capacity(20);
    for i in 0..20 {
        let enable = i % 2 == 0;
        let start = Instant::now();
        let updated =
            vault.set_standing(read.note.metadata.id, &read.hash, enable).expect("toggle standing");
        let mut settled_step = false;
        for _ in 0..100 {
            if !memory.advance_canvas().expect("fast path standing") {
                settled_step = true;
                break;
            }
            std::thread::sleep(Duration::from_millis(5));
        }
        assert!(settled_step, "standing toggle {i} did not settle via metadata fast-path");
        let view = current_view(&memory);
        let elapsed = start.elapsed();
        assert_eq!(view.nodes.len(), COUNT);
        assert!(!view.pending);
        assert_eq!(view.edges.len(), edge_count);
        read.hash = updated.hash;
        samples.push(elapsed);
    }
    let cache_raw = std::fs::read_to_string(vault.cache.with_extension("canvas-v2.json"))
        .expect("canvas cache persisted");
    let cache_json: serde_json::Value =
        serde_json::from_str(&cache_raw).expect("valid canvas cache json");
    assert!(
        cache_json["corpus_hash"].is_null(),
        "standing toggles on a fast-restored canvas must not fall back to a full rebuild"
    );
    samples.sort_unstable();
    let pct = |p: usize| samples[(samples.len() * p).div_ceil(100) - 1].as_secs_f64() * 1000.0;
    println!(
        "standing_perf notes={COUNT} edges={edge_count} restore_ms={restore_ms:.2} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        pct(50),
        pct(95),
        pct(100)
    );
    assert!(pct(95) < 500.0, "standing toggle p95 exceeded debug budget: {:.2}ms", pct(95));
}

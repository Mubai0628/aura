use aura_domain_common::{ContentHash, WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryScope, MemorySearch, MemoryService, MemoryWorkspace, MemoryWrite, Vault, VaultRoots,
    recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicU64, Ordering},
    },
    time::{Duration, Instant},
};

use crate::{
    performance_long_queries::measure,
    support::{actor, synthetic_vault as corpus},
};

#[test]
#[ignore = "profiles hybrid ranking and vector backfill without a time budget"]
fn measure_hybrid_vector_pipeline_at_vault_capacity() {
    for after_write in [false, true] {
        let temp = tempfile::tempdir().expect("benchmark TEMP");
        let workspace =
            MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("project") };
        let root = VaultRoots::project(&workspace.root);
        let digest = corpus::generate(&root, 10_000, |_| {});
        if after_write {
            for ordinal in 9_950..10_000 {
                fs::remove_file(root.join(format!("ledger-{ordinal:05}.md")))
                    .expect("room for writer metadata");
            }
        }
        let path = if after_write { "after_write" } else { "repeated" };
        let total = if after_write { 9_950 } else { 10_000 };
        let active = (0..total).filter(|ordinal| !matches!(ordinal % 16, 0 | 2 | 5)).count() as u32;
        println!("semantic_corpus path={path} markdown={total} active={active}");
        let calls = Arc::new(AtomicU64::new(0));
        let count = calls.clone();
        let source: Arc<dyn EmbeddingSource> = Arc::new(
            DeterministicSource::new(
                "384-dimension-throughput",
                384,
                2048,
                move |input: EmbeddingInput<'_>| {
                    let bucket = match input.kind {
                        EmbeddingKind::Query => 0,
                        EmbeddingKind::Note => {
                            count.fetch_add(1, Ordering::Relaxed);
                            ContentHash::sha256(input.text.as_bytes()).hex.as_bytes()[0] as usize
                                % 16
                        }
                    };
                    let mut vector = vec![0.001; 384];
                    vector[bucket] = 1.0;
                    Ok(vector)
                },
            )
            .expect("deterministic space"),
        );
        let engine =
            SemanticEngine::new(move || Ok(Some(source.clone())), HybridProfile::default());
        let service = MemoryService::new(VaultRoots::new(
            temp.path().join("global"),
            temp.path().join("cache"),
        ));
        let vault = service
            .vault(MemoryScope::Project, &workspace)
            .expect("literal index is already ready");
        engine.attach(&vault);
        let start = Instant::now();
        engine.start_if_enabled();
        wait_for_coverage(&vault, active, Duration::from_secs(300));
        let build_time = start.elapsed();
        let coverage = vault.vector_coverage();
        println!("semantic_resident path={path} matrix_bytes={}", vault.resident_vector_bytes());
        assert_eq!((coverage.total, coverage.covered, coverage.withheld), (active, active, 0));
        report(
            path,
            "initial",
            &vault.vector_path(),
            calls.load(Ordering::Relaxed),
            build_time,
            &digest,
        );
        let file = WorkspacePath::parse("ledger-09949.md").expect("generated note");
        let original = vault.read_path(&file).expect("note");
        let mut revision = 0;
        let mut latest = original.hash;
        let mut rebuild_times = Vec::new();
        let mut rebuild_vectors = 0;
        let request = MemorySearch {
            query: "Review the Vault ledger and check the delivery review".into(),
            limit: Some(12),
            ..Default::default()
        };
        measure(path, "cosine_and_fusion", || {
            if after_write {
                revision += 1;
                let mut note = original.note.clone();
                note.body.push_str(&format!("\nVector sample revision {revision}.\n"));
                let write =
                    MemoryWrite { path: file.clone(), note, expected_hash: Some(latest.clone()) };
                let before = calls.load(Ordering::Relaxed);
                latest = vault.write(&[write], &actor()).expect("single revision")[0].clone();
                let start = Instant::now();
                wait_for_coverage(&vault, active, Duration::from_secs(10));
                rebuild_times.push(start.elapsed());
                // Compare the same settled after-write boundary as the lexical timing.
                std::thread::sleep(Duration::from_millis(600));
                let status = vault.status().expect("Vault after watcher settlement");
                assert_eq!(status.watcher_error, None);
                wait_for_coverage(&vault, active, Duration::from_secs(10));
                let encoded = calls.load(Ordering::Relaxed) - before;
                assert_eq!(encoded, 1, "one changed segment needed new encoding");
                rebuild_vectors += encoded;
            }
            let result = recall::search(&[&vault], &request, &[], None);
            assert!(
                !result.incomplete && result.hits.iter().any(|h| h.semantic_similarity.is_some()),
                "{:?}",
                result.failures
            );
            result.semantic_ranking_time
        });
        if after_write {
            let total_time = rebuild_times.iter().sum();
            rebuild_times.sort_unstable();
            println!(
                "semantic_rebuild path={path} samples={} p50_ms={:.2} p95_ms={:.2}",
                rebuild_times.len(),
                rebuild_times[9].as_secs_f64() * 1000.0,
                rebuild_times[18].as_secs_f64() * 1000.0
            );
            report(
                path,
                "single_write",
                &vault.vector_path(),
                rebuild_vectors,
                total_time,
                &digest,
            );
        }
    }
}

fn wait_for_coverage(vault: &Vault, active: u32, maximum_wait: Duration) {
    let start = Instant::now();
    loop {
        let coverage = vault.vector_coverage();
        if !coverage.pending && coverage.covered == active {
            return;
        }
        assert!(start.elapsed() < maximum_wait, "background coverage did not settle: {coverage:?}");
        std::thread::sleep(Duration::from_millis(30));
    }
}

fn report(
    path: &str,
    phase: &str,
    file: &std::path::Path,
    vectors: u64,
    elapsed: Duration,
    digest: &str,
) {
    let sidecar = |suffix: &str| {
        fs::metadata(format!("{}{suffix}", file.display())).map_or(0, |meta| meta.len())
    };
    let bytes = fs::metadata(file).expect("separate vector SQLite file").len();
    println!(
        "semantic_baseline path={path} phase={phase} vectors={vectors} elapsed_ms={:.2} vectors_per_second={:.2} database_bytes={bytes} wal_bytes={} shm_bytes={} manifest_blake3={digest}",
        elapsed.as_secs_f64() * 1_000.0,
        vectors as f64 / elapsed.as_secs_f64(),
        sidecar("-wal"),
        sidecar("-shm")
    );
}

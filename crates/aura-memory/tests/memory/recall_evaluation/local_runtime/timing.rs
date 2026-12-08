use super::assets::{Candidate, StudyResult, milliseconds, requested_candidates};
use crate::support::{actor, synthetic_vault as corpus};
use aura_domain_common::{UtcTimestamp, WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryScope, MemorySearch, MemoryService, MemoryVectorCoverage, MemoryWorkspace, MemoryWrite,
    Vault, VaultRoots,
    recall::{self, association_query},
    semantic::SemanticEngine,
};
use aura_memory_embedding::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, EmbeddingSpace,
    split,
};
use serde_json::json;
use std::{
    fs,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const FULL: usize = 10_000;
const WRITE_ROOM: usize = 50;
const QUERY_SAMPLES: usize = 30;
const WRITE_SAMPLES: usize = 20;
const SELECTED: &str = "minilm-int8-vnni";
const SELECTED_PROFILE: &str = include_str!(concat!(
    env!("CARGO_MANIFEST_DIR"),
    "/../../fixtures/memory/association-n4/frozen.json"
));

#[test]
#[ignore = "profiles preinstalled official local models without downloading any files"]
fn measure_local_embeddings_at_vault_capacity() {
    let mut failed = Vec::new();
    for id in requested_candidates() {
        if let Err(error) = measure(&id) {
            println!("n4_perf_unavailable {}", json!({"candidate":id,"error":error.to_string()}));
            failed.push(id);
        }
    }
    assert!(failed.is_empty(), "some measured models did not complete: {failed:?}");
}

fn measure(id: &str) -> StudyResult<()> {
    let model = Candidate::open(id)?;
    let warm = model.warm()?;
    let source = &model.source;
    let selected = id == SELECTED;
    let installed_bytes = model.package.files.iter().map(|file| file.bytes).sum::<u64>();
    if selected {
        within_budget("validated startup", milliseconds(warm), 3_500.0);
        within_budget("installed MiB", installed_bytes as f64 / 1_048_576.0, 160.0);
    }
    println!(
        "n4_ready {}",
        json!({
            "candidate":id,
            "at":UtcTimestamp::now(),
            "bound_preheat_ms":milliseconds(warm),
            "installed_bytes":installed_bytes,
            "numeric_profile":source.space().spec().numeric_profile,
            "dimensions":source.space().spec().dimensions,
        })
    );

    let temp = tempfile::tempdir()?;
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let root = VaultRoots::project(&workspace.root);
    // Real notes rarely repeat each other, so every segment here is encoded rather than reused.
    let digest = corpus::generate_distinct(&root, FULL);
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = service.vault(MemoryScope::Project, &workspace)?;
    let path = WorkspacePath::parse("ledger-09949.md")?;
    let original = vault.read_path(&path)?;
    let segment = split(&original.note.body, source.space().spec().max_input_bytes)
        .next()
        .expect("benchmark note is nonempty");
    let contextual = contextual_query();
    for (label, text, kind, p95_budget) in [
        ("query-short", "核对交接台账的日期", EmbeddingKind::Query, 12.0),
        ("query-context-320", contextual.as_str(), EmbeddingKind::Query, 35.0),
        ("note-segment", segment, EmbeddingKind::Note, 40.0),
    ] {
        let input = [EmbeddingInput { kind, text }];
        for _ in 0..3 {
            let batch = source.encode(&input)?;
            assert!(!batch.inputs[0].truncated, "{label} is not a full encoding");
        }
        let mut times = Vec::with_capacity(QUERY_SAMPLES);
        for _ in 0..QUERY_SAMPLES {
            let start = Instant::now();
            let batch = source.encode(&input)?;
            times.push(start.elapsed());
            assert!(!batch.inputs[0].truncated, "{label} is not a full encoding");
        }
        let estimate = percentiles(&mut times);
        println!(
            "n4_encoding {}",
            json!({
                "candidate":id,"input":label,"characters":text.chars().count(),
                "utf8_bytes":text.len(),"samples":times.len(),"ms":estimate,
            })
        );
        if selected {
            within_budget(label, estimate[1], p95_budget);
        }
    }

    let counted = Arc::new(CountedSource { source: source.clone(), calls: AtomicUsize::new(0) });
    let active = {
        let counted = counted.clone();
        let profile = if selected {
            let frozen: serde_json::Value = serde_json::from_str(SELECTED_PROFILE)?;
            assert_eq!(frozen["candidate"], id);
            serde_json::from_value(frozen["retrieval"].clone())?
        } else {
            model.package.retrieval
        };
        SemanticEngine::new(move || Ok(Some(counted.clone())), profile)
    };
    active.attach(&vault);
    let full_active = active_notes(FULL);
    let start = Instant::now();
    println!(
        "n4_backfill_begin {}",
        json!({
            "candidate":id,"at":UtcTimestamp::now(),"markdown":FULL,"active":full_active,"corpus":digest,
        })
    );
    active.start_if_enabled();
    let coverage = wait_until_indexed(&vault, full_active, Duration::from_secs(3600))?;
    let backfill_seconds = start.elapsed().as_secs_f64();
    let matrix_bytes = vault.resident_vector_bytes();
    let database_bytes = fs::metadata(vault.vector_path())?.len();
    println!(
        "n4_backfill {}",
        json!({
            "candidate":id, "at":UtcTimestamp::now(), "seconds":backfill_seconds,
            "segments":counted.calls.load(Ordering::Relaxed), "covered":coverage.covered,
            "withheld":coverage.withheld,"matrix_bytes":matrix_bytes,
            "database_bytes":database_bytes,
        })
    );
    if coverage.withheld != 0 {
        return Err(format!(
            "full fixture withheld {} documents: {:?}",
            coverage.withheld, coverage.failure
        )
        .into());
    }

    let search = MemorySearch {
        query: contextual.clone(),
        limit: Some(recall::ASSOCIATION_MAX_CANDIDATES as u32),
        ..Default::default()
    };
    if selected {
        within_budget("full backfill seconds", backfill_seconds, 560.0);
        within_budget("resident matrix MiB", matrix_bytes as f64 / 1_048_576.0, 80.0);
        within_budget("vector file MiB", database_bytes as f64 / 1_048_576.0, 64.0);
        thread::sleep(Duration::from_millis(600));
        wait_until_indexed(&vault, full_active, Duration::from_secs(45))?;
        measure_routes(&vault, &search)?;
    }

    for ordinal in FULL - WRITE_ROOM..FULL {
        fs::remove_file(root.join(format!("ledger-{ordinal:05}.md")))?;
    }
    let remaining = active_notes(FULL - WRITE_ROOM);
    wait_until_indexed(&vault, remaining, Duration::from_secs(45))?;
    let mut revision = original.hash;
    let mut from_submission = Vec::with_capacity(WRITE_SAMPLES);
    let mut from_commit = Vec::with_capacity(WRITE_SAMPLES);
    let mut written_recall = Vec::with_capacity(WRITE_SAMPLES);
    let mut written_ranking = Vec::with_capacity(WRITE_SAMPLES);
    let before = counted.calls.load(Ordering::Relaxed);
    for ordinal in 0..WRITE_SAMPLES {
        let mut note = original.note.clone();
        note.body.push_str(&format!("\nMeasurement revision {ordinal}.\n"));
        let request = MemoryWrite { path: path.clone(), note, expected_hash: Some(revision) };
        let submitted = Instant::now();
        revision = vault.write(&[request], &actor())?.remove(0);
        let committed = Instant::now();
        let available = wait_until_indexed(&vault, remaining, Duration::from_secs(45))?;
        assert_eq!(available.covered, remaining, "the updated revision must be available");
        assert_eq!(available.withheld, 0);
        from_commit.push(committed.elapsed());
        from_submission.push(submitted.elapsed());
        if selected {
            thread::sleep(Duration::from_millis(600));
            wait_until_indexed(&vault, remaining, Duration::from_secs(45))?;
            let (total, ranking) = measure_automatic(&vault, &search);
            written_recall.push(total);
            written_ranking.push(ranking);
        }
    }
    let new_segments = counted.calls.load(Ordering::Relaxed) - before;
    assert!(new_segments >= WRITE_SAMPLES, "every new revision needed new local inference");
    let write_estimate = percentiles(&mut from_submission);
    println!(
        "n4_update {}",
        json!({
            "candidate":id,"samples":WRITE_SAMPLES,"new_segments":new_segments,
            "write_to_vector_ms":write_estimate,
            "commit_to_vector_ms":percentiles(&mut from_commit),
            "database_bytes":fs::metadata(vault.vector_path())?.len(),
        })
    );
    if selected {
        within_budget("write to vector P95", write_estimate[1], 750.0);
        println!(
            "n4_routes {}",
            json!({
                "path":"after_write", "samples":WRITE_SAMPLES,
                "automatic_ms":percentiles(&mut written_recall),
                "cosine_and_fusion_ms":percentiles(&mut written_ranking)
            })
        );
    }
    Ok(())
}

fn within_budget(label: &str, observed: f64, ceiling: f64) {
    assert!(observed <= ceiling, "{label}: {observed:.2} above proposed limit {ceiling}");
}

fn measure_automatic(vault: &Vault, search: &MemorySearch) -> (Duration, Duration) {
    let start = Instant::now();
    let result = recall::search(&[vault], search, &[], None);
    let elapsed = start.elapsed();
    assert!(result.semantic_requested && !result.incomplete, "{:?}", result.failures);
    assert!(result.semantic_ranking_time > Duration::ZERO);
    (elapsed, result.semantic_ranking_time)
}

fn measure_routes(vault: &Vault, search: &MemorySearch) -> StudyResult<()> {
    let mut automatic = Vec::new();
    let mut ranking = Vec::new();
    let mut tool = Vec::new();
    for _ in 0..WRITE_SAMPLES {
        let (total, cosine) = measure_automatic(vault, search);
        automatic.push(total);
        ranking.push(cosine);

        let start = Instant::now();
        let results = vault.search(search)?;
        tool.push(start.elapsed());
        assert!(!results.hits.is_empty());
    }
    println!(
        "n4_routes {}",
        json!({
            "path":"same_query", "samples":WRITE_SAMPLES,
            "automatic_ms":percentiles(&mut automatic),
            "cosine_and_fusion_ms":percentiles(&mut ranking),
            "tool_ms":percentiles(&mut tool),
        })
    );
    Ok(())
}

fn contextual_query() -> String {
    let query = association_query(
        Some("继续核对交付汇总。 Verify the transfer date before filing."),
        ["ledger-04200.md", "check the current delivery handoff record"],
        [
            "The current paper register is delayed; reconcile the staged entries with the reference sheet.",
            "The reviewer left two open items: who signed the last row, and which date belongs on the source copy.",
            "Keep all confirmed fields, then prepare an updated delivery checklist for the afternoon review.",
        ],
    );
    let trimmed: String = query.chars().take(320).collect();
    assert_eq!(trimmed.chars().count(), 320);
    trimmed
}

fn active_notes(total: usize) -> u32 {
    (0..total).filter(|ordinal| !matches!(ordinal % 16, 0 | 2 | 5)).count() as u32
}

fn wait_until_indexed(
    vault: &Vault,
    expected: u32,
    limit: Duration,
) -> StudyResult<MemoryVectorCoverage> {
    let start = Instant::now();
    loop {
        let state = vault.vector_coverage();
        if state.total == expected && state.covered + state.withheld == expected && !state.pending {
            return Ok(state);
        }
        if start.elapsed() >= limit {
            return Err(format!("coverage did not settle after {limit:?}: {state:?}").into());
        }
        thread::sleep(Duration::from_millis(20));
    }
}

fn percentiles(times: &mut [Duration]) -> [f64; 2] {
    times.sort_unstable();
    [50, 95].map(|p| milliseconds(times[(p * times.len()).div_ceil(100) - 1]))
}

struct CountedSource {
    source: Arc<dyn EmbeddingSource>,
    calls: AtomicUsize,
}

impl EmbeddingSource for CountedSource {
    fn space(&self) -> &EmbeddingSpace {
        self.source.space()
    }

    fn prepare(&self) -> Result<(), EmbeddingError> {
        self.source.prepare()
    }

    fn ready_for_cache(&self) -> bool {
        self.source.ready_for_cache()
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let output = self.source.encode(inputs)?;
        let notes = inputs.iter().filter(|input| matches!(input.kind, EmbeddingKind::Note)).count();
        self.calls.fetch_add(notes, Ordering::Relaxed);
        Ok(output)
    }
}

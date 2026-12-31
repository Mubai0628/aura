use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryCandidate, MemoryCandidateContent, MemoryMaintenanceOutput, MemoryScope, MemorySearch,
    MemoryService, MemoryWorkspace, Vault, VaultRoots, VaultScope, WriteActor,
};
use aura_persistence_core::Connection;
use aura_persistence_v2::{memory::MemoryIndex, retrieval::QueryTerms};
use serde_json::json;
use std::{
    collections::BTreeSet,
    fs,
    path::Path,
    time::{Duration, Instant},
};

use crate::support::{actor, synthetic_vault as corpus};

const SAMPLES: usize = 20;
const CANDIDATES: u32 = 20;
const FIRST_OPEN_SAMPLES: usize = 5;
const CACHE_MAX_BYTES: u64 = 171_420_876;

#[test]
fn measure_vault_operations_1000() {
    measure_vault(1_000);
}

#[test]
fn measure_vault_operations_10000() {
    measure_vault(10_000);
}

#[test]
fn measure_full_rank_fallback_and_common_terms() {
    let count = 10_000;
    let temp = tempfile::tempdir().expect("performance TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let root = VaultRoots::project(&workspace.root);
    let digest = corpus::generate(&root, count, |_| {});
    println!("corpus={count} setup=one_import manifest_blake3={digest}");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let cache_root = roots.cache.clone();
    let service = MemoryService::new(roots);
    let vault = service.vault(MemoryScope::Project, &workspace).expect("benchmark Vault");
    let cache = cache_root.join(format!("{}.db", vault.identity()));
    let db = Connection::open(cache).expect("cached candidate counts");
    let category = "architecture";
    assert_full_rank_fallback(&db, corpus::QUERY, category);

    let fallback = measure_tool_query(
        count,
        "filtered_full_rank_limit_20",
        &service,
        &workspace,
        corpus::QUERY,
        Some(category),
    );
    // The filtered rank scan sorts every match, so it keeps a bound of its own.
    assert!(
        fallback <= Duration::from_millis(150),
        "filtered_full_rank_limit_20 {fallback:?} exceeds 150 ms"
    );
    let single_term = "ledger";
    println!("wide_original={:?} wide_single_term={single_term:?}", corpus::QUERY);
    for (name, query) in [("original", corpus::QUERY), ("single_term", single_term)] {
        measure_tool_query(count, &format!("wide_tool_{name}"), &service, &workspace, query, None);
        measure_maintenance_candidates(count, &format!("wide_maintenance_{name}"), query, &vault);
    }

    let mut evidence = [[0; 2]; 2];
    let disambiguators = ["00033", "00241", "04011", "07207"];
    for id in disambiguators {
        let path = format!("ledger-{id}.md");
        let full = format!("{} {id}", corpus::QUERY);
        for (choice, query) in [full.as_str(), id].into_iter().enumerate() {
            let request = recall_request(query);
            let tool = vault.search(&request).expect("tool evidence").hits;
            let recall = vault.search_related(&request).expect("automatic evidence").hits;
            for (mode, hits) in [tool, recall].into_iter().enumerate() {
                let paths = hits.iter().map(|hit| hit.path.as_str()).collect::<Vec<_>>();
                evidence[mode][choice] += usize::from(paths.contains(&path.as_str()));
                println!(
                    "wide_evidence mode={mode} single_term={} expected={path} paths={paths:?}",
                    choice == 1
                );
            }
        }
    }
    println!(
        "wide_evidence_at_3 total={} tool_original={} tool_single_term={} recall_original={} recall_single_term={}",
        disambiguators.len(),
        evidence[0][0],
        evidence[0][1],
        evidence[1][0],
        evidence[1][1]
    );
    assert_eq!(evidence, [[4, 4], [4, 4]]);
}

fn assert_full_rank_fallback(db: &Connection, query: &str, category: &str) {
    let reader = MemoryIndex::open_reader(Path::new(db.path().expect("test cache path")))
        .expect("real cache reader");
    let request = MemorySearch {
        query: query.into(),
        category: Some(category.into()),
        limit: Some(20),
        ..Default::default()
    };
    let terms = reader.select_query_terms(&request, false).expect("production word selection");
    let fts = terms.fts();
    assert_eq!(fts, QueryTerms::new("ledger").fts());
    let (window, eligible): (u32, u32) = db
        .query_row(
            "WITH head AS MATERIALIZED (
              SELECT rowid AS id,bm25(memory_fts) AS score FROM memory_fts
              WHERE memory_fts MATCH ?1 ORDER BY score,id LIMIT 160
         )
         SELECT count(*),sum(e.valid=1 AND e.category=?2
             AND e.status NOT IN ('forgotten','archived','superseded'))
         FROM head JOIN memory_fts f ON f.rowid=head.id
         JOIN memory_entries e ON e.relative_path=f.relative_path",
            (fts, category),
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .expect("rank window eligibility");
    assert_eq!(window, 160);
    assert!(eligible < 80, "the initial window alone must miss eligible results");
    let found = reader.ranked_candidates(&request, &terms, 80).expect("full ranked fallback");
    assert_eq!(found.len(), 80);
    println!(
        "full_rank_fallback window={window} eligible_in_window={eligible} returned={}",
        found.len()
    );
}

fn measure_tool_query(
    count: usize,
    operation: &str,
    service: &MemoryService,
    workspace: &MemoryWorkspace,
    query: &str,
    category: Option<&str>,
) -> Duration {
    let input = json!({"scope":"project","queries":[{"fields":["body"],"query":query,"limit":20,"category":category}]});
    let actor = WriteActor { session_id: Some(aura_domain_common::SessionId::new()), ..actor() };
    measure(count, operation, || {
        let start = Instant::now();
        let result = service.invoke("memory.search", &input, workspace, &actor).expect("search");
        let elapsed = start.elapsed();
        assert_eq!(result["results"][0]["hits"].as_array().expect("tool hits").len(), 20);
        elapsed
    })
}

fn measure_vault(count: usize) {
    let temp = tempfile::tempdir().expect("performance TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let root = VaultRoots::project(&workspace.root);
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let digest = corpus::generate(&root, count, |_| {});
    println!(
        "corpus={count} preparation=one_import seed={:#x} manifest_blake3={digest}",
        corpus::SEED
    );
    let scope = VaultScope::Project { workspace_id: workspace.workspace_id };
    let identity = blake3::hash(
        fs::canonicalize(&root).expect("root").to_string_lossy().to_lowercase().as_bytes(),
    )
    .to_hex()
    .to_string();
    let cache = roots.cache.join(format!("{identity}.db"));
    let first_open = measure_import(count, &root, scope, &cache);
    let reopen = measure(count, "open_unchanged", || {
        let start = Instant::now();
        let reopened = Vault::open(root.clone(), scope, &cache).expect("reopen pre-existing cache");
        let elapsed = start.elapsed();
        drop(reopened);
        elapsed
    });
    let mut cache_bytes = 0;
    for (kind, path) in [("db_bytes", cache.clone()), ("wal_bytes", cache.with_extension("db-wal"))]
    {
        let bytes = fs::metadata(path).map_or_else(
            |error| {
                assert_eq!(error.kind(), std::io::ErrorKind::NotFound);
                assert_eq!(kind, "wal_bytes");
                0
            },
            |metadata| metadata.len(),
        );
        cache_bytes += bytes;
        println!("corpus={count} {kind}={bytes}");
    }

    let service = MemoryService::new(roots);
    let vault = service.vault(MemoryScope::Project, &workspace).expect("live Vault with watcher");
    let external_edit = measure_external_update(count, &vault);
    let input =
        json!({"scope":"project","queries":[{"fields":["body"],"query":corpus::QUERY,"limit":20}]});
    let caller = WriteActor { session_id: Some(aura_domain_common::SessionId::new()), ..actor() };
    let tool_search = measure(count, "memory_search_limit_20", || {
        let start = Instant::now();
        let found = service.invoke("memory.search", &input, &workspace, &caller).expect("search");
        let elapsed = start.elapsed();
        assert_eq!(found["results"][0]["hits"].as_array().expect("hits").len(), 20);
        elapsed
    });
    let conversation = aura_memory::WriteActor {
        session_id: Some(aura_domain_common::SessionId::new()),
        ..actor()
    };
    let numbered_search =
        measure_published_search(count, &service, &workspace, &conversation, &cache);
    let auto_recall = measure(count, "automatic_recall_vault", || {
        let start = Instant::now();
        let result = vault.search_related(&recall_request(corpus::QUERY)).expect("recall");
        let elapsed = start.elapsed();
        assert!(!result.incomplete);
        assert_eq!(result.hits.len(), 3);
        elapsed
    });
    let input = json!({"scope":"project","limit":10});
    let list_recent = measure(count, "list_recent", || {
        let (result, elapsed, stages) = timed_search(|| {
            service
                .invoke("memory.list_recent", &input, &workspace, &actor())
                .expect("memory.list_recent")
        });
        println!(
            "corpus={count} list_recent_sample elapsed_ms={:.2} {}",
            elapsed.as_secs_f64() * 1000.0,
            phase_times(stages)
        );
        assert_eq!(result["hits"].as_array().expect("recent hits").len(), 10);
        elapsed
    });
    let maintenance_candidates = measure_maintenance_candidates(
        count,
        "maintenance_candidates_one_vault",
        "版本留档",
        &vault,
    );
    let maintenance_broad = measure_maintenance_candidates(
        count,
        "maintenance_candidates_broad",
        corpus::QUERY,
        &vault,
    );
    let maintenance_write = measure_maintenance_write(count, &service, &workspace, &vault);
    if count == 10_000 {
        let mut failures = Vec::new();
        for (op, took, max_ms) in [
            ("first_open_max", first_open, 20_000),
            ("open_unchanged", reopen, 2_000),
            ("external_edit_to_searchable", external_edit, 500),
            ("memory_search_limit_20", tool_search, 60),
            ("published_memory_search_limit_20", numbered_search, 60),
            ("automatic_recall_vault", auto_recall, 100),
            ("list_recent", list_recent, 30),
            ("maintenance_candidates_one_vault", maintenance_candidates, 30),
            // A query most notes match ranks them all; it keeps its own bound.
            ("maintenance_candidates_broad", maintenance_broad, 100),
            ("maintenance_write_20", maintenance_write, 330),
        ] {
            if took > Duration::from_millis(max_ms) {
                failures.push(format!("{op} {took:?} exceeds {max_ms} ms"));
            }
        }
        if cache_bytes > CACHE_MAX_BYTES {
            failures.push(format!("cache {cache_bytes} B exceeds {CACHE_MAX_BYTES} B"));
        }
        assert!(failures.is_empty(), "{}", failures.join("\n"));
    }
}

fn measure_published_search(
    count: usize,
    service: &MemoryService,
    workspace: &MemoryWorkspace,
    conversation: &aura_memory::WriteActor,
    cache: &Path,
) -> Duration {
    let queries = [corpus::QUERY, "交付复盘", "台账校验", "版本留档", "结果核对"];
    // Distinct text can select the same FTS terms. Check the actual keys on a separate reader.
    let reader = MemoryIndex::open_reader(cache).expect("query keys");
    let keys: BTreeSet<_> = queries
        .iter()
        .map(|query| {
            let request = MemorySearch { query: (*query).into(), ..Default::default() };
            let terms = reader.select_query_terms(&request, false).expect("selected terms");
            assert!(!terms.is_empty(), "empty query key for {query}");
            terms.fts()
        })
        .collect();
    assert_eq!(keys.len(), queries.len(), "sampled queries need distinct BM25 windows");
    drop(reader);
    let mut seen = BTreeSet::new();
    let mut sample = |index: usize, ordinal| {
        let query = queries[index];
        let input =
            json!({"scope":"project","queries":[{"fields":["body"],"query":query,"limit":20}]});
        numbered_search_sample(count, ordinal, query, &mut seen, || {
            service
                .invoke_native("memory.search", &input, workspace, conversation)
                .expect("published search with the active conversation")
        })
    };
    sample(0, None);
    let mut ordinal = 0;
    measure(count, "published_memory_search_limit_20", || {
        ordinal += 1;
        sample(ordinal % queries.len(), Some(ordinal))
    })
}

type ProbeTimings = Vec<(&'static str, Duration)>;

fn timed_search<T>(search: impl FnOnce() -> T) -> (T, Duration, ProbeTimings) {
    #[cfg(feature = "test-fixtures")]
    {
        aura_memory::search_probe::measure(search)
    }
    #[cfg(not(feature = "test-fixtures"))]
    {
        let start = Instant::now();
        (search(), start.elapsed(), Vec::new())
    }
}

fn phase_times(stages: ProbeTimings) -> String {
    stages
        .into_iter()
        .map(|(stage, took)| format!("{stage}_ms={:.2}", took.as_secs_f64() * 1000.0))
        .collect::<Vec<_>>()
        .join(" ")
}

fn numbered_search_sample(
    count: usize,
    ordinal: Option<usize>,
    query: &str,
    seen: &mut BTreeSet<String>,
    search: impl FnOnce() -> serde_json::Value,
) -> Duration {
    let (result, elapsed, stages) = timed_search(search);
    let hits = result["results"][0]["hits"].as_array().expect("published search results");
    assert_eq!(hits.len(), 20);
    let before = seen.len();
    for hit in hits {
        seen.insert(hit["reference"].as_str().expect("direct number").to_owned());
        for neighbor in hit["related"].as_array().into_iter().flatten() {
            seen.insert(neighbor["reference"].as_str().expect("related number").to_owned());
        }
    }
    let new_numbers = seen.len() - before;
    #[cfg(feature = "test-fixtures")]
    assert_eq!(stages.iter().any(|(stage, _)| *stage == "ledger_write"), new_numbers != 0);
    let label = ordinal.map_or_else(
        || "published_search_first_use".to_owned(),
        |i| format!("published_search_sample={i}"),
    );
    #[cfg(feature = "test-fixtures")]
    assert!(
        stages.iter().any(|(stage, _)| *stage == "field_search"),
        "search time charged to graph lookup"
    );
    let phases = phase_times(stages);
    println!(
        "corpus={count} {label} query={query:?} new_numbers={new_numbers} elapsed_ms={:.2} {phases}",
        elapsed.as_secs_f64() * 1000.0
    );
    elapsed
}

fn measure_maintenance_candidates(
    count: usize,
    operation: &str,
    query: &str,
    vault: &Vault,
) -> Duration {
    println!("corpus={count} operation_query={operation} query={query:?}");
    measure(count, operation, || {
        let start = Instant::now();
        let candidates = vault.maintenance_candidates(query).expect("maintenance selection");
        let elapsed = start.elapsed();
        assert!((8..=11).contains(&candidates.len()), "bounded candidates or overlaps");
        assert!(candidates.iter().all(|candidate| !candidate.body.is_empty()));
        elapsed
    })
}

fn measure_import(
    count: usize,
    root: &std::path::Path,
    scope: VaultScope,
    cache: &std::path::Path,
) -> Duration {
    let samples = (0..FIRST_OPEN_SAMPLES)
        .map(|sample| {
            let fresh = if sample + 1 == FIRST_OPEN_SAMPLES {
                cache.to_owned()
            } else {
                cache.with_file_name(format!("first-{sample}.db"))
            };
            assert!(!fresh.exists(), "first open requires a new cache");
            let start = Instant::now();
            let vault =
                Vault::open(root.to_owned(), scope, &fresh).expect("one open indexes all notes");
            let elapsed = start.elapsed();
            assert_eq!(vault.status().expect("index status").invalid, 0);
            let rows = MemoryIndex::open_reader(&fresh)
                .expect("cache reader")
                .files()
                .expect("indexed rows");
            assert_eq!(rows.len(), count);
            drop(vault);
            println!(
                "corpus={count} first_open_sample={} elapsed_ms={:.2}",
                sample + 1,
                elapsed.as_secs_f64() * 1_000.0
            );
            elapsed
        })
        .collect::<Vec<_>>();
    summarize(count, "first_open", samples)
}

fn recall_request(query: &str) -> MemorySearch {
    MemorySearch { query: query.into(), limit: Some(3), ..Default::default() }
}

fn measure_external_update(count: usize, vault: &Vault) -> Duration {
    let file = vault.root().join(corpus::EDITED_PATH);
    let original = fs::read_to_string(&file).expect("synthetic original Markdown");
    let mut ordinal = 0;
    measure(count, "external_edit_to_searchable", || {
        ordinal += 1;
        let marker = format!("revisionmarker{ordinal:04}");
        let updated = format!("{original}\n{marker}\n");
        let expected = blake3::hash(updated.as_bytes()).to_hex().to_string();
        let query = recall_request(&marker);
        let start = Instant::now();
        fs::write(&file, updated).expect("external update");
        loop {
            let hits = vault.search(&query).expect("watcher search");
            if hits.hits.iter().any(|hit| hit.path == corpus::EDITED_PATH && hit.hash == expected) {
                break start.elapsed();
            }
            assert!(start.elapsed() < Duration::from_secs(10), "watcher did not index {marker}");
            std::thread::sleep(Duration::from_millis(10));
        }
    })
}

fn measure_maintenance_write(
    count: usize,
    service: &MemoryService,
    workspace: &MemoryWorkspace,
    vault: &Vault,
) -> Duration {
    if count == 10_000 {
        let slots = (count - CANDIDATES as usize..count)
            .map(|n| {
                let path = WorkspacePath::parse(format!("ledger-{n:05}.md")).expect("corpus path");
                let note = vault.read_path(&path).expect("note occupying the slot");
                (note.note.metadata.id, note.hash)
            })
            .collect::<Vec<_>>();
        vault.delete(&slots, &actor()).expect("reserve the batch slots");
        println!("batch starts with {} notes and fills the Vault", count - slots.len());
    }
    let output = MemoryMaintenanceOutput {
        schema_version: 1,
        candidates: (0..CANDIDATES)
            .map(|ordinal| MemoryCandidate::Create {
                scope: MemoryScope::Project,
                path: WorkspacePath::parse(format!("organized-{ordinal:02}.md"))
                    .expect("fixture path"),
                content: MemoryCandidateContent {
                    structured_evidence: None,
                    category: "rules".into(),
                    body: format!("# Vault ledger / 台账\n新增的已验证决定 {ordinal:02}。\n"),
                    basis: "本轮已验证的工具回执".into(),
                    tags: vec![],
                    confidence: None,
                    importance: None,
                },
            })
            .collect(),
        events: vec![],
    };
    let actor = actor();
    measure(count, "maintenance_write_20", || {
        let start = Instant::now();
        let saved = service
            .apply_maintenance(&output, workspace, &actor, "performance-fixture", 30, || true)
            .expect("store twenty scripted candidates");
        let elapsed = start.elapsed();
        assert_eq!(saved.created, CANDIDATES);
        let written = output
            .candidates
            .iter()
            .map(|candidate| {
                let MemoryCandidate::Create { path, .. } = candidate else { unreachable!() };
                let note = vault.read_path(path).expect("read candidate for cleanup");
                (note.note.metadata.id, note.hash)
            })
            .collect::<Vec<_>>();
        vault.delete(&written, &actor).expect("restore the corpus size between samples");
        elapsed
    })
}

fn measure(count: usize, operation: &str, mut sample: impl FnMut() -> Duration) -> Duration {
    println!("corpus={count} measuring={operation} samples={SAMPLES}");
    summarize(count, operation, (0..SAMPLES).map(|_| sample()).collect())
}

fn summarize(count: usize, operation: &str, mut values: Vec<Duration>) -> Duration {
    values.sort_unstable();
    let samples = values.len();
    let percentile = |p: usize| values[(samples * p).div_ceil(100) - 1];
    println!(
        "corpus={count} operation={operation} samples={samples} p50_ms={:.2} p95_ms={:.2}",
        percentile(50).as_secs_f64() * 1_000.0,
        percentile(95).as_secs_f64() * 1_000.0,
    );
    percentile(95)
}

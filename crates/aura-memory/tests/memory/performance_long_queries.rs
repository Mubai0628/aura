use aura_domain_common::WorkspaceId;
use aura_memory::{
    MemoryScope, MemorySearch, MemoryService, MemoryWorkspace, VaultRoots,
    recall::{ASSOCIATION_MAX_CANDIDATES, association_query},
};
use aura_persistence_v2::memory::MemoryIndex;
use std::time::{Duration, Instant};

use crate::support::synthetic_vault as corpus;

const SAMPLES: usize = 20;
const MAX_P95: Duration = Duration::from_millis(100);

pub(super) fn queries() -> [(&'static str, &'static str); 3] {
    [
        (
            "zh_instruction",
            "请帮我整理这次交付复盘的结论。复核人应先查看原始记录，再核对结论；本条记录用于台账校验和版本留档，也要做结果核对。整理时先列出本周完成的模块、每个模块的测试结果和仍未解决的问题，再说明哪些改动需要回滚，哪些可以直接发布。对每条结论注明出处，引用原始记录里的编号，不要只写印象。如果两份记录互相矛盾，保留双方原文并标出差异，交给负责人决定。最后按优先级排序，给出下一步的负责人和预计完成时间，并提醒大家在发布前再核对一次台账。所有日期使用年月日格式，金额保留两位小数，文件名用小写字母和连字符。完成后把结果写进交付目录，并在周会上逐条说明每项改动的原因与影响范围。",
        ),
        (
            "zh_corpus_phrases",
            "台账 又称 本条记录用于交付复盘 本条记录用于台账校验 本条记录用于版本留档 本条记录用于结果核对 复核人应先查看原始记录，再核对结论。",
        ),
        (
            "en_instruction",
            "Please review the Vault ledger before the delivery review. Verify the source before using this ledger entry, check each reference entry, compare the Provision Register with the delivery notes, and list every entry whose source cannot be verified. Use the ledger review checklist, record the reference for each entry, and summarize the delivery review results.",
        ),
    ]
}

#[test]
fn measure_long_instructions_on_10000_notes() {
    let temp = tempfile::tempdir().expect("performance TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let root = VaultRoots::project(&workspace.root);
    let digest = corpus::generate(&root, 10_000, |_| {});
    println!("corpus=10000 setup=one_import manifest_blake3={digest}");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let cache = roots.cache.clone();
    let service = MemoryService::new(roots);
    let vault = service.vault(MemoryScope::Project, &workspace).expect("benchmark Vault");
    let path = cache.join(format!("{}.db", vault.identity()));
    let index = MemoryIndex::open_reader(&path).expect("cache reader");
    let mut failures = Vec::new();
    for (name, query) in queries() {
        let recall = MemorySearch { query: query.into(), limit: Some(3), ..Default::default() };
        let tool = MemorySearch { query: query.into(), limit: Some(20), ..Default::default() };
        let selected = index.select_query_terms(&recall, true).expect("selection");
        println!(
            "long_query name={name} chars={} selected={:?}",
            query.chars().count(),
            selected.fts()
        );
        measure(name, "select_terms_with_synonyms", || {
            let start = Instant::now();
            index.select_query_terms(&recall, true).expect("selection");
            start.elapsed()
        });
        let automatic = measure(name, "automatic_recall_vault", || {
            let start = Instant::now();
            let result = vault.search_related(&recall).expect("recall");
            let elapsed = start.elapsed();
            assert!(!result.incomplete);
            elapsed
        });
        let tool = measure(name, "memory_search_limit_20", || {
            let start = Instant::now();
            let result = vault.search(&tool).expect("tool search");
            let elapsed = start.elapsed();
            assert!(!result.incomplete);
            elapsed
        });
        let maintenance = measure(name, "maintenance_candidates", || {
            let start = Instant::now();
            vault.maintenance_candidates(query).expect("maintenance candidates");
            start.elapsed()
        });
        for (operation, p95) in [
            ("automatic_recall_vault", automatic),
            ("memory_search_limit_20", tool),
            ("maintenance_candidates", maintenance),
        ] {
            if p95 > MAX_P95 {
                failures.push(format!("{name} {operation}: {p95:?} exceeds {MAX_P95:?}"));
            }
        }
    }
    assert!(failures.is_empty(), "{}", failures.join("\n"));
}

#[test]
fn measure_contextual_recall_on_10000_notes() {
    let temp = tempfile::tempdir().expect("performance TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let digest = corpus::generate(&VaultRoots::project(&workspace.root), 10_000, |_| {});
    println!("corpus=10000 manifest_blake3={digest}");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = service.vault(MemoryScope::Project, &workspace).expect("benchmark Vault");
    let latest = "继续复核台账并整理交付中的待核对项目。";
    let task = [
        "ledger-00001.md",
        "确认交付复盘的核对结果",
        "Review the Vault ledger and verify each reference entry",
    ];
    let rounds = [
        "The Provision Register tracks delivery review.",
        "复核人应先查看原始记录，再核对结论。",
        "Read the ledger before filing the handoff.",
    ];
    let p95 = measure("zh_en_contextual", "automatic_recall_vault_12", || {
        let start = Instant::now();
        let query = association_query(Some(latest), task, rounds);
        let request = MemorySearch {
            query,
            limit: Some(ASSOCIATION_MAX_CANDIDATES as u32),
            ..Default::default()
        };
        let result = vault.search_related(&request).expect("recall");
        let elapsed = start.elapsed();
        assert!(!result.incomplete && !result.hits.is_empty());
        elapsed
    });
    assert!(p95 <= MAX_P95, "contextual automatic recall: {p95:?} exceeds {MAX_P95:?}");
}

pub(super) fn measure(
    name: &str,
    operation: &str,
    mut sample: impl FnMut() -> Duration,
) -> Duration {
    let mut values = (0..SAMPLES).map(|_| sample()).collect::<Vec<_>>();
    values.sort_unstable();
    let percentile = |p: usize| values[(SAMPLES * p).div_ceil(100) - 1];
    println!(
        "long_query name={name} operation={operation} samples={SAMPLES} p50_ms={:.2} p95_ms={:.2} max_ms={:.2}",
        percentile(50).as_secs_f64() * 1_000.0,
        percentile(95).as_secs_f64() * 1_000.0,
        percentile(100).as_secs_f64() * 1_000.0
    );
    percentile(95)
}

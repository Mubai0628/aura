//! Large-vault (2,500 notes, ~7,500 links) index-plan and latency regression benchmark.
use aura_domain_common::{MemoryId, WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryCandidate, MemoryCandidateContent, MemoryMaintenanceOutput, MemoryScope, MemorySearch,
    MemoryService, MemoryWorkspace, VaultRoots,
    recall::{CachedRecall, search_for_task},
    semantic::vector_cache_revision,
};
use aura_persistence_core::Connection;
use aura_persistence_v2::memory::MemoryIndex;
use std::{
    collections::BTreeSet,
    fs,
    time::{Duration, Instant},
};

use crate::support::actor;

const NOTE_COUNT: usize = 2_500;
const SAMPLES: usize = 20;

fn percentile(mut values: Vec<Duration>, pct: usize) -> Duration {
    values.sort_unstable();
    let idx = (values.len().saturating_sub(1) * pct) / 100;
    values[idx]
}

fn generate_dense_vault(root: &std::path::Path) {
    let mut ids = Vec::with_capacity(NOTE_COUNT);
    for i in 0..NOTE_COUNT {
        let tail = format!("{:026}", i + 1);
        ids.push(format!("mem_{tail}"));
    }
    for i in 0..NOTE_COUNT {
        let (dir, category, importance) = if i < 150 {
            ("conventions", if i % 2 == 0 { "conventions" } else { "decisions" }, 4 + (i % 2) as u8)
        } else if i % 5 == 0 {
            ("commands", "commands", 3)
        } else if i % 5 == 1 {
            ("known-issues", "known-issues", 3)
        } else {
            ("experience", "experience", 2 + (i % 3) as u8)
        };
        let folder = root.join(dir);
        fs::create_dir_all(&folder).expect("category dir");
        let r1 = &ids[(i + 1) % NOTE_COUNT];
        let r2 = &ids[(i + 7) % NOTE_COUNT];
        let r3 = &ids[(i + 31) % NOTE_COUNT];
        let title = if i == 42 {
            "Windows 构建脚本避坑指南".to_owned()
        } else if i == 10 {
            "全局格式约定：严禁表格".to_owned()
        } else {
            format!("模块 {i:04} 工程经验与规范")
        };
        let extra = if i == 42 {
            "- 运行 scripts/build_check.mjs 遇 ERR_WIN_PATH 必须附加 --windows-safe 参数。\n"
        } else if i == 10 {
            "- 所有技术对比回复统一采用要点列表，严禁使用 Markdown 表格。\n"
        } else {
            "- 常规检查与构建参数记录，支持关键字检索与关联图遍历。\n"
        };
        let content = format!(
            "---\n\
schema_version: 1\n\
id: \"{}\"\n\
scope: \"project\"\n\
category: \"{category}\"\n\
status: \"active\"\n\
confidence: 0.95\n\
importance: {importance}\n\
recall_weight: 1\n\
created_at: \"2026-11-01T00:00:00Z\"\n\
updated_at: \"2026-12-{:02}T{:02}:{:02}:00Z\"\n\
last_confirmed_at: null\n\
source_sessions: []\n\
source_events: []\n\
tags: [\"perf\", \"grp-{}\"]\n\
related_ids: [\"{r1}\", \"{r2}\", \"{r3}\"]\n\
supersedes_ids: []\n\
conflicts_with_ids: []\n\
---\n\
# {title}\n\
{extra}\
- 相关编号：item-{i:04}，模块路径 src/mod_{:02}/handler.rs。\n",
            ids[i],
            1 + (i % 28),
            i % 24,
            (i * 7) % 60,
            i % 25,
            i % 20,
        );
        fs::write(folder.join(format!("note-{i:04}.md")), content).expect("write note");
    }
}

fn explain_plan(conn: &Connection, sql: &str) -> String {
    let mut stmt = conn.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).expect("explain");
    stmt.query_map([], |row| row.get::<_, String>(3))
        .expect("plan rows")
        .map(|r| r.expect("detail"))
        .collect::<Vec<_>>()
        .join(" | ")
}

#[test]
fn large_vault_2500_notes_dense_graph_indexes_and_latency() {
    let temp = tempfile::tempdir().expect("TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let project_root = VaultRoots::project(&workspace.root);
    generate_dense_vault(&project_root);

    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let cache_dir = roots.cache.clone();
    let service = MemoryService::new(roots);
    let vault = service.vault(MemoryScope::Project, &workspace).expect("open 2500-note vault");
    let cache_path = cache_dir.join(format!("{}.db", vault.identity()));

    // Verify SQLite uses dedicated partial indexes rather than full-table scans.
    let conn = Connection::open(&cache_path).expect("open cache db");
    let prefs_plan = explain_plan(
        &conn,
        "SELECT memory_id, relative_path, title, category, importance, content_hash, updated_at \
         FROM memory_entries \
         WHERE status = 'active' AND valid = 1 AND standing = 0 \
           AND importance >= 4 AND category IN ('conventions', 'decisions') \
         ORDER BY importance DESC, updated_at DESC, relative_path ASC LIMIT 6",
    );
    let catalog_plan = explain_plan(
        &conn,
        "SELECT memory_id, relative_path, title, category, importance, updated_at, content_hash, metadata_json \
         FROM memory_entries \
         WHERE status = 'active' AND valid = 1 \
         ORDER BY updated_at DESC LIMIT 120",
    );
    println!("PREFS_PLAN={prefs_plan}");
    println!("CATALOG_PLAN={catalog_plan}");
    assert!(
        prefs_plan.contains("memory_entries_high_priority_prefs")
            && !(prefs_plan.contains("SCAN memory_entries") && !prefs_plan.contains("USING INDEX")),
        "high_priority_preferences must use partial index: {prefs_plan}"
    );
    assert!(
        catalog_plan.contains("memory_entries_active_catalog")
            && !(catalog_plan.contains("SCAN memory_entries")
                && !catalog_plan.contains("USING INDEX")),
        "active_catalog must use partial index: {catalog_plan}"
    );

    let index = MemoryIndex::open(&cache_path, vault.identity(), vault.scope()).expect("index");
    let mut catalog_times = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        let rows = index.active_catalog(120).expect("catalog");
        catalog_times.push(t0.elapsed());
        assert_eq!(rows.len(), 120);
    }
    let catalog_p50 = percentile(catalog_times.clone(), 50);
    let catalog_p95 = percentile(catalog_times, 95);
    println!("BENCH active_catalog(120) p50={catalog_p50:?} p95={catalog_p95:?}");
    assert!(catalog_p95 < Duration::from_millis(50), "active_catalog p95={catalog_p95:?}");

    let mut prefs_times = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        let prefs = vault.high_priority_preferences(6).expect("prefs");
        prefs_times.push(t0.elapsed());
        assert_eq!(prefs.len(), 6);
    }
    let prefs_p50 = percentile(prefs_times.clone(), 50);
    let prefs_p95 = percentile(prefs_times, 95);
    println!("BENCH high_priority_preferences(6) p50={prefs_p50:?} p95={prefs_p95:?}");
    assert!(prefs_p95 < Duration::from_millis(50), "high_priority_preferences p95={prefs_p95:?}");

    // Lazy pre-recall: deduplicate IDs before reading at most 15 snapshots from disk.
    let mut lazy_times = Vec::with_capacity(SAMPLES);
    let mut max_reads = 0usize;
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        let h1 = vault.maintenance_candidate_ids("build_check.mjs ERR_WIN_PATH", 10).expect("h1");
        let h2 = vault.maintenance_candidate_ids("scripts/build_check.mjs", 6).expect("h2");
        let cat = vault.maintenance_catalog(120).expect("cat");
        let mut seen = BTreeSet::new();
        let mut selected: Vec<MemoryId> = Vec::new();
        for id in
            h1.into_iter().chain(h2).map(|r| r.id).chain(cat.into_iter().take(5).map(|c| c.id))
        {
            if selected.len() >= 15 {
                break;
            }
            if seen.insert(id) {
                selected.push(id);
            }
        }
        max_reads = max_reads.max(selected.len());
        let snaps: Vec<_> = selected
            .into_iter()
            .filter_map(|id| vault.maintenance_read_snapshot(id).ok())
            .collect();
        lazy_times.push(t0.elapsed());
        assert!(!snaps.is_empty());
    }
    let lazy_p50 = percentile(lazy_times.clone(), 50);
    let lazy_p95 = percentile(lazy_times, 95);
    println!("BENCH lazy_pre_recall max_reads={max_reads} p50={lazy_p50:?} p95={lazy_p95:?}");
    assert!(max_reads <= 15);
    assert!(lazy_p95 < Duration::from_millis(250), "lazy_pre_recall p95={lazy_p95:?}");

    // Cold vs warm cached search_for_task + augment_native_recall over dense 7,500-edge graph.
    let request = MemorySearch {
        query: "build_check.mjs ERR_WIN_PATH".into(),
        limit: Some(12),
        ..Default::default()
    };
    let focus = aura_memory::recall::DeliveryFocus::current(Some(&request.query), []);
    let t_cold = Instant::now();
    let cold = search_for_task(&[&vault], &request, &[], None, focus);
    let mut cold_ranked = cold.hits.clone();
    service.augment_native_recall(
        workspace.workspace_id,
        std::slice::from_ref(&vault),
        &request.query,
        &mut cold_ranked,
    );
    let cold_elapsed = t_cold.elapsed();
    assert!(cold_ranked.iter().any(|h| h.note.path.ends_with("note-0042.md")));
    let vectors = vector_cache_revision(&[&vault]).expect("vector revision");

    let mut warm_times = Vec::with_capacity(SAMPLES);
    for _ in 0..SAMPLES {
        let t0 = Instant::now();
        let cached = CachedRecall { hits: &cold.hits, partners: &cold.partners, vectors: &vectors };
        let res = search_for_task(&[&vault], &request, &[], Some(cached), focus);
        let mut ranked = res.hits;
        service.augment_native_recall(
            workspace.workspace_id,
            std::slice::from_ref(&vault),
            &request.query,
            &mut ranked,
        );
        warm_times.push(t0.elapsed());
        assert!(!ranked.is_empty());
    }
    let warm_p50 = percentile(warm_times.clone(), 50);
    let warm_p95 = percentile(warm_times, 95);
    println!(
        "BENCH recall_dense_graph cold={cold_elapsed:?} warm_p50={warm_p50:?} warm_p95={warm_p95:?}"
    );
    assert!(warm_p95 < Duration::from_millis(30), "warm recall p95={warm_p95:?}");

    // Smoke-verify maintenance write keeps indexes valid after updating a note.
    let out = MemoryMaintenanceOutput {
        schema_version: 1,
        candidates: vec![MemoryCandidate::Create {
            scope: MemoryScope::Project,
            path: WorkspacePath::parse("decisions/perf-smoke.md").expect("path"),
            content: MemoryCandidateContent {
                body: "# 性能验证\n\n- 2500 篇笔记压测完成。".into(),
                tags: vec!["perf".into()],
                importance: Some(5),
                confidence: Some(0.95),
                basis: "压测记录".into(),
                structured_evidence: None,
                category: "decisions".into(),
            },
        }],
        events: vec![],
    };
    let _ = service
        .apply_maintenance_with_items(&out, &workspace, &actor(), "perf-run", 30, || true)
        .expect("maintenance apply");
    assert!(
        vault
            .high_priority_preferences(6)
            .expect("prefs after write")
            .iter()
            .any(|p| p.path == "decisions/perf-smoke.md")
    );
}

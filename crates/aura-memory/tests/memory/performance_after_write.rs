use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryScope, MemorySearch, MemoryService, MemoryWorkspace, MemoryWrite, VaultRoots, WriteActor,
    recall::{self, ASSOCIATION_MAX_CANDIDATES, association_query},
};
use std::time::{Duration, Instant};

use super::performance_long_queries::{measure, queries};
use crate::support::synthetic_vault as corpus;

const MAX_P95: Duration = Duration::from_millis(130);

/// Automatic recall right after another Vault write. A committed write makes SQLite discard
/// the reader's page cache and the cached term counts.
#[test]
fn profile_recall_after_a_vault_write() {
    let temp = tempfile::tempdir().expect("performance TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    let root = VaultRoots::project(&workspace.root);
    let digest = corpus::generate(&root, 10_000, |_| {});
    // Preserve the corpus used for the historical write-to-recall comparison.
    for ordinal in 9_950..10_000 {
        std::fs::remove_file(root.join(format!("ledger-{ordinal:05}.md"))).expect("trim corpus");
    }
    println!("corpus=10000-50 manifest_blake3={digest}");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = service.vault(MemoryScope::Project, &workspace).expect("benchmark Vault");
    let path: WorkspacePath = "ledger-09949.md".parse().expect("generated note path");
    let original = vault.read_path(&path).expect("generated note");
    let mut hash = original.hash.clone();
    let mut revision = 0;
    let mut rewrite = || {
        revision += 1;
        let mut note = original.note.clone();
        note.body.push_str(&format!("Revision {revision}.\n"));
        let write = MemoryWrite { path: path.clone(), note, expected_hash: Some(hash.clone()) };
        hash = vault
            .write(&[write], &WriteActor { kind: "user".into(), ..Default::default() })
            .expect("rewrite between samples")
            .into_iter()
            .next()
            .expect("rewritten hash");
        // Leave the watcher time to see the write, as between one turn and the next.
        std::thread::sleep(Duration::from_millis(600));
        let status = vault.status().expect("Vault status");
        assert_eq!(status.watcher_error, None, "the rewrite kept the index current");
    };

    let contextual = association_query(
        Some("继续复核台账并整理交付中的待核对项目。"),
        [
            "ledger-00001.md",
            "确认交付复盘的核对结果",
            "Review the Vault ledger and verify each reference entry",
        ],
        [
            "The Provision Register tracks delivery review.",
            "复核人应先查看原始记录，再核对结论。",
            "Read the ledger before filing the handoff.",
        ],
    );
    let probes = std::iter::once(("zh_en_contextual", contextual, ASSOCIATION_MAX_CANDIDATES))
        .chain(queries().into_iter().map(|(name, query)| (name, query.to_owned(), 3)));
    let mut exceeded = Vec::new();
    for (name, query, limit) in probes {
        let request = MemorySearch { query, limit: Some(limit as u32), ..Default::default() };
        let p95 = measure(name, "automatic_recall_vault_after_write", || {
            rewrite();
            let start = Instant::now();
            let result = recall::search(&[vault.as_ref()], &request, &[], None);
            let elapsed = start.elapsed();
            assert!(!result.incomplete && !result.hits.is_empty(), "{:?}", result.failures);
            elapsed
        });
        if p95 > MAX_P95 {
            exceeded.push(format!("{name}: {p95:?} exceeds {MAX_P95:?}"));
        }
    }
    assert!(exceeded.is_empty(), "{}", exceeded.join("\n"));
}

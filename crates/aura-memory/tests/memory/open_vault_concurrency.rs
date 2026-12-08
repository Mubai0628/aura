use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryDocument, MemoryError, MemoryMetadata, MemoryScope, MemorySearch, MemoryService,
    MemoryWorkspace, MemoryWrite, VaultRoots, WriteActor,
};
use aura_persistence_core::Connection;
use std::{
    fs,
    sync::Arc,
    time::{Duration, Instant},
};

#[test]
fn a_vault_opening_does_not_report_a_different_live_vault_busy() {
    let temp = tempfile::tempdir().expect("TEMP");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let workspace = |name| {
        let root = temp.path().join(name);
        fs::create_dir_all(VaultRoots::project(&root)).expect("fixture root");
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root }
    };
    let live = workspace("live");
    let cold = workspace("cold");
    let cold_cache = {
        let setup = MemoryService::new(roots.clone());
        let vault = setup.vault(MemoryScope::Project, &cold).expect("prime cold cache");
        roots.cache.join(format!("{}.db", vault.identity()))
    };
    // Seed before the measured service installs its watcher. A concurrent reconcile of the
    // live Vault's own write would legitimately make its nonblocking reader busy.
    let setup = MemoryService::new(roots.clone());
    let live_vault = setup.vault(MemoryScope::Project, &live).expect("seed live Vault");
    live_vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("rules/port.md").expect("path"),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Project, "rules".into()),
                    body: "# Lighthouse convention\nUse the blue signal.\n".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("fixture memory");

    drop(live_vault);
    drop(setup);
    let service = Arc::new(MemoryService::new(roots.clone()));
    let _live = service.vault(MemoryScope::Project, &live).expect("live Vault");
    let blocker = Connection::open(cold_cache).expect("cold cache");
    blocker.execute("BEGIN EXCLUSIVE", []).expect("hold the cold open");
    let opening_service = Arc::clone(&service);
    let opening_cold = cold.clone();
    let opening =
        std::thread::spawn(move || opening_service.vault(MemoryScope::Project, &opening_cold));
    let probe = MemoryService::new(roots);
    let deadline = Instant::now() + Duration::from_secs(3);
    let at_registration = loop {
        match probe.vault_for_recall(MemoryScope::Project, &cold) {
            Err(MemoryError::ReadBusy) => break true,
            _ if Instant::now() < deadline => std::thread::sleep(Duration::from_millis(5)),
            _ => break false,
        }
    };
    let recalled = service.vault_for_recall(MemoryScope::Project, &live).and_then(|vault| {
        vault
            .expect("present live root")
            .search_related(&MemorySearch { query: "lighthouse".into(), ..Default::default() })
    });
    blocker.execute("ROLLBACK", []).expect("release the cold open");
    opening.join().expect("open worker").expect("cold Vault eventually opens");
    assert!(at_registration, "cold Vault was not held at its registration lock");
    let result = recalled.expect("independent Vault remains available");
    assert!(!result.incomplete && result.hits.len() == 1);
}

use super::*;
use std::{fs, sync::mpsc, time::Duration};

#[test]
fn repair_returns_only_after_its_rebuild_replaces_the_index() {
    let root = tempfile::tempdir().expect("isolated memory");
    let roots = VaultRoots::new(root.path().join("notes"), root.path().join("cache"));
    fs::create_dir(&roots.global).expect("existing Vault root");
    let memory = MemoryService::new(roots.clone());
    let vault = memory.global_vault().expect("open Vault");
    let actor = WriteActor::default();
    let preview = vault.preview_repair(&actor).expect("preview layout repair");
    assert!(!preview.changes.is_empty(), "fixture must exercise repair writes");
    let read_generation = || {
        let conn = rusqlite::Connection::open(&vault.cache).expect("read Vault index");
        conn.query_row::<String, _, _>("SELECT source_generation FROM memory_vaults", [], |row| {
            row.get(0)
        })
        .expect("generation")
    };
    let before = read_generation();
    let pause = vault.pause_next_reconcile_for_fixture();
    fs::create_dir(roots.global.join("fixture-dir")).expect("directory event");
    pause.wait_until_started();
    std::thread::scope(|scope| {
        let (started, wait) = mpsc::channel();
        let (result, receipt) = mpsc::channel();
        let vault = &vault;
        scope.spawn(move || {
            started.send(()).expect("signal apply");
            result.send(vault.apply_repair(&preview.preview_token, &actor)).expect("send result");
        });
        wait.recv().expect("invoke repair");
        let early = receipt.recv_timeout(Duration::from_millis(150));
        drop(pause);
        assert!(
            matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
            "repair returned during reconciliation: {early:?}"
        );
        receipt
            .recv_timeout(Duration::from_secs(8))
            .expect("rebuild finished")
            .expect("applied repair");
    });
    assert_ne!(read_generation(), before, "full index replacement");
}

use super::*;
use aura_config::AuraPaths;
use aura_domain_common::{IpcChannelId, RuntimeInstanceId};
use serde_json::json;
use std::{fs, sync::mpsc, time::Duration};

#[test]
fn desktop_rebuild_waits_for_a_full_rebuild_after_watch_reconciliation() {
    let root = tempfile::tempdir().expect("isolated memory");
    let settings = SettingsFacade::open(AuraPaths::from_roots(
        root.path().join("config"),
        root.path().join("data"),
    ))
    .expect("isolated settings");
    let roots = VaultRoots::new(root.path().join("notes"), root.path().join("cache"));
    fs::create_dir(&roots.global).expect("existing Vault root");
    let memory = MemoryService::new(roots.clone());
    let vault = memory.global_vault().expect("open Vault");
    let db = fs::read_dir(&roots.cache)
        .expect("index directory")
        .map(|entry| entry.expect("cache entry").path())
        .find(|path| path.extension().is_some_and(|ext| ext == "db"))
        .expect("Vault index");
    let read_generation = || {
        let conn = rusqlite::Connection::open(&db).expect("read Vault index");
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
        let (memory, settings) = (&memory, &settings);
        scope.spawn(move || {
            started.send(()).expect("signal command");
            result
                .send(run(
                    memory,
                    settings,
                    None,
                    RequestAuthority {
                        authority: AuthenticatedConfigurationChannelIdentity {
                            core_runtime_instance_id: RuntimeInstanceId::new(),
                            authenticated_main_runtime_instance_id: RuntimeInstanceId::new(),
                            authenticated_channel_id: IpcChannelId::new(),
                        },
                        command: Some(CommandInvocationId::new()),
                    },
                    "memory.vault.rebuild",
                    json!({"scope":"global","workspace_id":null}),
                ))
                .expect("send result");
        });
        wait.recv().expect("invoke desktop route");
        let early = receipt.recv_timeout(Duration::from_millis(150));
        drop(pause);
        assert!(
            matches!(early, Err(mpsc::RecvTimeoutError::Timeout)),
            "desktop rebuild returned during reconciliation: {early:?}"
        );
        receipt
            .recv_timeout(Duration::from_secs(8))
            .expect("rebuild finished")
            .expect("desktop reply");
    });
    assert_ne!(read_generation(), before, "full index replacement");
}

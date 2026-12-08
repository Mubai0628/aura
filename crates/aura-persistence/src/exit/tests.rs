use std::collections::BTreeSet;
use std::sync::{Arc, Mutex};

use aura_domain_common::RuntimeInstanceId;
use rusqlite::hooks::{AuthAction, AuthContext, Authorization};
use tempfile::TempDir;

use crate::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};

fn bloated_store() -> (TempDir, PersistenceCoordinator) {
    let directory = tempfile::tempdir().expect("isolated store");
    let coordinator = open(directory.path(), "aura.db");
    coordinator
        .dispatch(|db| {
            db.execute_batch(
                "INSERT INTO workspace_content_fts(workspace_id,relative_path,content)
                 VALUES ('fixture','fixture.txt','A short indexed document.');
                 INSERT INTO workspace_content_fts_data(id,block)
                 VALUES (-1,zeroblob(17*1024*1024));",
            )?;
            Ok(())
        })
        .expect("leave a large shadow row for the size probes");
    (directory, coordinator)
}

fn open(directory: &std::path::Path, name: &str) -> PersistenceCoordinator {
    let options = PersistenceOptions::new(
        directory.join(name),
        directory.join("objects"),
        RuntimeInstanceId::new(),
    );
    match PersistenceCoordinator::start(options).expect("open store") {
        PersistenceStartup::Ready(coordinator) => coordinator,
        PersistenceStartup::RecoveryRequired(recovery) => panic!("{}", recovery.reason),
    }
}

fn watch_full_text_reads(coordinator: &PersistenceCoordinator) -> Arc<Mutex<BTreeSet<String>>> {
    let reads = Arc::new(Mutex::new(BTreeSet::new()));
    let watched = Arc::clone(&reads);
    coordinator
        .dispatch(move |db| {
            db.authorizer(Some(move |ctx: AuthContext<'_>| {
                if let AuthAction::Read {
                    table_name:
                        table @ ("workspace_content_fts_data" | "workspace_content_fts_content"),
                    ..
                } = ctx.action
                {
                    watched.lock().expect("reads").insert(table.to_owned());
                }
                Authorization::Allow
            }))?;
            Ok(())
        })
        .expect("watch the writer connection");
    reads
}

#[test]
fn exit_never_reads_the_full_text_shadow_tables() {
    let (_directory, coordinator) = bloated_store();
    let reads = watch_full_text_reads(&coordinator);
    let exit = coordinator.prepare_exit().expect("prepare exit");
    let observed = reads.lock().expect("reads");
    assert!(observed.is_empty(), "exit read {observed:?}");
    assert!(exit.log_emptied);
    assert!(!exit.slimming_owed);
}

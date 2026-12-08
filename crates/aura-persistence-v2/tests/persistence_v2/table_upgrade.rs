//! A newer version's first start on a store that owes it tables: what it waits for, and what it
//! leaves to a later, ordinary start.
#![allow(clippy::unwrap_used)]

use std::{ops::ControlFlow, path::PathBuf};

use aura_domain_common::{ArtifactId, UtcTimestamp};
use aura_persistence_core::{StoreResult, artifact, schema::PendingCheck};
use aura_persistence_v2::{
    V2Store, migration_pending,
    slimming::{self, Rebuild},
};

/// A store the version before the packed model payloads left.
fn older(store: V2Store) {
    let model = include_str!("../../src/model.sql")
        .split_once("\nCREATE TABLE model_evidence_frames")
        .unwrap()
        .0;
    let digest = blake3::hash(format!("{model}\n").as_bytes()).to_hex().to_string();
    let db = store.database.connection();
    db.execute_batch(
        "DROP TABLE model_event_evidence; DROP TABLE model_attempt_evidence;
         DROP TABLE model_evidence_frames; DROP TABLE model_packed_manifests;
         DROP TABLE model_payload_conversion;",
    )
    .unwrap();
    db.execute("UPDATE v2_schema_metadata SET digest=?1 WHERE owner='model'", [digest]).unwrap();
}

fn root(dir: &tempfile::TempDir) -> PathBuf {
    dir.path().join("v2")
}

/// Reading every page takes minutes on a large store, longer than Main waits for Core, and the
/// update would be taken back each time. After a normal exit the store is trusted as at any start.
#[test]
fn only_an_unannounced_end_has_the_whole_store_read_before_tables_are_added() {
    let dir = tempfile::tempdir().unwrap();
    let root = root(&dir);
    let store = V2Store::create(&root).unwrap();
    // Only the whole check sees a row that points at nothing.
    store
        .database
        .connection()
        .execute_batch(
            "PRAGMA foreign_keys=OFF; INSERT INTO artifact_owners VALUES('missing','fixture');",
        )
        .unwrap();
    older(store);
    let database = root.join("aura-v2.db");

    assert!(V2Store::open(&root).is_err(), "no normal exit: the whole store is read first");
    assert!(migration_pending(&database).unwrap());

    std::fs::write(root.join("clean-exit.json"), "{}\n").unwrap();
    let store = V2Store::open(&root).expect("a normal exit leaves the check to the background");
    assert_eq!(store.pending_check(), PendingCheck::Quick);
    assert!(!migration_pending(&database).unwrap());
}

/// Giving free pages back changes no structure, so it need not wait for the tables: a marker left
/// for it would show the progress window at an ordinary start.
#[test]
fn a_first_start_gives_free_pages_back_before_the_tables_and_owes_an_ordinary_start_nothing() {
    let dir = tempfile::tempdir().unwrap();
    let root = root(&dir);
    let mut store = V2Store::create(&root).unwrap();
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            let object = ArtifactId::new();
            let bytes = vec![65; 65 * 1024 * 1024];
            artifact::put(tx, object, "fixture", "text/plain", &bytes, UtcTimestamp::now())?;
            artifact::release_owner(tx, object, "fixture")?;
            assert_eq!(artifact::collect(tx)?, 1);
            Ok(())
        })
        .unwrap();
    store.mark_clean_exit().unwrap();
    older(store);
    let room = |_: &std::path::Path| Ok(u64::MAX / 4);
    let slim = |first| {
        slimming::slim_at_start(&root, first, &room, &mut |_| ControlFlow::Continue(())).unwrap()
    };

    let ordinary = slim(false);
    assert!(ordinary.waits_for_migration);
    assert_eq!((ordinary.rebuild, slimming::owed(&root)), (Rebuild::NotNeeded, None));

    let first = slim(true);
    assert!(first.waits_for_migration);
    assert_eq!((first.rebuild, slimming::owed(&root)), (Rebuild::Done, None));
    assert!(first.after_bytes < ordinary.after_bytes / 2, "{first:?}");
    assert!(root.join("clean-exit.json").exists());
    assert!(migration_pending(&root.join("aura-v2.db")).unwrap(), "no table was added");
}

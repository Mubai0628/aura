//! A kept read-only connection's number names that one connection for the life of the process.
//! What a numbered connection read is kept with what it saw (`agent_application::history_memo`),
//! and `PRAGMA data_version` is the connection's own, so a store opened again must never lend a
//! number an earlier connection had: the new connection could report the same data version and be
//! handed the page the earlier one read before the store changed.
use super::super::readers::Readers;

fn database() -> (tempfile::TempDir, std::path::PathBuf) {
    let directory = tempfile::tempdir().expect("directory");
    let path = directory.path().join("store.db");
    rusqlite::Connection::open(&path)
        .and_then(|db| db.execute_batch("CREATE TABLE facts(x)"))
        .expect("a store to read");
    (directory, path)
}

#[test]
fn a_store_opened_again_never_lends_a_number_an_earlier_connection_had() {
    let (_directory, path) = database();
    let first = Readers::open(path.clone()).expect("the first store's readers");
    let mut lent = Vec::new();
    for _ in 0..2 {
        lent.push(first.take().expect("a reader of the first store").0);
    }
    drop(first);
    let again = Readers::open(path).expect("the store opened again");
    for _ in 0..2 {
        let (number, _) = again.take().expect("a reader of the store opened again");
        assert!(!lent.contains(&number), "number {number} was lent before: {lent:?}");
        lent.push(number);
    }
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn read_snapshot_uses_reader_pool_isolates_concurrent_writes_and_rolls_back_on_error() {
    use super::super::{AgentStore, StoreStep};
    use crate::broker::BrokerJournal;
    use aura_core_base::sync_boundary::SyncBoundary;
    use std::sync::Arc;

    let directory = tempfile::tempdir().expect("directory");
    let root = directory.path().join("v2");
    drop(aura_persistence_v2::V2Store::create(&root).expect("v2 store"));
    let journal = Arc::new(BrokerJournal::open(&root).expect("open journal"));
    journal
        .lock()
        .expect("init guard")
        .database
        .connection()
        .execute(
            "INSERT INTO turn_poll(id, revision, state, payload) VALUES('snap_probe', 1, 'open', 'before')",
            [],
        )
        .expect("insert probe row");
    let store = Arc::new(AgentStore::new(Arc::clone(&journal), SyncBoundary::open()));

    let (started_tx, started_rx) = tokio::sync::oneshot::channel();
    let (continue_tx, continue_rx) = tokio::sync::oneshot::channel();
    let (locked_tx, locked_rx) = tokio::sync::oneshot::channel();
    let (write_tx, write_rx) = std::sync::mpsc::channel::<()>();
    let (written_tx, written_rx) = tokio::sync::oneshot::channel();

    // Hold the writer lock on a dedicated OS thread so no MutexGuard crosses an await point.
    let writer_journal = Arc::clone(&journal);
    let writer = std::thread::spawn(move || {
        let guard = writer_journal.lock().expect("writer guard");
        let _ = locked_tx.send(());
        write_rx.recv().expect("write signal");
        guard
            .database
            .connection()
            .execute("UPDATE turn_poll SET payload='after' WHERE id='snap_probe'", [])
            .expect("concurrent write");
        drop(guard);
        let _ = written_tx.send(());
    });
    locked_rx.await.expect("writer locked");

    let reader_store = Arc::clone(&store);
    let read_task = tokio::spawn(async move {
        reader_store
            .read_snapshot(StoreStep::operation("test.read_snapshot"), move |db| {
                let first: String =
                    db.query_row("SELECT payload FROM turn_poll WHERE id='snap_probe'", [], |r| {
                        r.get(0)
                    })?;
                let _ = started_tx.send(first.clone());
                let _ = continue_rx.blocking_recv();
                let second: String =
                    db.query_row("SELECT payload FROM turn_poll WHERE id='snap_probe'", [], |r| {
                        r.get(0)
                    })?;
                Ok((first, second))
            })
            .await
    });

    let first_seen = tokio::time::timeout(std::time::Duration::from_secs(5), started_rx)
        .await
        .expect("reader started while writer held lock")
        .expect("first value");
    assert_eq!(first_seen, "before");

    // Commit a write while the snapshot read transaction is open.
    write_tx.send(()).expect("trigger write");
    written_rx.await.expect("write committed");
    writer.join().expect("writer thread");

    let _ = continue_tx.send(());
    let (first, second) = read_task.await.expect("join").expect("snapshot read");
    assert_eq!((first.as_str(), second.as_str()), ("before", "before"));
    assert!(store.counters().reads_on_reader >= 1);

    // An error inside read_snapshot must roll back and leave the pooled reader clean (autocommit).
    let err = store
        .read_snapshot(
            StoreStep::operation("test.read_snapshot_err"),
            |_db| -> anyhow::Result<()> { anyhow::bail!("intentional failure") },
        )
        .await;
    assert!(err.is_err());

    let (latest, autocommit) = store
        .read_snapshot(StoreStep::operation("test.read_snapshot_after"), |db| {
            let val: String =
                db.query_row("SELECT payload FROM turn_poll WHERE id='snap_probe'", [], |r| {
                    r.get(0)
                })?;
            Ok((val, db.is_autocommit()))
        })
        .await
        .expect("subsequent snapshot read");
    assert_eq!(latest, "after");
    assert!(!autocommit, "deferred transaction is active inside read_snapshot");
}

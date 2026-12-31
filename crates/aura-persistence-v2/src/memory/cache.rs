use aura_domain_common::ArtifactId;
use aura_memory_domain::VaultScope;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, OpenFlags, OptionalExtension, params};
use std::{
    cell::Cell,
    path::Path,
    time::{Duration, Instant},
};

pub const CACHE_SCHEMA_VERSION: i32 = 8;
const WRITER_WAIT: Duration = Duration::from_secs(5);
pub(super) const RECALL_WAIT: Duration = Duration::from_millis(180);

pub(super) fn open(path: &Path, id: &str, scope: VaultScope) -> StoreResult<(Connection, bool)> {
    let mut connection = connect(path)?;
    let (kind, workspace) = match scope {
        VaultScope::Global => ("global", None),
        VaultScope::Project { workspace_id } => ("project", Some(workspace_id.to_string())),
    };
    let version: i32 = connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
    let objects: i64 =
        connection.query_row("SELECT count(*) FROM sqlite_master", [], |r| r.get(0))?;
    let owner = owner(&connection)?;
    if let Some((stored_id, stored_kind, stored_workspace)) = &owner {
        if stored_id != id {
            return Err(Error::Invalid("independent Vault cache identity"));
        }
        if stored_kind != kind || stored_workspace != &workspace {
            return Err(Error::Invalid("Vault scope"));
        }
    } else if (1..=CACHE_SCHEMA_VERSION).contains(&version) {
        return Err(Error::Invalid("Vault cache ownership is missing"));
    }
    if version == CACHE_SCHEMA_VERSION {
        ensure_secondary_indexes(&connection)?;
        return Ok((connection, false));
    }
    if objects > 0 {
        drop(connection);
        discard(path)?;
        connection = connect(path)?;
    }
    let transaction = connection.transaction()?;
    transaction.execute_batch(include_str!("../memory.sql"))?;
    transaction.execute_batch(super::search_index::SCHEMA)?;
    transaction.execute(
        "INSERT INTO memory_vaults(vault_id,singleton,scope,workspace_id,root_identity_json,state,source_generation)
         VALUES(?1,1,?2,?3,NULL,'ready',?4)",
        params![id, kind, workspace, ArtifactId::new().to_string()],
    )?;
    transaction.pragma_update(None, "user_version", CACHE_SCHEMA_VERSION)?;
    transaction.commit()?;
    Ok((connection, true))
}

pub(super) fn recall_connection(path: &Path, writable: bool) -> StoreResult<Connection> {
    let access =
        if writable { OpenFlags::SQLITE_OPEN_READ_WRITE } else { OpenFlags::SQLITE_OPEN_READ_ONLY };
    let db = Connection::open_with_flags(path, access | OpenFlags::SQLITE_OPEN_NO_MUTEX)?;
    db.busy_handler(Some(recall_busy))?;
    if !writable {
        // Reuse OS-cached mapped pages after an index writer invalidates SQLite's page cache.
        const RECALL_MAP_BYTES: i64 = 128 * 1024 * 1024;
        db.pragma_update(None, "mmap_size", RECALL_MAP_BYTES)?;
    }
    db.pragma_update(None, "foreign_keys", "ON")?;
    Ok(db)
}

thread_local! {
    /// When the busy wait now running on this thread began. A statement runs on one thread
    /// and SQLite starts each wait at attempt 0.
    static RECALL_WAIT_START: Cell<Option<Instant>> = const { Cell::new(None) };
    static OPTIONAL_READ: Cell<bool> = const { Cell::new(false) };
}

/// Optional expansion reads can reuse a recall connection but must not wait for a writer.
pub(super) fn optional_read<T>(read: impl FnOnce() -> T) -> T {
    struct Reset(bool);
    impl Drop for Reset {
        fn drop(&mut self) {
            OPTIONAL_READ.set(self.0);
        }
    }
    let _reset = Reset(OPTIONAL_READ.replace(true));
    read()
}

/// A busy timeout counts only the handler's own sleeps. On Windows each lock attempt also
/// retries the pending lock with two 1 ms sleeps that the system timer stretches to a tick
/// each, so a 180 ms timeout lasted over 600 ms. This handler measures the wait on the clock.
fn recall_busy(attempt: i32) -> bool {
    if OPTIONAL_READ.get() {
        return false;
    }
    const STEP: Duration = Duration::from_millis(10);
    let now = Instant::now();
    let started = RECALL_WAIT_START.with(|start| match start.get() {
        Some(started) if attempt > 0 => started,
        _ => {
            start.set(Some(now));
            now
        }
    });
    let left = RECALL_WAIT.saturating_sub(now.saturating_duration_since(started));
    if left.is_zero() {
        return false;
    }
    std::thread::sleep(STEP.min(left));
    true
}

fn ensure_secondary_indexes(connection: &Connection) -> StoreResult<()> {
    connection.execute_batch(
        "CREATE INDEX IF NOT EXISTS memory_entries_high_priority_prefs \
             ON memory_entries(importance DESC, updated_at DESC, relative_path) \
             WHERE status='active' AND valid=1 AND standing=0 AND importance>=4 AND category IN ('conventions','decisions'); \
         CREATE INDEX IF NOT EXISTS memory_entries_active_catalog \
             ON memory_entries(updated_at DESC, relative_path) \
             WHERE status='active' AND valid=1;",
    )?;
    Ok(())
}

fn connect(path: &Path) -> StoreResult<Connection> {
    let db = Connection::open(path)?;
    db.busy_timeout(WRITER_WAIT)?;
    db.pragma_update(None, "foreign_keys", "ON")?;
    Ok(db)
}

fn owner(connection: &Connection) -> StoreResult<Option<(String, String, Option<String>)>> {
    let table_exists = connection.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='table' AND name='memory_vaults')",
        [],
        |row| row.get::<_, bool>(0),
    )?;
    if !table_exists {
        return Ok(None);
    }
    let owner = connection
        .query_row("SELECT vault_id,scope,workspace_id FROM memory_vaults", [], |row| {
            Ok((row.get(0)?, row.get(1)?, row.get(2)?))
        })
        .optional()?;
    Ok(owner)
}

fn discard(cache: &Path) -> StoreResult<()> {
    for suffix in ["", "-wal", "-shm", "-journal"] {
        let mut path = cache.as_os_str().to_owned();
        path.push(suffix);
        match std::fs::remove_file(path) {
            Ok(()) => {}
            Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
            Err(error) => return Err(error.into()),
        }
    }
    Ok(())
}

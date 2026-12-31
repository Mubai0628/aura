//! One local transactional index for a profile. SQL contains identities, age,
//! references and accounting. Paths, Git state, text and rollback plans are sealed.
use super::*;
use crate::codec::{open, seal};
use aura_windows_platform::{GitReadDirectory, create_private_folder, private_folder_problem};
use rusqlite::{Connection, OpenFlags, Transaction, TransactionBehavior};
use std::sync::{Mutex, MutexGuard};
use zeroize::Zeroizing;

const SCHEMA: &str = r"
CREATE TABLE controls (
    id INTEGER PRIMARY KEY CHECK(id=1), generation INTEGER NOT NULL,
    salt BLOB NOT NULL, policy BLOB
);
CREATE TABLE receipts (
    seq INTEGER PRIMARY KEY, id TEXT NOT NULL UNIQUE, session TEXT NOT NULL,
    workspace TEXT NOT NULL, turn TEXT NOT NULL, created INTEGER NOT NULL,
    reserved INTEGER NOT NULL CHECK(reserved>=0), unsettled INTEGER NOT NULL,
    publisher INTEGER, publisher_start INTEGER,
    envelope BLOB NOT NULL
);
CREATE INDEX by_turn ON receipts(session,turn);
CREATE INDEX reservation ON receipts(reserved) WHERE reserved>0;
CREATE TABLE objects (
    session TEXT NOT NULL, key TEXT NOT NULL, basis TEXT, envelope BLOB NOT NULL,
    PRIMARY KEY (session,key)
);
CREATE TABLE members (
    receipt TEXT NOT NULL REFERENCES receipts(id) ON DELETE CASCADE,
    session TEXT NOT NULL, key TEXT NOT NULL,
    PRIMARY KEY (receipt,key),
    FOREIGN KEY (session,key) REFERENCES objects(session,key)
) WITHOUT ROWID;
CREATE INDEX owners ON members(session,key);
CREATE TABLE pins (
    session TEXT NOT NULL, turn TEXT NOT NULL, PRIMARY KEY(session,turn)
) WITHOUT ROWID;
PRAGMA application_id=1096110675;
PRAGMA user_version=2;
";

pub(super) const FILE: &str = "snapshots.sqlite3";

pub(super) fn folder(path: &Path, create: bool) -> Result<GitReadDirectory> {
    if create
        && !path.try_exists()?
        && let Err(error) = create_private_folder(path)
        && error.kind() != std::io::ErrorKind::AlreadyExists
    {
        return Err(error.into());
    }
    let held = GitReadDirectory::open(path)?;
    ensure!(private_folder_problem(path)?.is_none(), "checkpoint.unprotected_store");
    Ok(held)
}

pub(super) fn ordinary_file(path: &Path) -> Result<bool> {
    match std::fs::symlink_metadata(path) {
        Err(e) if e.kind() == std::io::ErrorKind::NotFound => Ok(false),
        Err(e) => Err(e.into()),
        Ok(_) => {
            let info = aura_windows_platform::inspect_existing_path(path, false)?;
            ensure!(
                !info.is_directory && !info.is_reparse_point && info.number_of_links == 1,
                "checkpoint.untrusted_file"
            );
            Ok(true)
        }
    }
}

// Serialize opening and checking the transient journal beside the database.
// The SQLite writer transaction also covers reservation checks across processes.
pub(super) fn guard(root: &Path) -> MutexGuard<'static, ()> {
    use std::hash::{Hash, Hasher};
    static SHARDS: [Mutex<()>; 64] = [const { Mutex::new(()) }; 64];
    let mut h = std::collections::hash_map::DefaultHasher::new();
    root.hash(&mut h);
    SHARDS[h.finish() as usize % SHARDS.len()].lock().unwrap_or_else(|poison| poison.into_inner())
}

pub(super) struct Vault {
    pub db: Connection,
    pub salt: Zeroizing<[u8; 32]>,
    _held: GitReadDirectory,
}

impl Vault {
    pub fn open(root: &Path) -> Result<Self> {
        let held = folder(root, true)?;
        let file = root.join(FILE);
        let exists = ordinary_file(&file)?;
        for suffix in ["-journal", "-wal", "-shm"] {
            ordinary_file(&root.join(format!("{FILE}{suffix}")))?;
        }
        let mut flags = OpenFlags::SQLITE_OPEN_READ_WRITE
            | OpenFlags::SQLITE_OPEN_NOFOLLOW
            | OpenFlags::SQLITE_OPEN_NO_MUTEX;
        if !exists {
            flags |= OpenFlags::SQLITE_OPEN_CREATE;
        }
        // SQLite's default Windows VFS truncates the journal path for a deep profile.
        let absolute = std::fs::canonicalize(root)?.join(FILE);
        let mut db = Connection::open_with_flags_and_vfs(&absolute, flags, "win32-longpath")?;
        ensure!(ordinary_file(&file)?, "checkpoint.lost_store");
        held.recheck()?;
        db.busy_timeout(std::time::Duration::from_secs(3))?;
        db.execute_batch("PRAGMA trusted_schema=OFF;PRAGMA foreign_keys=ON;PRAGMA synchronous=FULL;PRAGMA secure_delete=ON;PRAGMA temp_store=MEMORY;")?;
        let version: i64 = db.query_row("PRAGMA user_version", [], |row| row.get(0))?;
        if version == 0 {
            // Only initialise a truly empty store. Refuse newer or foreign metadata.
            let empty: bool =
                db.query_row("SELECT NOT EXISTS(SELECT 1 FROM sqlite_master)", [], |r| r.get(0))?;
            ensure!(empty, "checkpoint.unsupported_vault");
            db.execute_batch("PRAGMA auto_vacuum=FULL;")?;
            let tx = db.transaction_with_behavior(TransactionBehavior::Immediate)?;
            tx.execute_batch(SCHEMA)?;
            let mut salt = Zeroizing::new([0u8; 32]);
            getrandom::fill(&mut *salt).map_err(|_| anyhow::anyhow!("checkpoint.entropy"))?;
            tx.execute(
                "INSERT INTO controls VALUES(1,1,?1,NULL)",
                [seal(&*salt, "aura-checkpoint-v2/namespace")?],
            )?;
            tx.commit()?;
        } else {
            let app: i64 = db.query_row("PRAGMA application_id", [], |row| row.get(0))?;
            ensure!(version == 2 && app == 1096110675, "checkpoint.unsupported_vault");
        }
        let bytes: Vec<u8> =
            db.query_row("SELECT salt FROM controls WHERE id=1", [], |r| r.get(0))?;
        let raw = Zeroizing::new(open(&bytes, "aura-checkpoint-v2/namespace", 32)?);
        let salt = Zeroizing::new(<[u8; 32]>::try_from(raw.as_slice())?);
        Ok(Self { db, salt, _held: held })
    }
}

pub(super) fn footprint(db: &Connection) -> Result<u64> {
    Ok(db
        .query_row(
            "SELECT page_count * page_size FROM pragma_page_count,pragma_page_size",
            [],
            |r| r.get::<_, i64>(0),
        )?
        .try_into()?)
}
pub(super) fn reserved(db: &Connection) -> Result<u64> {
    let mut q = db.prepare(
        "SELECT publisher,publisher_start,sum(reserved) FROM receipts
        WHERE reserved>0 GROUP BY publisher,publisher_start",
    )?;
    let mut total = 0u64;
    let mut rows = q.query([])?;
    while let Some(row) = rows.next()? {
        let pid = row.get::<_, Option<u32>>(0)?;
        let birth = row.get::<_, Option<i64>>(1)?;
        if let (Some(pid), Some(start)) = (pid, birth)
            && super::publication::owner_exited(pid, u64::try_from(start)?)
        {
            continue;
        }
        total = total.saturating_add(u64::try_from(row.get::<_, i64>(2)?)?);
    }
    Ok(total)
}
pub(super) fn advance(tx: Transaction<'_>) -> Result<()> {
    ensure!(
        tx.execute("UPDATE controls SET generation=generation+1 WHERE id=1", [])? == 1,
        "checkpoint.lost_control"
    );
    tx.commit()?;
    Ok(())
}

pub(super) fn erase(tx: &Transaction<'_>, id: &str) -> Result<()> {
    // Copy only the small key list. An older pinned delta can still own a base.
    let mut keys = tx.prepare("SELECT session,key FROM members WHERE receipt=?")?;
    let keys = keys
        .query_map([id], |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)))?
        .collect::<rusqlite::Result<Vec<_>>>()?;
    ensure!(tx.execute("DELETE FROM receipts WHERE id=?", [id])? == 1, "checkpoint.stale");
    let mut gc = tx.prepare(
        "DELETE FROM objects WHERE session=?1 AND key=?2 AND NOT EXISTS
        (SELECT 1 FROM members WHERE session=?1 AND key=?2)",
    )?;
    for (session, key) in keys {
        gc.execute([session, key])?;
    }
    Ok(())
}

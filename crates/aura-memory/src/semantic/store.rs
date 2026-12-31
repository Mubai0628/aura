use super::matrix::{Row, RowBuilder, VectorMatrix};
use aura_memory_embedding::{EmbeddingError, EncodedInput};
use rusqlite::{Connection, OpenFlags, Transaction, params};
use std::{
    collections::BTreeMap,
    path::Path,
    time::{Duration, SystemTime},
};

const SCHEMA_VERSION: u32 = 1;
const SCHEMA: &str = "
CREATE TABLE owner (vault TEXT NOT NULL, space TEXT NOT NULL);
CREATE TABLE vectors (
    segment TEXT PRIMARY KEY, payload BLOB NOT NULL,
    input_revision TEXT NOT NULL, covered_from INTEGER NOT NULL, covered_to INTEGER NOT NULL,
    truncated INTEGER NOT NULL
);
CREATE TABLE notes (
    path TEXT PRIMARY KEY, revision TEXT NOT NULL, withheld INTEGER NOT NULL
);
CREATE TABLE segments (
    path TEXT NOT NULL REFERENCES notes(path) ON DELETE CASCADE,
    ordinal INTEGER NOT NULL, segment TEXT NOT NULL REFERENCES vectors(segment),
    PRIMARY KEY (path, ordinal)
);
";

pub(super) type StoreResult<T> = Result<T, EmbeddingError>;
pub(super) type IndexedNotes = BTreeMap<String, (String, Option<EmbeddingError>)>;

#[derive(Debug, Clone, Eq, PartialEq)]
pub(super) struct FileRevision {
    main: (u64, SystemTime, Option<SystemTime>),
    wal: Option<(u64, SystemTime, Option<SystemTime>)>,
}

impl FileRevision {
    pub fn read(path: &Path) -> Option<Self> {
        let stamp = |path: &Path| {
            let file = std::fs::symlink_metadata(path).ok()?;
            file.is_file().then_some((file.len(), file.modified().ok()?, file.created().ok()))
        };
        let mut wal = path.as_os_str().to_os_string();
        wal.push("-wal");
        Some(Self { main: stamp(path)?, wal: stamp(Path::new(&wal)) })
    }
}

pub(super) struct VectorStore(Connection);

pub(super) struct NoteUpdate {
    pub path: String,
    pub revision: String,
    pub segments: Vec<String>,
    pub withheld: Option<EmbeddingError>,
}

impl VectorStore {
    pub fn open(path: &Path, vault: &str, space: &str) -> StoreResult<Self> {
        let flags = OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_CREATE;
        let mut db = Connection::open_with_flags(path, flags | OpenFlags::SQLITE_OPEN_NOFOLLOW)
            .map_err(cache)?;
        db.busy_timeout(Duration::from_millis(100)).map_err(cache)?;
        db.pragma_update(None, "foreign_keys", true).map_err(cache)?;
        let journal_mode: String =
            db.pragma_query_value(None, "journal_mode", |row| row.get(0)).map_err(cache)?;
        if !journal_mode.eq_ignore_ascii_case("wal") {
            db.pragma_update(None, "journal_mode", "WAL").map_err(cache)?;
        }
        db.pragma_update(None, "synchronous", "NORMAL").map_err(cache)?;
        if version(&db)? == SCHEMA_VERSION
            && let Ok((stored_vault, stored_space)) =
                db.query_row("SELECT vault,space FROM owner", [], |row| {
                    Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
                })
        {
            if stored_vault != vault {
                return Err(EmbeddingError::Cache);
            }
            if stored_space == space {
                return Ok(Self(db));
            }
        }
        let tx = db.transaction().map_err(cache)?;
        prepare(&tx, vault, space)?;
        tx.commit().map_err(cache)?;
        Ok(Self(db))
    }

    pub fn open_readonly(path: &Path, vault: &str, space: &str) -> StoreResult<Option<Self>> {
        if !path.is_file() {
            return Ok(None);
        }
        let flags = OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NOFOLLOW;
        let Ok(db) = Connection::open_with_flags(path, flags) else {
            return Ok(None);
        };
        if db.busy_timeout(Duration::from_millis(100)).is_err() {
            return Ok(None);
        }
        if version(&db).ok() != Some(SCHEMA_VERSION) {
            return Ok(None);
        }
        let Ok((stored_vault, stored_space)) =
            db.query_row("SELECT vault,space FROM owner", [], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
        else {
            return Ok(None);
        };
        if stored_vault != vault {
            return Err(EmbeddingError::Cache);
        }
        if stored_space != space {
            return Ok(None);
        }
        Ok(Some(Self(db)))
    }

    pub fn has_orphan_vectors(&self) -> StoreResult<bool> {
        self.0
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM vectors WHERE segment NOT IN (SELECT segment FROM segments))",
                [],
                |row| row.get(0),
            )
            .map_err(cache)
    }

    pub fn indexed_notes(&self) -> StoreResult<IndexedNotes> {
        let mut statement =
            self.0.prepare("SELECT path,revision,withheld FROM notes").map_err(cache)?;
        let mut rows = statement.query([]).map_err(cache)?;
        let mut indexed = BTreeMap::new();
        while let Some(row) = rows.next().map_err(cache)? {
            let withheld = match row.get::<_, u32>(2).map_err(cache)? {
                0 => None,
                1 => Some(EmbeddingError::Credentials),
                2 => Some(EmbeddingError::InputLimit),
                _ => return Err(EmbeddingError::Cache),
            };
            indexed.insert(row.get(0).map_err(cache)?, (row.get(1).map_err(cache)?, withheld));
        }
        Ok(indexed)
    }

    pub fn rebind_note_revision(
        &mut self,
        path: &str,
        old_hash: &str,
        new_hash: &str,
    ) -> StoreResult<bool> {
        let changed = self
            .0
            .execute(
                "UPDATE notes SET revision=?1 WHERE path=?2 AND revision=?3",
                params![new_hash, path, old_hash],
            )
            .map_err(cache)?;
        Ok(changed > 0)
    }

    pub fn has_vector(&self, segment: &str) -> StoreResult<bool> {
        self.0
            .prepare("SELECT EXISTS(SELECT 1 FROM vectors WHERE segment=?1 AND truncated=0)")
            .map_err(cache)?
            .query_row([segment], |row| row.get(0))
            .map_err(cache)
    }

    pub fn commit(
        &mut self,
        notes: &[NoteUpdate],
        added: BTreeMap<String, EncodedInput>,
        prune: Option<&[String]>,
    ) -> StoreResult<()> {
        let tx = self.0.transaction().map_err(cache)?;
        {
            let mut put_vector = tx
                .prepare("INSERT OR REPLACE INTO vectors VALUES(?1,?2,?3,?4,?5,?6)")
                .map_err(cache)?;
            for (key, input) in added {
                let payload = input.vector.iter().flat_map(|v| v.to_le_bytes()).collect::<Vec<_>>();
                put_vector
                    .execute(params![
                        key,
                        payload,
                        input.input_revision.to_string(),
                        input.encoded_coverage.start_byte as i64,
                        input.encoded_coverage.end_byte as i64,
                        input.truncated
                    ])
                    .map_err(cache)?;
            }
            let mut delete = tx.prepare("DELETE FROM notes WHERE path=?1").map_err(cache)?;
            let mut put_note = tx.prepare("INSERT INTO notes VALUES(?1,?2,?3)").map_err(cache)?;
            let mut put_segment =
                tx.prepare("INSERT INTO segments VALUES(?1,?2,?3)").map_err(cache)?;
            for note in notes {
                let withheld = match note.withheld {
                    None => 0,
                    Some(EmbeddingError::Credentials) => 1,
                    Some(EmbeddingError::InputLimit) => 2,
                    Some(_) => return Err(EmbeddingError::Cache),
                };
                delete.execute([&note.path]).map_err(cache)?;
                put_note.execute(params![note.path, note.revision, withheld]).map_err(cache)?;
                for (ordinal, key) in note.segments.iter().enumerate() {
                    put_segment.execute(params![note.path, ordinal as i64, key]).map_err(cache)?;
                }
            }
            if let Some(obsolete) = prune {
                for path in obsolete {
                    delete.execute([path]).map_err(cache)?;
                }
                tx.execute(
                    "DELETE FROM vectors WHERE segment NOT IN (SELECT segment FROM segments)",
                    [],
                )
                .map_err(cache)?;
            }
        }
        tx.commit().map_err(cache)
    }

    pub fn load(&self, dimensions: usize) -> StoreResult<VectorMatrix> {
        let mut statement = self
            .0
            .prepare(
                "SELECT n.path,n.revision,v.payload FROM notes n
             JOIN segments s ON n.path=s.path JOIN vectors v ON v.segment=s.segment
             WHERE n.withheld=0 AND v.truncated=0 ORDER BY n.path,s.ordinal",
            )
            .map_err(cache)?;
        let mut rows = statement.query([]).map_err(cache)?;
        let mut matrix = VectorMatrix::default();
        let mut current: Option<(String, String, RowBuilder)> = None;
        while let Some(row) = rows.next().map_err(cache)? {
            let path = row.get_ref(0).map_err(cache)?.as_str().map_err(cache)?;
            if current.as_ref().is_none_or(|entry| entry.0 != path) {
                if let Some((path, revision, builder)) = current.take() {
                    matrix.insert(path, builder.finish(revision)?);
                }
                current = Some((
                    path.to_owned(),
                    row.get(1).map_err(cache)?,
                    RowBuilder::new(dimensions),
                ));
            }
            current
                .as_mut()
                .expect("current path")
                .2
                .push(row.get_ref(2).map_err(cache)?.as_blob().map_err(cache)?)?;
        }
        if let Some((path, revision, builder)) = current {
            matrix.insert(path, builder.finish(revision)?);
        }
        Ok(matrix)
    }

    pub fn load_updated(&self, note: &NoteUpdate, dimensions: usize) -> StoreResult<Option<Row>> {
        if note.withheld.is_some() || note.segments.is_empty() {
            return Ok(None);
        }
        let mut statement = self
            .0
            .prepare(
                "SELECT v.payload FROM segments s JOIN vectors v ON v.segment=s.segment
             WHERE s.path=?1 AND v.truncated=0 ORDER BY s.ordinal",
            )
            .map_err(cache)?;
        let mut rows = statement.query([&note.path]).map_err(cache)?;
        let mut builder = RowBuilder::new(dimensions);
        while let Some(row) = rows.next().map_err(cache)? {
            builder.push(row.get_ref(0).map_err(cache)?.as_blob().map_err(cache)?)?;
        }
        builder.finish(note.revision.clone()).map(Some)
    }

    pub fn discard(path: &Path) -> StoreResult<()> {
        let name = path.file_name().ok_or(EmbeddingError::Cache)?;
        for suffix in ["", "-wal", "-shm"] {
            let mut leaf = name.to_os_string();
            leaf.push(suffix);
            match std::fs::remove_file(path.with_file_name(leaf)) {
                Ok(()) => {}
                Err(error) if error.kind() == std::io::ErrorKind::NotFound => {}
                Err(_) => return Err(EmbeddingError::Cache),
            }
        }
        Ok(())
    }
}

fn cache<E>(_: E) -> EmbeddingError {
    EmbeddingError::Cache
}

fn version(db: &Connection) -> StoreResult<u32> {
    db.pragma_query_value(None, "user_version", |row| row.get(0)).map_err(cache)
}

fn prepare(tx: &Transaction<'_>, vault: &str, space: &str) -> StoreResult<()> {
    match version(tx)? {
        0 => {
            let foreign: bool = tx
                .query_row(
                    "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name NOT LIKE 'sqlite_%')",
                    [],
                    |row| row.get(0),
                )
                .map_err(cache)?;
            if foreign {
                return Err(EmbeddingError::Cache);
            }
            tx.execute_batch(SCHEMA).map_err(cache)?;
            tx.execute("INSERT INTO owner VALUES(?1,?2)", [vault, space]).map_err(cache)?;
            tx.pragma_update(None, "user_version", SCHEMA_VERSION).map_err(cache)?;
        }
        SCHEMA_VERSION => {
            let (stored_vault, stored_space): (String, String) = tx
                .query_row("SELECT vault,space FROM owner", [], |row| {
                    Ok((row.get(0)?, row.get(1)?))
                })
                .map_err(cache)?;
            if stored_vault != vault {
                return Err(EmbeddingError::Cache);
            }
            if stored_space != space {
                tx.execute_batch("DELETE FROM notes; DELETE FROM vectors;").map_err(cache)?;
                tx.execute("UPDATE owner SET space=?1", [space]).map_err(cache)?;
            }
        }
        _ => return Err(EmbeddingError::Cache),
    }
    Ok(())
}

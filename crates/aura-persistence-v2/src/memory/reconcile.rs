use super::{IndexedFileStamp, MemoryIndex};
use aura_domain_common::UtcTimestamp;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Row, params};
use std::collections::BTreeMap;

pub struct IndexedRevision {
    pub hash: String,
    pub indexed_at: UtcTimestamp,
    pub size: Option<i64>,
    pub modified_ns: Option<i64>,
}

impl MemoryIndex {
    pub fn forgotten_paths(&self, after: &str, limit: u32) -> StoreResult<Vec<String>> {
        let mut query = self.connection.prepare(
            "SELECT relative_path FROM memory_entries
             WHERE valid=1 AND status='forgotten' AND relative_path>?1
             ORDER BY relative_path LIMIT ?2",
        )?;
        Ok(query
            .query_map(rusqlite::params![after, limit], |row| row.get(0))?
            .collect::<Result<_, _>>()?)
    }

    pub fn root_identity(&self) -> StoreResult<Option<String>> {
        Ok(self.connection.query_row(
            "SELECT root_identity_json FROM memory_vaults",
            [],
            |row| row.get(0),
        )?)
    }

    pub fn indexed_revisions(&self) -> StoreResult<BTreeMap<String, IndexedRevision>> {
        let mut statement = self.connection.prepare(
            "SELECT relative_path,content_hash,indexed_at,file_size,file_mtime FROM memory_entries",
        )?;
        let mut rows = statement.query([])?;
        let mut revisions = BTreeMap::new();
        while let Some(row) = rows.next()? {
            revisions.insert(row.get(0)?, revision(row)?);
        }
        Ok(revisions)
    }

    pub fn indexed_revision(&self, path: &str) -> StoreResult<Option<IndexedRevision>> {
        let mut statement = self.connection.prepare(
            "SELECT relative_path,content_hash,indexed_at,file_size,file_mtime
             FROM memory_entries WHERE relative_path=?1",
        )?;
        statement.query([path])?.next()?.map(revision).transpose()
    }

    pub fn refresh_stamps(&mut self, files: &[(String, IndexedFileStamp)]) -> StoreResult<()> {
        if files.is_empty() {
            return Ok(());
        }
        let tx = self.connection.transaction()?;
        {
            let mut statement = tx.prepare(
                "UPDATE memory_entries SET file_size=?2,file_mtime=?3 WHERE relative_path=?1",
            )?;
            for (path, stamp) in files {
                statement.execute(params![path, stamp.size, stamp.modified_ns])?;
            }
        }
        tx.commit()?;
        Ok(())
    }
}

fn revision(row: &Row<'_>) -> StoreResult<IndexedRevision> {
    let indexed_at =
        row.get::<_, String>(2)?.parse().map_err(|_| Error::Invalid("memory index timestamp"))?;
    Ok(IndexedRevision {
        hash: row.get(1)?,
        indexed_at,
        size: row.get(3)?,
        modified_ns: row.get(4)?,
    })
}

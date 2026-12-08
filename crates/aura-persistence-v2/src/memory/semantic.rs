use super::{MemoryIndex, MemorySearch, RankedCandidate};
use aura_domain_common::UtcTimestamp;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{OptionalExtension, params};

impl MemoryIndex {
    pub fn active_memory_revisions(&self) -> StoreResult<Vec<(String, String)>> {
        let mut statement = self.connection.prepare(
            "SELECT relative_path,content_hash FROM memory_entries
             WHERE valid=1 AND status IN ('active','conflicted') ORDER BY relative_path",
        )?;
        Ok(statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<_, _>>()?)
    }

    pub fn semantic_candidate(
        &self,
        request: &MemorySearch,
        path: &str,
        revision: &str,
    ) -> StoreResult<Option<RankedCandidate>> {
        let row: Option<(String, String, String, String)> = self
            .connection
            .query_row(
                "SELECT e.title,e.body_hash,e.updated_at,f.body FROM memory_entries e
             JOIN memory_fts f ON e.fts_id=f.rowid
             WHERE e.relative_path=?1 AND e.content_hash=?2 AND e.valid=1
             AND e.status IN ('active','conflicted') AND (?3 IS NULL OR e.category=?3)",
                params![path, revision, request.category],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )
            .optional()?;
        row.map(|(title, body_hash, updated_at, body)| {
            Ok(RankedCandidate {
                path: path.into(),
                title,
                hash: revision.into(),
                body_hash,
                excerpt: body.chars().take(400).collect(),
                score: 0.0,
                updated_at: updated_at
                    .parse::<UtcTimestamp>()
                    .map_err(|_| Error::Invalid("memory index update timestamp"))?,
            })
        })
        .transpose()
    }
}

use aura_persistence_core::StoreResult;
use rusqlite::params;

use super::MemoryIndex;

pub struct StandingPath {
    pub path: String,
    pub id: String,
    pub hash: String,
}

pub struct RankedStandingPath {
    pub path: StandingPath,
    pub indexed_total: usize,
}

impl MemoryIndex {
    pub fn ranked_standing_paths(&self, limit: usize) -> StoreResult<Vec<RankedStandingPath>> {
        let mut query = self.connection.prepare(
            "SELECT relative_path,memory_id,content_hash,count(*) OVER ()
             FROM memory_entries INDEXED BY memory_entries_standing
             WHERE standing=1 AND valid=1 AND status IN ('active','conflicted','superseded')
               AND status<>'superseded'
             ORDER BY importance DESC, confidence DESC, relative_path
             LIMIT ?1",
        )?;
        Ok(query
            .query_map([limit as i64], |row| {
                Ok(RankedStandingPath {
                    path: StandingPath { path: row.get(0)?, id: row.get(1)?, hash: row.get(2)? },
                    indexed_total: row.get::<_, u32>(3)? as usize,
                })
            })?
            .collect::<Result<_, _>>()?)
    }
}

impl MemoryIndex {
    pub fn standing_paths(
        &self,
        after: &str,
        limit: u32,
        show_superseded: bool,
    ) -> StoreResult<Vec<StandingPath>> {
        let mut statement = self.connection.prepare(
            "SELECT relative_path,memory_id,content_hash
             FROM memory_entries INDEXED BY memory_entries_standing
             WHERE standing=1 AND valid=1 AND status IN ('active','conflicted','superseded')
               AND relative_path>?1 AND (?2 OR status<>'superseded')
             ORDER BY relative_path LIMIT ?3",
        )?;
        Ok(statement
            .query_map(params![after, show_superseded, limit], |row| {
                Ok(StandingPath { path: row.get(0)?, id: row.get(1)?, hash: row.get(2)? })
            })?
            .collect::<Result<_, _>>()?)
    }
}

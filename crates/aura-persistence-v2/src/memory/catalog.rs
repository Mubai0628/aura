//! Lightweight active-note catalog and high-priority preference queries.
use super::MemoryIndex;
use aura_persistence_core::StoreResult;
use serde::Deserialize;

#[derive(Default, Deserialize)]
struct CatalogMeta {
    #[serde(default)]
    tags: Vec<String>,
    #[serde(default)]
    source_sessions: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct ActiveMemoryCatalogRow {
    pub memory_id: String,
    pub relative_path: String,
    pub title: String,
    pub category: String,
    pub importance: u8,
    pub updated_at: String,
    pub content_hash: String,
    pub tags: Vec<String>,
    pub source_sessions: Vec<String>,
}

#[derive(Clone, Debug)]
pub struct HighPriorityPreferenceRow {
    pub memory_id: String,
    pub relative_path: String,
    pub title: String,
    pub category: String,
    pub importance: u8,
    pub content_hash: String,
    pub updated_at: String,
}

impl MemoryIndex {
    /// Lists up to `limit` most recently updated valid active notes without reading full bodies.
    pub fn active_catalog(&self, limit: usize) -> StoreResult<Vec<ActiveMemoryCatalogRow>> {
        let cap = i64::try_from(limit.min(500)).unwrap_or(500);
        if cap <= 0 {
            return Ok(Vec::new());
        }
        let mut statement = self.connection.prepare(
            "SELECT memory_id, relative_path, title, category, importance, updated_at, content_hash, metadata_json
             FROM memory_entries
             WHERE status = 'active' AND valid = 1
             ORDER BY updated_at DESC
             LIMIT ?1",
        )?;
        let rows = statement
            .query_map([cap], |row| {
                let metadata_json: Option<String> = row.get(7)?;
                let meta = metadata_json
                    .as_deref()
                    .and_then(|raw| serde_json::from_str::<CatalogMeta>(raw).ok())
                    .unwrap_or_default();
                let importance_i64: i64 = row.get(4)?;
                Ok(ActiveMemoryCatalogRow {
                    memory_id: row.get(0)?,
                    relative_path: row.get(1)?,
                    title: row.get(2)?,
                    category: row.get(3)?,
                    importance: u8::try_from(importance_i64.clamp(1, 5)).unwrap_or(3),
                    updated_at: row.get(5)?,
                    content_hash: row.get(6)?,
                    tags: meta.tags,
                    source_sessions: meta.source_sessions,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }

    /// Lists up to `limit` highest-priority non-standing conventions/decisions via the partial index.
    pub fn high_priority_preferences(
        &self,
        limit: usize,
    ) -> StoreResult<Vec<HighPriorityPreferenceRow>> {
        let cap = i64::try_from(limit.min(32)).unwrap_or(32);
        if cap <= 0 {
            return Ok(Vec::new());
        }
        let mut statement = self.connection.prepare(
            "SELECT memory_id, relative_path, title, category, importance, content_hash, updated_at
             FROM memory_entries
             WHERE status = 'active' AND valid = 1 AND standing = 0
               AND importance >= 4 AND category IN ('conventions', 'decisions')
             ORDER BY importance DESC, updated_at DESC, relative_path ASC
             LIMIT ?1",
        )?;
        let rows = statement
            .query_map([cap], |row| {
                let importance_i64: i64 = row.get(4)?;
                Ok(HighPriorityPreferenceRow {
                    memory_id: row.get(0)?,
                    relative_path: row.get(1)?,
                    title: row.get(2)?,
                    category: row.get(3)?,
                    importance: u8::try_from(importance_i64.clamp(1, 5)).unwrap_or(4),
                    content_hash: row.get(5)?,
                    updated_at: row.get(6)?,
                })
            })?
            .collect::<rusqlite::Result<Vec<_>>>()?;
        Ok(rows)
    }
}

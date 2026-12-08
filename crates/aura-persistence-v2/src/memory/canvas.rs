use super::{MemoryIndex, structure::CachedStructure};
use aura_memory_domain::{MemoryMetadata, MemorySourceTimes, StructuredEvidenceView};
use aura_persistence_core::StoreResult;
use rusqlite::{OptionalExtension, Row, params};
use std::collections::{BTreeSet, VecDeque};

const JOURNAL_CAPACITY: usize = 2048;
pub const SOURCE_BATCH: usize = 64;

#[derive(Default)]
pub(super) struct Changes {
    entries: VecDeque<(u64, String)>,
    floor: u64,
    version: u64,
}

pub enum CanvasChanges {
    Rebuild,
    Paths { paths: BTreeSet<String>, through: u64 },
}

impl Changes {
    pub fn reset(&mut self) {
        self.version += 1;
        self.floor = self.version;
        self.entries.clear();
    }

    pub fn record(&mut self, paths: impl IntoIterator<Item = String>) {
        for path in paths {
            self.version += 1;
            self.entries.push_back((self.version, path));
            if self.entries.len() > JOURNAL_CAPACITY
                && let Some((evicted, _)) = self.entries.pop_front()
            {
                self.floor = evicted;
            }
        }
    }
}

#[derive(Clone, Debug)]
pub struct CanvasSourceRow {
    pub path: String,
    pub content_hash: String,
    pub title: String,
    pub excerpt: String,
    pub metadata: MemoryMetadata,
    pub times: MemorySourceTimes,
    pub structure: StructuredEvidenceView,
    pub standing: bool,
    pub links: Vec<(String, String)>,
}

const FIELDS: &str =
    "SELECT e.relative_path,e.content_hash,e.title,substr(f.body,1,2048),e.metadata_json,
     e.unknown_fields,e.structured_json,e.standing
     FROM memory_entries e JOIN memory_fts f ON f.rowid=e.fts_id
     WHERE e.valid=1 AND e.status <> 'forgotten'";

impl MemoryIndex {
    pub fn canvas_revision(&self) -> u64 {
        self.canvas.version
    }

    pub fn canvas_changes_since(&self, since: u64) -> CanvasChanges {
        if since < self.canvas.floor || since > self.canvas.version {
            return CanvasChanges::Rebuild;
        }
        let start = self.canvas.entries.partition_point(|(version, _)| *version <= since);
        let slice = self.canvas.entries.iter().skip(start).take(SOURCE_BATCH);
        let through = self
            .canvas
            .entries
            .get(start + SOURCE_BATCH - 1)
            .map_or(self.canvas.version, |(version, _)| *version);
        CanvasChanges::Paths { paths: slice.map(|(_, path)| path.clone()).collect(), through }
    }

    pub fn canvas_page(&self, after: &str) -> StoreResult<Vec<CanvasSourceRow>> {
        let sql = format!("{FIELDS} AND e.relative_path>?1 ORDER BY e.relative_path LIMIT ?2");
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query(params![after, SOURCE_BATCH as u32])?;
        let mut page = Vec::new();
        while let Some(row) = rows.next()? {
            page.push(self.canvas_row(row)?);
        }
        Ok(page)
    }

    pub fn canvas_source(&self, path: &str) -> StoreResult<Option<CanvasSourceRow>> {
        let sql = format!("{FIELDS} AND e.relative_path=?1");
        let mut statement = self.connection.prepare(&sql)?;
        let mut rows = statement.query([path])?;
        rows.next()?.map(|row| self.canvas_row(row)).transpose()
    }

    fn canvas_row(&self, row: &Row<'_>) -> StoreResult<CanvasSourceRow> {
        let path: String = row.get(0)?;
        let metadata: MemoryMetadata = serde_json::from_str(&row.get::<_, String>(4)?)?;
        let unknown: Vec<String> = serde_json::from_str(&row.get::<_, String>(5)?)?;
        let stored: Option<String> = row.get(6)?;
        let structure: CachedStructure =
            stored.as_deref().map(serde_json::from_str).transpose()?.unwrap_or_default();
        let mut links = self.connection.prepare(
            "SELECT relation,target_id FROM memory_links WHERE source_path=?1 ORDER BY relation,target_id LIMIT 64",
        )?;
        Ok(CanvasSourceRow {
            content_hash: row.get(1)?,
            title: row.get(2)?,
            excerpt: row.get(3)?,
            times: MemorySourceTimes::from_metadata(&metadata, &unknown),
            structure: structure.evidence,
            standing: row.get(7)?,
            links: links
                .query_map([&path], |r| Ok((r.get(0)?, r.get(1)?)))?
                .collect::<Result<_, _>>()?,
            metadata,
            path,
        })
    }

    pub fn canvas_path_id(&self, path: &str) -> StoreResult<Option<String>> {
        Ok(self.connection.query_row(
            "SELECT memory_id FROM memory_entries WHERE relative_path=?1 AND valid=1 AND status <> 'forgotten'",
            [path],
            |r| r.get(0),
        ).optional()?)
    }
}

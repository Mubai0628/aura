use aura_domain_common::{ArtifactId, UtcTimestamp};
use aura_memory_domain::{MemoryDocument, MemoryHistory, VaultScope};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, OptionalExtension, params};
use std::{cell::RefCell, path::Path};

use super::term_frequency::TermFrequencies;

pub struct MemoryIndex {
    pub(super) connection: Connection,
    pub(super) term_frequencies: RefCell<TermFrequencies>,
    pub(super) tool_window: RefCell<Option<super::ranked::ToolWindow>>,
    pub(super) canvas: super::canvas::Changes,
}

#[derive(Clone, Debug)]
pub struct IndexedFile {
    pub path: String,
    pub hash: String,
    pub note: Option<MemoryDocument>,
    pub invalid_reason: Option<String>,
    pub stamp: Option<IndexedFileStamp>,
}

#[derive(Clone, Copy, Debug)]
pub struct IndexedFileStamp {
    pub size: i64,
    pub modified_ns: Option<i64>,
}

#[derive(Clone, Debug, Default, serde::Serialize, serde::Deserialize)]
pub struct VaultIndexStatus {
    pub valid: u64,
    pub invalid: u64,
    pub rebuilding: bool,
    pub watcher_error: Option<String>,
}

impl MemoryIndex {
    fn new(connection: Connection) -> Self {
        Self {
            connection,
            term_frequencies: RefCell::default(),
            tool_window: RefCell::default(),
            canvas: Default::default(),
        }
    }

    /// A process-local cache key. It changes when this writer applies an index update.
    pub fn source_revision(&self) -> u64 {
        self.connection.total_changes()
    }

    pub fn open_reader(cache: &Path) -> StoreResult<Self> {
        Ok(Self::new(aura_persistence_core::open_reader(cache)?))
    }
    pub fn open_recall_reader(cache: &Path) -> StoreResult<Self> {
        Ok(Self::new(super::cache::recall_connection(cache, false)?))
    }
    pub fn open_recall_updater(cache: &Path) -> StoreResult<Self> {
        Ok(Self::new(super::cache::recall_connection(cache, true)?))
    }
    pub fn check_recall_access(cache: &Path) -> StoreResult<()> {
        let index = Self::open_recall_reader(cache)?;
        let _: i32 = index.connection.pragma_query_value(None, "user_version", |row| row.get(0))?;
        Ok(())
    }
    /// The cache contains exactly one Vault identity. An existing cache for a
    /// different Vault is refused instead of becoming a cross-project index.
    pub fn open(cache: &Path, vault_id: &str, scope: VaultScope) -> StoreResult<Self> {
        Ok(Self::open_for_vault(cache, vault_id, scope)?.0)
    }

    pub fn open_for_vault(
        cache: &Path,
        vault_id: &str,
        scope: VaultScope,
    ) -> StoreResult<(Self, bool)> {
        let (connection, created) = super::cache::open(cache, vault_id, scope)?;
        Ok((Self::new(connection), created))
    }

    pub fn set_state(&self, state: &str, identity: Option<&str>) -> StoreResult<()> {
        self.connection.execute(
            "UPDATE memory_vaults SET state=?1, root_identity_json=COALESCE(?2,root_identity_json)
             WHERE state<>?1 OR (?2 IS NOT NULL AND root_identity_json IS NOT ?2)",
            params![state, identity],
        )?;
        Ok(())
    }

    pub fn replace_all(&mut self, files: &[IndexedFile]) -> StoreResult<()> {
        self.replace_files_and_history(files, &[])
    }

    pub fn replace_files_and_history(
        &mut self,
        files: &[IndexedFile],
        history: &[MemoryHistory],
    ) -> StoreResult<()> {
        let tx = self.connection.transaction()?;
        tx.execute("DELETE FROM memory_links", [])?;
        tx.execute("DELETE FROM memory_entries", [])?;
        tx.execute("DELETE FROM memory_fts", [])?;
        tx.execute(
            "UPDATE memory_vaults SET source_generation=?1",
            [ArtifactId::new().to_string()],
        )?;
        put_files(&tx, files)?;
        mark_duplicates(&tx)?;
        super::history::insert_history(&tx, history)?;
        tx.commit()?;
        self.canvas.reset();
        Ok(())
    }

    /// Change only the watcher delta; duplicate IDs are re-evaluated as a group.
    pub fn update_files(&mut self, files: &[IndexedFile], removed: &[String]) -> StoreResult<()> {
        self.update_files_and_history(files, removed, &[])
    }

    pub fn update_files_and_history(
        &mut self,
        files: &[IndexedFile],
        removed: &[String],
        history: &[MemoryHistory],
    ) -> StoreResult<()> {
        if files.is_empty() && removed.is_empty() {
            return self.append_history(history);
        }
        let tx = self.connection.transaction()?;
        {
            let mut entries =
                tx.prepare("DELETE FROM memory_entries WHERE relative_path=?1 RETURNING fts_id")?;
            let mut fulltext = tx.prepare("DELETE FROM memory_fts WHERE rowid=?1")?;
            for path in
                removed.iter().map(String::as_str).chain(files.iter().map(|f| f.path.as_str()))
            {
                if let Some(id) =
                    entries.query_row([path], |row| row.get::<_, i64>(0)).optional()?
                {
                    fulltext.execute([id])?;
                }
            }
        }
        put_files(&tx, files)?;
        let duplicates = mark_duplicates(&tx)?;
        super::history::insert_history(&tx, history)?;
        tx.commit()?;
        self.canvas.record(
            removed.iter().cloned().chain(files.iter().map(|f| f.path.clone())).chain(duplicates),
        );
        Ok(())
    }

    pub fn tagged_paths(
        &self,
        tag: &str,
        category: Option<&str>,
        include_inactive: bool,
        limit: u32,
    ) -> StoreResult<Vec<(String, String)>> {
        let mut statement = self.connection.prepare(
            "SELECT e.relative_path,e.content_hash FROM memory_entries e
             WHERE e.valid=1 AND (?3 OR e.status NOT IN ('forgotten','archived','superseded'))
             AND (?2 IS NULL OR e.category=?2)
             AND EXISTS(SELECT 1 FROM json_each(e.metadata_json, '$.tags') WHERE value=?1)
             ORDER BY e.updated_at DESC,e.relative_path LIMIT ?4",
        )?;
        let rows = statement.query_map(params![tag, category, include_inactive, limit], |row| {
            Ok((row.get(0)?, row.get(1)?))
        })?;
        Ok(rows.collect::<Result<_, _>>()?)
    }

    pub fn active_exact_body_paths(&self, body: &str, limit: usize) -> StoreResult<Vec<String>> {
        let mut rows = self.connection.prepare(
            "SELECT relative_path FROM memory_entries WHERE valid=1 AND status IN ('active','conflicted') AND body_hash=?1 ORDER BY relative_path LIMIT ?2"
        )?;
        Ok(rows
            .query_map(
                params![super::search_index::body_hash(body), limit.min(32) as i64],
                |row| row.get(0),
            )?
            .collect::<Result<Vec<_>, _>>()?)
    }

    pub fn files(&self) -> StoreResult<Vec<(String, String)>> {
        let mut s = self.connection.prepare(
            "SELECT relative_path,content_hash FROM memory_entries ORDER BY relative_path",
        )?;
        Ok(s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
    }
    pub fn readiness(&self) -> StoreResult<String> {
        Ok(self.connection.query_row("SELECT state FROM memory_vaults", [], |row| row.get(0))?)
    }
    pub fn recall_readiness(&self, id: &str, scope: VaultScope) -> StoreResult<String> {
        let (kind, workspace) = match scope {
            VaultScope::Global => ("global", None),
            VaultScope::Project { workspace_id } => ("project", Some(workspace_id.to_string())),
        };
        let (stored_id, stored_kind, stored_workspace, state): (String, String, Option<String>, _) =
            self.connection.query_row(
                "SELECT vault_id,scope,workspace_id,state FROM memory_vaults",
                [],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
            )?;
        if stored_id != id || stored_kind != kind || stored_workspace != workspace {
            return Err(Error::Invalid("independent Vault cache identity or scope"));
        }
        Ok(state)
    }
    pub fn path_for_id(&self, id: &str) -> StoreResult<Option<String>> {
        let mut s = self.connection.prepare(
            "SELECT relative_path FROM memory_entries WHERE memory_id=?1 AND valid=1 LIMIT 2",
        )?;
        let paths: Vec<String> = s.query_map([id], |r| r.get(0))?.collect::<Result<_, _>>()?;
        Ok(if paths.len() == 1 { paths.into_iter().next() } else { None })
    }
    pub fn contains_id(&self, id: &str) -> StoreResult<bool> {
        Ok(self.connection.query_row(
            "SELECT EXISTS(SELECT 1 FROM memory_entries WHERE memory_id=?1)",
            [id],
            |r| r.get(0),
        )?)
    }
    pub fn status(&self) -> StoreResult<VaultIndexStatus> {
        let valid:i64 = self.connection.query_row("SELECT count(*) FROM memory_entries WHERE valid=1 AND status NOT IN ('forgotten','archived','superseded')", [], |r| r.get(0))?;
        let invalid: i64 = self.connection.query_row(
            "SELECT count(*) FROM memory_entries WHERE valid=0",
            [],
            |r| r.get(0),
        )?;
        let state = self.readiness()?;
        Ok(VaultIndexStatus {
            valid: valid as u64,
            invalid: invalid as u64,
            rebuilding: state == "rebuilding",
            watcher_error: state.strip_prefix("watcher_error:").map(str::to_owned),
        })
    }
    pub fn valid_file_count(&self) -> StoreResult<u64> {
        let count: i64 = self.connection.query_row(
            "SELECT count(*) FROM memory_entries WHERE valid=1",
            [],
            |r| r.get(0),
        )?;
        Ok(count as u64)
    }
    pub fn invalid_files(&self) -> StoreResult<Vec<(String, String)>> {
        let mut s = self.connection.prepare("SELECT relative_path,invalid_reason FROM memory_entries WHERE valid=0 ORDER BY relative_path")?;
        Ok(s.query_map([], |r| Ok((r.get(0)?, r.get(1)?)))?.collect::<Result<_, _>>()?)
    }
}

fn put_files(tx: &Connection, files: &[IndexedFile]) -> StoreResult<()> {
    if files.is_empty() {
        return Ok(());
    }
    let mut invalid = tx.prepare(
        "INSERT INTO memory_entries(relative_path,title,content_hash,valid,invalid_reason,indexed_at,file_size,file_mtime)
         VALUES(?1,'',?2,0,?3,?4,?5,?6)",
    )?;
    let mut entries = tx.prepare(
        "INSERT INTO memory_entries(relative_path,memory_id,title,category,status,importance,confidence,recall_weight,updated_at,content_hash,valid,metadata_json,indexed_at,body_hash,file_size,file_mtime,unknown_fields,last_confirmed_at,standing,structured_json)
        VALUES(?1,?2,?3,?4,?5,?6,?7,?8,?9,?10,1,?11,?12,?13,?14,?15,?16,?17,?18,?19)",
    )?;
    let mut links = tx.prepare("INSERT OR IGNORE INTO memory_links VALUES(?1,?2,?3)")?;
    let mut text = super::search_index::TextIndex::new(tx)?;
    let scope = super::structure::vault_scope(tx)?;
    for file in files {
        let at = UtcTimestamp::now().to_string();
        let size = file.stamp.map(|stamp| stamp.size);
        let modified = file.stamp.and_then(|stamp| stamp.modified_ns);
        let Some(note) = &file.note else {
            invalid.execute(params![
                file.path,
                file.hash,
                file.invalid_reason.as_deref().unwrap_or("invalid note"),
                at,
                size,
                modified
            ])?;
            continue;
        };
        let m = &note.metadata;
        let title = note.title();
        let status = serde_json::to_value(m.status)?;
        let status = status.as_str().ok_or(Error::Invalid("memory status"))?;
        let unknown = m.unknown_fields();
        let unknown = (!unknown.is_empty()).then(|| serde_json::to_string(&unknown)).transpose()?;
        let rowid = entries.insert(params![
            file.path,
            m.id.to_string(),
            title,
            m.category,
            status,
            m.importance,
            m.confidence,
            m.recall_weight,
            ordered_timestamp(m.updated_at),
            file.hash,
            serde_json::to_string(m)?,
            at,
            super::search_index::body_hash(&note.body),
            size,
            modified,
            unknown.as_deref().unwrap_or("[]"),
            m.last_confirmed_at.map(ordered_timestamp),
            m.always_applies(),
            super::structure::project(note, scope)?,
        ])?;
        text.insert(rowid, &file.path, &title, &note.body, status)?;
        for (kind, ids) in [
            ("related", &m.related_ids),
            ("supersedes", &m.supersedes_ids),
            ("conflicts", &m.conflicts_with_ids),
        ] {
            for id in ids {
                links.execute(params![file.path, id.to_string(), kind])?;
            }
        }
        // Wiki-links are local names, never a request to open another Vault.
        for link in note.body.split("[[").skip(1).filter_map(|p| p.split_once("]]").map(|(l, _)| l))
        {
            links.execute(params![file.path, link, "wikilink"])?;
        }
    }
    Ok(())
}

fn ordered_timestamp(timestamp: UtcTimestamp) -> String {
    let text = timestamp.to_string();
    let seconds = text.trim_end_matches('Z').split('.').next().expect("UTC timestamp");
    format!("{seconds}.{:09}Z", timestamp.value().nanosecond())
}

fn mark_duplicates(tx: &Connection) -> StoreResult<Vec<String>> {
    let mut paths = Vec::new();
    let mut fts = tx.prepare("UPDATE memory_fts SET eligibility=?1 WHERE rowid=?2")?;
    // Only rewrite postings when duplicate detection changes their eligibility.
    for sql in [
        "UPDATE memory_entries AS e SET valid=1,invalid_reason=NULL
         WHERE invalid_reason='duplicate memory id' AND NOT EXISTS(
             SELECT 1 FROM memory_entries peer
             WHERE peer.memory_id=e.memory_id AND peer.fts_id<>e.fts_id
         ) RETURNING fts_id,valid,status,relative_path",
        "UPDATE memory_entries SET valid=0,invalid_reason='duplicate memory id'
         WHERE valid=1 AND memory_id IN (
             SELECT memory_id FROM memory_entries WHERE memory_id IS NOT NULL
             GROUP BY memory_id HAVING count(*)>1
         ) RETURNING fts_id,valid,status,relative_path",
    ] {
        let mut changed = tx.prepare(sql)?;
        let mut rows = changed.query([])?;
        while let Some(row) = rows.next()? {
            let id: i64 = row.get(0)?;
            let valid = row.get(1)?;
            let status: String = row.get(2)?;
            paths.push(row.get(3)?);
            let marker = super::search_index::eligibility(valid, &status);
            if fts.execute(params![marker, id])? != 1 {
                return Err(Error::Invalid("missing full-text row for duplicate detection"));
            }
        }
    }
    Ok(paths)
}

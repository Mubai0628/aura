use super::{pipeline::maintenance_search, verify::read_document};
use crate::{MemoryError, MemoryRead, MemoryResult, MemoryStatus, Vault};
use aura_domain_common::{MemoryId, SessionId, WorkspacePath};

pub struct MaintenanceCandidate {
    pub id: MemoryId,
    pub path: String,
    pub hash: String,
    pub status: MemoryStatus,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct MaintenanceNoteSnapshot {
    pub id: MemoryId,
    pub path: String,
    pub hash: String,
    pub status: MemoryStatus,
    pub title: String,
    pub category: String,
    pub tags: Vec<String>,
    pub importance: u8,
    pub body: String,
}

#[derive(Clone, Debug)]
pub struct MaintenanceCatalogEntry {
    pub id: MemoryId,
    pub path: String,
    pub hash: String,
    pub title: String,
    pub category: String,
    pub tags: Vec<String>,
    pub importance: u8,
    pub source_sessions: Vec<SessionId>,
}

#[derive(Clone, Debug)]
pub struct MaintenanceHitRef {
    pub id: MemoryId,
    pub path: String,
    pub category: String,
}

#[derive(Clone, Debug)]
pub struct ActivePreferenceRule {
    pub id: MemoryId,
    pub scope: crate::MemoryScope,
    pub path: String,
    pub hash: String,
    pub title: String,
    pub category: String,
    pub importance: u8,
    pub rule: String,
}

fn format_preference_rule(title: &str, body: &str) -> String {
    let mut parts = Vec::new();
    for line in body.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with("# ") {
            continue;
        }
        let cleaned =
            trimmed.strip_prefix("- ").or_else(|| trimmed.strip_prefix("* ")).unwrap_or(trimmed);
        if !cleaned.is_empty() {
            parts.push(cleaned);
        }
        if parts.len() >= 2 {
            break;
        }
    }
    let joined = if parts.is_empty() { title.to_owned() } else { parts.join("；") };
    let mut chars = joined.chars();
    let head: String = chars.by_ref().take(160).collect();
    if chars.next().is_some() { format!("{head}…") } else { head }
}

fn editable_maintenance_path(path: &WorkspacePath, category: &str) -> bool {
    let lower = path.as_str().to_ascii_lowercase();
    crate::writer::writable_note_path(path)
        && !lower.starts_with("events/")
        && !category.eq_ignore_ascii_case("events")
}

fn snapshot_from_read(read: MemoryRead) -> Option<MaintenanceNoteSnapshot> {
    if !editable_maintenance_path(&read.path, &read.note.metadata.category) {
        return None;
    }
    let title = read.note.title();
    Some(MaintenanceNoteSnapshot {
        id: read.note.metadata.id,
        path: read.path.as_str().to_owned(),
        hash: read.hash,
        status: read.note.metadata.status,
        title,
        category: read.note.metadata.category,
        tags: read.note.metadata.tags,
        importance: read.note.metadata.importance,
        body: read.note.body,
    })
}

impl Vault {
    pub fn maintenance_candidates(&self, query: &str) -> MemoryResult<Vec<MaintenanceCandidate>> {
        Ok(maintenance_search(self, query)?
            .hits
            .into_iter()
            .map(|hit| MaintenanceCandidate {
                id: hit.metadata.id,
                path: hit.path,
                hash: hit.hash,
                status: hit.metadata.status,
                body: hit.excerpt,
            })
            .collect())
    }

    /// Hybrid lexical + semantic maintenance search returning full verified note snapshots.
    /// Rolling event logs and non-editable paths are excluded.
    pub fn maintenance_candidates_rich(
        &self,
        query: &str,
        limit: u32,
    ) -> MemoryResult<Vec<MaintenanceNoteSnapshot>> {
        let hits = super::pipeline::maintenance_search_limited(self, query, limit)?.hits;
        let mut results = Vec::with_capacity(hits.len());
        for hit in hits {
            if hit.metadata.status != MemoryStatus::Active {
                continue;
            }
            if let Ok(path) = WorkspacePath::parse(&hit.path)
                && !editable_maintenance_path(&path, &hit.metadata.category)
            {
                continue;
            }
            if let Ok(read) = self.read_id(hit.metadata.id)
                && let Some(snapshot) = snapshot_from_read(read)
            {
                results.push(snapshot);
            }
        }
        Ok(results)
    }

    /// Hybrid lexical + semantic maintenance search returning only active editable note references
    /// without reading full bodies from disk, so callers can deduplicate before reading.
    pub fn maintenance_candidate_ids(
        &self,
        query: &str,
        limit: u32,
    ) -> MemoryResult<Vec<MaintenanceHitRef>> {
        let hits = super::pipeline::maintenance_search_limited(self, query, limit)?.hits;
        let mut out = Vec::with_capacity(hits.len());
        for hit in hits {
            if hit.metadata.status != MemoryStatus::Active {
                continue;
            }
            if let Ok(path) = WorkspacePath::parse(&hit.path)
                && !editable_maintenance_path(&path, &hit.metadata.category)
            {
                continue;
            }
            out.push(MaintenanceHitRef {
                id: hit.metadata.id,
                path: hit.path,
                category: hit.metadata.category,
            });
        }
        Ok(out)
    }

    /// Loads up to `limit` highest-priority active non-standing conventions/decisions
    /// using the partial index and reading only those selected files from disk.
    pub fn high_priority_preferences(
        &self,
        limit: usize,
    ) -> MemoryResult<Vec<ActivePreferenceRule>> {
        if limit == 0 {
            return Ok(Vec::new());
        }
        let rows = {
            self.require_available()?;
            let reader = super::connection::RecallReader::open(self)?;
            reader.high_priority_preferences(limit.saturating_mul(2).min(16))?
        };
        let scope = self.scope().scope();
        let mut out = Vec::with_capacity(limit);
        for row in rows {
            if out.len() >= limit {
                break;
            }
            let Ok(id) = row.memory_id.parse::<MemoryId>() else { continue };
            let Ok(path) = WorkspacePath::parse(&row.relative_path) else { continue };
            if !editable_maintenance_path(&path, &row.category) {
                continue;
            }
            let Ok(Some((hash, note))) = super::verify::read_current_document(self, &path, None)
            else {
                continue;
            };
            if note.metadata.id != id
                || note.metadata.status != MemoryStatus::Active
                || note.metadata.always_applies()
                || note.metadata.importance < 4
            {
                continue;
            }
            let title = note.title();
            let rule = format_preference_rule(&title, &note.body);
            if aura_secret_scanner::detect_text(&title).is_some()
                || aura_secret_scanner::detect_text(&rule).is_some()
            {
                continue;
            }
            out.push(ActivePreferenceRule {
                id,
                scope,
                path: path.as_str().to_owned(),
                hash,
                title,
                category: note.metadata.category,
                importance: note.metadata.importance,
                rule,
            });
        }
        Ok(out)
    }

    /// Reads one verified editable note snapshot by ID for maintenance read/patch tools.
    pub fn maintenance_read_snapshot(&self, id: MemoryId) -> MemoryResult<MaintenanceNoteSnapshot> {
        let read = self.read_id(id)?;
        snapshot_from_read(read)
            .ok_or(MemoryError::Invalid("maintenance target is not an editable note"))
    }

    /// Lists active editable note metadata ordered by most recent update.
    pub fn maintenance_catalog(&self, limit: usize) -> MemoryResult<Vec<MaintenanceCatalogEntry>> {
        let state = self.lock();
        self.require_available()?;
        let rows = state.index.active_catalog(limit)?;
        let mut out = Vec::with_capacity(rows.len());
        for row in rows {
            let Ok(id) = row.memory_id.parse::<MemoryId>() else { continue };
            let Ok(path) = WorkspacePath::parse(&row.relative_path) else { continue };
            if !editable_maintenance_path(&path, &row.category) {
                continue;
            }
            let source_sessions = row
                .source_sessions
                .into_iter()
                .filter_map(|s| s.parse::<SessionId>().ok())
                .collect();
            out.push(MaintenanceCatalogEntry {
                id,
                path: row.relative_path,
                hash: row.content_hash,
                title: row.title,
                category: row.category,
                tags: row.tags,
                importance: row.importance,
                source_sessions,
            });
        }
        Ok(out)
    }

    pub(crate) fn contains_active_body(&self, body_hash: &str) -> MemoryResult<bool> {
        let candidates = self.lock().index.active_body_paths(body_hash)?;
        for path in candidates {
            if let Some(note) = read_document(self, &path, None, false)?
                && aura_persistence_v2::memory::body_hash(&note.body) == body_hash
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

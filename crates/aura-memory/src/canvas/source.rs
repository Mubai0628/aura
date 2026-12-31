use crate::{
    MemoryError, MemoryResult, MemoryStatus, Vault, VaultScope, semantic::CanvasVectorSnapshot,
};
use aura_fs_tools::vault::VaultReadBatch;
use aura_memory_canvas_core::{Explicit, ExplicitKind, Note, NoteKey, Scope};
use aura_persistence_v2::memory::{CanvasChanges, CanvasSourceRow};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

pub(super) struct Source {
    pub vault: Arc<Vault>,
    pub vectors: CanvasVectorSnapshot,
}

pub(super) struct Record {
    pub note: Note,
    pub title: String,
    pub canonical_title: String,
    pub path: String,
    pub category: String,
    pub status: MemoryStatus,
    pub standing: bool,
    pub updated_at: Option<aura_domain_common::UtcTimestamp>,
    pub search: String,
    pub wiki_targets: BTreeSet<String>,
    pub tags: Vec<crate::GraphTag>,
}

impl Source {
    pub fn visible(&self) -> MemoryResult<u64> {
        let state = self.vault.try_recall_lock()?;
        if state.recovery_required || state.index.readiness()? != "ready" {
            return Err(MemoryError::RecoveryRequired);
        }
        Ok(state.index.canvas_revision())
    }

    pub fn scope(&self) -> Scope {
        match self.vault.scope() {
            VaultScope::Global => Scope::Global,
            VaultScope::Project { workspace_id } => Scope::Project(workspace_id.to_string()),
        }
    }

    pub fn key(&self, id: String) -> NoteKey {
        NoteKey { scope: self.scope(), vault: self.vault.identity().to_owned(), id }
    }

    pub fn paths(&self, from: u64) -> MemoryResult<CanvasChanges> {
        Ok(self.vault.try_recall_lock()?.index.canvas_changes_since(from))
    }

    pub fn single(
        &self,
        path: &str,
        other: Option<&Self>,
        files: &mut VaultReadBatch<'_>,
    ) -> MemoryResult<Option<Record>> {
        let row = self.vault.try_recall_lock()?.index.canvas_source(path)?;
        row.map(|row| self.project(row, other, files)).transpose().map(Option::flatten)
    }

    pub fn page(&self, after: &str, budget: usize) -> MemoryResult<Vec<CanvasSourceRow>> {
        Ok(self.vault.try_recall_lock()?.index.canvas_page_limited(after, budget)?)
    }

    pub fn changes(&self, from: u64, budget: usize) -> MemoryResult<CanvasChanges> {
        Ok(self.vault.try_recall_lock()?.index.canvas_changes_limited(from, budget))
    }

    pub fn metadata_only_changes(
        &self,
        from: u64,
        budget: usize,
    ) -> MemoryResult<Option<(BTreeSet<String>, u64)>> {
        Ok(self.vault.try_recall_lock()?.index.canvas_metadata_only_changes(from, budget))
    }

    pub fn row_only(&self, path: &str) -> MemoryResult<Option<CanvasSourceRow>> {
        Ok(self.vault.try_recall_lock()?.index.canvas_source(path)?)
    }

    pub fn tags_for_row(
        &self,
        row: &CanvasSourceRow,
    ) -> MemoryResult<(BTreeSet<String>, Vec<crate::GraphTag>)> {
        let user_tags = self.vault.tag_sources.user(row.metadata.id)?;
        let note_tags =
            row.metadata.tags.iter().filter(|tag| user_tags.contains(*tag)).cloned().collect();
        let display_tags = row
            .metadata
            .tags
            .iter()
            .filter(|tag| aura_secret_scanner::detect_text(tag).is_none())
            .map(|tag| {
                let user = user_tags.contains(tag);
                let origin = if user { "user" } else { "legacy" };
                crate::GraphTag {
                    id: format!("{origin}:{tag}"),
                    label: tag.clone(),
                    source: if user {
                        crate::GraphTagSource::User
                    } else {
                        crate::GraphTagSource::LegacyUnknown
                    },
                    epoch: None,
                }
            })
            .collect();
        Ok((note_tags, display_tags))
    }

    pub fn vault_digest(&self, write: &mut impl FnMut(&[u8])) -> MemoryResult<()> {
        {
            let state = self.vault.try_recall_lock()?;
            state.index.canvas_vault_digest(&mut *write)?;
        }
        self.vault.tag_sources.feed_digest(write)?;
        self.vectors.feed_digest(write);
        Ok(())
    }

    pub fn fast_records(
        &self,
        title_overrides: &BTreeMap<String, String>,
        incompatible_vectors: &BTreeSet<String>,
    ) -> MemoryResult<BTreeMap<String, Record>> {
        let rows = self.vault.try_recall_lock()?.index.canvas_all_rows()?;
        let mut records = BTreeMap::new();
        for row in rows {
            if aura_secret_scanner::detect_text(&row.title).is_some()
                || aura_secret_scanner::detect_text(&row.path).is_some()
            {
                continue;
            }
            let active =
                matches!(row.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted);
            let mut note =
                Note::new(self.key(row.metadata.id.to_string()), row.content_hash.clone(), active);
            note.vector = self.vectors.lightweight_evidence(
                &row.path,
                &row.content_hash,
                incompatible_vectors.contains(&row.path),
            );
            let title =
                title_overrides.get(&row.path).cloned().unwrap_or_else(|| row.title.clone());
            let search = format!(
                "{} {title} {} {}",
                row.title,
                row.path,
                if aura_secret_scanner::detect_text(&row.excerpt).is_some() {
                    ""
                } else {
                    &row.excerpt
                }
            )
            .to_lowercase();
            note.sources =
                row.metadata.source_sessions.iter().take(16).map(ToString::to_string).collect();
            note.day =
                row.times.created_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
            note.modified_day =
                row.times.updated_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
            let (note_tags, tags) = self.tags_for_row(&row)?;
            note.tags = note_tags;
            let path = row.path.clone();
            records.insert(
                path,
                Record {
                    note,
                    title,
                    canonical_title: row.title,
                    path: row.path,
                    category: row.metadata.category.chars().take(100).collect(),
                    status: row.metadata.status,
                    standing: row.standing,
                    updated_at: row.times.updated_at,
                    search,
                    wiki_targets: BTreeSet::new(),
                    tags,
                },
            );
        }
        Ok(records)
    }

    pub fn project(
        &self,
        row: CanvasSourceRow,
        other: Option<&Self>,
        files: &mut VaultReadBatch<'_>,
    ) -> MemoryResult<Option<Record>> {
        // A watcher may be between disk and its index update. Never accept evidence from a stale row.
        let indexed = self.vault.try_recall_lock()?.index.indexed_revision(&row.path)?;
        if !indexed.as_ref().is_some_and(|revision| revision.hash == row.content_hash) {
            return Ok(None);
        }
        let Some(document) = crate::recall::read_document_with(
            &self.vault,
            &row.path,
            Some(&row.content_hash),
            true,
            |path| files.read(path),
        )?
        else {
            return Ok(None);
        };
        let body = &document.body;
        let active = matches!(row.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted);
        let mut note =
            Note::new(self.key(row.metadata.id.to_string()), row.content_hash.clone(), active);
        if aura_secret_scanner::detect_text(&row.title).is_some()
            || aura_secret_scanner::detect_text(&row.path).is_some()
        {
            return Ok(None);
        }
        note.vector = self.vectors.evidence(&row.path, &row.content_hash, body);
        let title = if aura_secret_scanner::detect_text(body).is_none() {
            note.extract(&row.title, body);
            crate::display::from_safe_body(&document, &row.title)
        } else {
            row.title.clone()
        };
        let search = format!(
            "{} {title} {} {}",
            row.title,
            row.path,
            if aura_secret_scanner::detect_text(&row.excerpt).is_some() {
                ""
            } else {
                &row.excerpt
            }
        )
        .to_lowercase();
        note.sources =
            row.metadata.source_sessions.iter().take(16).map(ToString::to_string).collect();
        note.day = row.times.created_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
        note.modified_day =
            row.times.updated_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
        let (explicit, wiki_targets) = self.links(&row, other)?;
        note.explicit = explicit;
        let (note_tags, tags) = self.tags_for_row(&row)?;
        note.tags = note_tags;
        Ok(Some(Record {
            note,
            title,
            canonical_title: row.title,
            path: row.path,
            category: row.metadata.category.chars().take(100).collect(),
            status: row.metadata.status,
            standing: row.standing,
            updated_at: row.times.updated_at,
            search,
            wiki_targets,
            tags,
        }))
    }

    fn links(
        &self,
        row: &CanvasSourceRow,
        other: Option<&Self>,
    ) -> MemoryResult<(Vec<Explicit>, BTreeSet<String>)> {
        let state = self.vault.try_recall_lock()?;
        let mut links = Vec::new();
        let mut wiki_targets = BTreeSet::new();
        for (kind, name) in &row.links {
            let kind = match kind.as_str() {
                "related" => ExplicitKind::Related,
                "conflicts" => ExplicitKind::Conflicts,
                "supersedes" => ExplicitKind::Supersedes,
                "wikilink" => ExplicitKind::Wikilink,
                _ => continue,
            };
            if kind == ExplicitKind::Wikilink {
                use super::manual::WikiTarget;
                let Some((location, path)) = super::manual::wiki_target(name) else { continue };
                let resolved = match location {
                    WikiTarget::Here => Some(self),
                    WikiTarget::Global if self.scope() != Scope::Global => {
                        other.filter(|v| v.scope() == Scope::Global)
                    }
                    WikiTarget::Project(workspace) if self.scope() == Scope::Global => other
                        .filter(|v| {
                            v.vault.scope() == (VaultScope::Project { workspace_id: workspace })
                        }),
                    _ => None,
                };
                if let Some(resolved) = resolved {
                    let path = path.as_str();
                    let alternate = format!("{path}.md");
                    wiki_targets.extend([path.to_owned(), alternate.clone()]);
                    let cross;
                    let target_index = if std::ptr::eq(self, resolved) {
                        &state.index
                    } else {
                        cross = resolved.vault.try_recall_lock()?;
                        &cross.index
                    };
                    if let Some(id) = target_index
                        .canvas_path_id(path)?
                        .or(target_index.canvas_path_id(&alternate)?)
                    {
                        links.push(Explicit { kind, target: resolved.key(id) });
                    }
                }
                continue;
            }
            let target = if let Some(other) = other
                && state.index.path_for_id(name)?.is_none()
                && other.vault.try_recall_lock()?.index.path_for_id(name)?.is_some()
            {
                other.key(name.clone())
            } else {
                self.key(name.clone())
            };
            links.push(Explicit { kind, target });
        }
        Ok((links, wiki_targets))
    }
}

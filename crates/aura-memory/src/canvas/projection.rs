use super::{
    persistence,
    source::{Record, Source},
    wiki::WikiReferences,
};
use crate::{MemoryError, MemoryResult};
use aura_domain_common::ContentHash;
use aura_memory_canvas_core::{Edge, Policy, Projection};
use aura_persistence_v2::memory::CanvasChanges;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::PathBuf,
};

const DERIVED_VERSION: u16 = 2;

#[derive(Default)]
struct Mirror {
    revision: u64,
    vector_revision: u64,
    scan: Option<String>,
    seen: BTreeSet<String>,
    records: BTreeMap<String, Record>,
    wiki: WikiReferences,
    synced: bool,
}

pub(super) struct StoredProjection {
    pub graph: Projection,
    pub labels: super::labels::Labels,
    pub revision: u64,
    left: Mirror,
    right: Mirror,
    disk: PathBuf,
    fingerprint: String,
    disk_dirty: bool,
    loaded: bool,
}

#[derive(Serialize, Deserialize)]
struct Cached {
    version: u16,
    fingerprint: String,
    edges: Vec<Edge>,
}

impl StoredProjection {
    pub fn new(
        left: &Source,
        right: Option<&Source>,
        options: aura_config::NativeAssociationSettings,
    ) -> Self {
        let owner = right.unwrap_or(left);
        let topic = left.vectors.topic.clone().or_else(|| owner.vectors.topic.clone());
        let policy = Policy { topic, ordinary_rare_words: options.ordinary_rare_words };
        let fingerprint = Self::fingerprint(left, right, &policy);
        Self {
            graph: Projection::profiled(owner.scope(), policy, fingerprint.clone()),
            fingerprint,
            labels: super::labels::Labels::default(),
            disk: owner.vault.cache.with_extension("canvas-v2.json"),
            left: Mirror::default(),
            right: Mirror::default(),
            disk_dirty: false,
            loaded: false,
            revision: 0,
        }
    }

    fn fingerprint(left: &Source, right: Option<&Source>, policy: &Policy) -> String {
        let encoded = serde_json::to_vec(&(
            DERIVED_VERSION,
            aura_memory_association_core::FrozenConfig::embedded().version,
            left.vault.identity(),
            right.map(|r| r.vault.identity()),
            policy,
        ))
        .expect("canvas policy is serializable");
        ContentHash::sha256(&encoded).to_string()
    }

    pub fn matches(
        &self,
        left: &Source,
        right: Option<&Source>,
        options: aura_config::NativeAssociationSettings,
    ) -> bool {
        let policy = Policy {
            topic: left
                .vectors
                .topic
                .clone()
                .or_else(|| right.and_then(|r| r.vectors.topic.clone())),
            ordinary_rare_words: options.ordinary_rare_words,
        };
        Self::fingerprint(left, right, &policy) == self.fingerprint
    }

    pub fn records<'a>(
        &'a self,
        left: &Source,
        right: Option<&Source>,
    ) -> (impl Iterator<Item = &'a Record> + use<'a>, Freshness) {
        let (left_records, left_state) = self.left.visible_records(left);
        let (right_records, right_state) = match right {
            Some(right) => {
                let (records, state) = self.right.visible_records(right);
                (Some(records), state)
            }
            None => (None, Freshness::default()),
        };
        (
            left_records.chain(right_records.into_iter().flatten()),
            Freshness {
                waiting: left_state.waiting || right_state.waiting,
                busy: left_state.busy || right_state.busy,
            },
        )
    }

    pub fn pending(&self) -> bool {
        !self.left.synced
            || self.left.scan.is_some()
            || self.right.scan.is_some()
            || self.left.wiki.pending()
            || self.right.wiki.pending()
            || self.graph.pending()
            || self.labels.pending()
    }

    pub fn advance(
        &mut self,
        left: &Source,
        right: Option<&Source>,
        auto_tags: bool,
    ) -> MemoryResult<bool> {
        let left_changed = self.left.apply(left, right, &mut self.graph)?;
        let right_changed = match right {
            Some(right) => self.right.apply(right, Some(left), &mut self.graph)?,
            None => false,
        };
        if !self.loaded && self.left.synced && right.is_none_or(|_| self.right.synced) {
            self.loaded = true;
            if let Some(cached) = persistence::load::<Cached>(&self.disk)
                && cached.version == DERIVED_VERSION
                && cached.fingerprint == self.fingerprint
            {
                self.graph.restore_edges(cached.edges);
            }
        }
        let batch = self.graph.advance();
        let owner = if right.is_some() { &self.right } else { &self.left };
        let label_change = (owner.synced || !auto_tags)
            && self.labels.advance(
                auto_tags,
                self.graph.topic_policy(),
                (owner.revision, owner.vector_revision),
                &owner.records,
            );
        if left_changed || right_changed || batch.owners != 0 || label_change {
            self.revision += 1;
            self.disk_dirty = true;
        }
        let pending = self.pending() || right.is_some_and(|_| !self.right.synced);
        if !pending && self.disk_dirty {
            persistence::save(
                &self.disk,
                &Cached {
                    version: DERIVED_VERSION,
                    fingerprint: self.fingerprint.clone(),
                    edges: self.graph.cached_edges(),
                },
            )?;
            self.disk_dirty = false;
        }
        Ok(pending)
    }
}

/// Whether a view's records are current. A busy Vault proves nothing about its changes, so
/// none of its records are used; a reader that only redraws can keep what it already showed.
#[derive(Clone, Copy, Debug, Default)]
pub struct Freshness {
    pub waiting: bool,
    pub busy: bool,
}

impl Mirror {
    fn visible_records<'a>(
        &'a self,
        source: &Source,
    ) -> (impl Iterator<Item = &'a Record> + use<'a>, Freshness) {
        let latest = source.visible();
        let busy = matches!(latest, Err(MemoryError::ReadBusy));
        let latest = latest.ok();
        let same_vectors = self.vector_revision == source.vectors.revision;
        let waiting = latest != Some(self.revision) || !same_vectors;
        let excluded = if !waiting {
            Some(BTreeSet::new())
        } else if self.synced
            && same_vectors
            && let Ok(CanvasChanges::Paths { paths, through }) = source.paths(self.revision)
            && Some(through) == latest
        {
            // A complete journal page proves which existing paths can still be used.
            Some(paths)
        } else {
            None
        };
        let records = self
            .records
            .iter()
            .filter(move |(path, _)| {
                excluded.as_ref().is_some_and(|paths| !paths.contains(*path))
                    && (self.synced || self.seen.contains(*path))
            })
            .map(|(_, record)| record);
        (records, Freshness { waiting, busy })
    }
    fn apply(
        &mut self,
        source: &Source,
        other: Option<&Source>,
        graph: &mut Projection,
    ) -> MemoryResult<bool> {
        let revision = source.visible()?;
        let vector_revision = source.vectors.revision;
        if (!self.synced && self.scan.is_none())
            || self.vector_revision != vector_revision
            || (self.revision != revision && self.scan.is_some())
        {
            self.restart(revision, vector_revision);
        }
        if let Some(after) = &self.scan {
            let rows = source.page(after)?;
            if rows.is_empty() {
                let removed = self
                    .records
                    .keys()
                    .filter(|path| !self.seen.contains(*path))
                    .take(64)
                    .cloned()
                    .collect::<Vec<_>>();
                for path in &removed {
                    self.upsert(path, None, graph);
                }
                if removed.is_empty() {
                    self.scan = None;
                    self.synced = true;
                    self.seen.clear();
                }
            } else {
                let next = rows.last().map(|row| row.path.clone());
                for row in rows {
                    let path = row.path.clone();
                    self.seen.insert(path.clone());
                    self.upsert(&path, source.project(row, other)?, graph);
                }
                self.scan = next;
            }
            return Ok(true);
        }
        let changed = self.revision != revision;
        if changed {
            match source.paths(self.revision)? {
                CanvasChanges::Rebuild => self.restart(revision, vector_revision),
                CanvasChanges::Paths { paths, through } => {
                    if through > revision {
                        return Err(MemoryError::ReadBusy);
                    }
                    for path in paths {
                        self.wiki.invalidate(&path);
                        self.upsert(&path, source.single(&path, other)?, graph);
                    }
                    self.revision = through;
                }
            }
        }
        if let Some((target, paths)) = self.wiki.page() {
            for path in &paths {
                self.upsert(path, source.single(path, other)?, graph);
            }
            self.wiki.complete(target, &paths);
            return Ok(true);
        }
        Ok(changed)
    }

    fn restart(&mut self, revision: u64, vector_revision: u64) {
        self.revision = revision;
        self.vector_revision = vector_revision;
        self.scan = Some(String::new());
        self.synced = false;
        self.seen.clear();
        self.wiki.clear_pending();
    }

    fn upsert(&mut self, path: &str, next: Option<Record>, graph: &mut Projection) {
        let previous = self.records.remove(path);
        let empty = BTreeSet::new();
        self.wiki.update(
            path,
            previous.as_ref().map_or(&empty, |record| &record.wiki_targets),
            next.as_ref().map_or(&empty, |record| &record.wiki_targets),
        );
        if let Some(old) = previous
            && next.as_ref().is_none_or(|new| new.note.key != old.note.key)
        {
            graph.remove(&old.note.key);
        }
        if let Some(record) = next {
            graph.upsert(record.note.clone());
            self.records.insert(path.to_owned(), record);
        }
    }
}

use super::{
    persistence,
    snapshot::{
        Cached, DERIVED_VERSION, collect_incompatible_vectors, collect_title_overrides,
        vault_state_digest,
    },
    source::{Record, Source},
    wiki::WikiReferences,
};
use crate::{MemoryError, MemoryResult};
use aura_domain_common::ContentHash;
use aura_memory_canvas_core::{Policy, Projection};
use aura_persistence_v2::memory::CanvasChanges;
use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    path::PathBuf,
};

#[derive(Default)]
struct Mirror {
    revision: u64,
    vector_revision: u64,
    scan: Option<String>,
    seen: BTreeSet<String>,
    records: BTreeMap<String, Record>,
    wiki: WikiReferences,
    vector_queue: VecDeque<String>,
    vector_queued: BTreeSet<String>,
    synced: bool,
    backlog: bool,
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
    restore_checked: bool,
    fast_restore_attempted: bool,
    hydrated: bool,
    auto_tags: bool,
    was_vectors_waiting: bool,
    rebuilding: Option<Box<StoredProjection>>,
}

fn graph_corpus_hash(graph: &Projection) -> String {
    let mut hasher = blake3::Hasher::new();
    graph.feed_corpus_hash(|bytes| {
        hasher.update(bytes);
    });
    hasher.finalize().to_hex().to_string()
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
            restore_checked: false,
            fast_restore_attempted: false,
            hydrated: true,
            auto_tags: options.auto_tags,
            was_vectors_waiting: false,
            rebuilding: None,
            revision: 0,
        }
    }

    fn new_hydrated(
        left: &Source,
        right: Option<&Source>,
        options: aura_config::NativeAssociationSettings,
        disk: PathBuf,
        fingerprint: String,
    ) -> Self {
        let owner = right.unwrap_or(left);
        let topic = left.vectors.topic.clone().or_else(|| owner.vectors.topic.clone());
        let policy = Policy { topic, ordinary_rare_words: options.ordinary_rare_words };
        Self {
            graph: Projection::profiled(owner.scope(), policy, fingerprint.clone()),
            fingerprint,
            labels: super::labels::Labels::default(),
            disk,
            left: Mirror::default(),
            right: Mirror::default(),
            disk_dirty: true,
            restore_checked: false,
            fast_restore_attempted: true,
            hydrated: true,
            auto_tags: options.auto_tags,
            was_vectors_waiting: false,
            rebuilding: None,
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
            || self.left.backlog
            || self.right.backlog
            || self.left.scan.is_some()
            || self.right.scan.is_some()
            || self.left.wiki.pending()
            || self.right.wiki.pending()
            || !self.left.vector_queue.is_empty()
            || !self.right.vector_queue.is_empty()
            || self.rebuilding.is_some()
            || self.graph.pending()
            || self.labels.pending()
    }

    pub fn is_node_pending(&self, key: &aura_memory_canvas_core::NoteKey) -> bool {
        if !self.left.synced
            || (key.scope != aura_memory_canvas_core::Scope::Global && !self.right.synced)
        {
            return true;
        }
        if self.left.has_pending_vector(key) || self.right.has_pending_vector(key) {
            return true;
        }
        self.graph.is_node_pending(key)
    }

    fn try_fast_restore(
        &mut self,
        left: &Source,
        right: Option<&Source>,
        auto_tags: bool,
    ) -> MemoryResult<bool> {
        let left_rev = left.visible()?;
        let right_rev = right.map(Source::visible).transpose()?;
        let Some(cached) = persistence::load::<Cached>(&self.disk) else {
            return Ok(false);
        };
        if cached.version != DERIVED_VERSION || cached.fingerprint != self.fingerprint {
            return Ok(false);
        }
        let expected_digest = vault_state_digest(&self.fingerprint, auto_tags, left, right)?;
        if cached.vault_digest.as_deref() != Some(expected_digest.as_str()) {
            return Ok(false);
        }
        let (Some(owners), Some(cached_labels)) = (cached.owners, cached.labels) else {
            return Ok(false);
        };
        let expected_space =
            self.graph.topic_policy().filter(|_| auto_tags).map(|p| p.space.as_str());
        if cached_labels.auto_tags != auto_tags || cached_labels.space.as_deref() != expected_space
        {
            return Ok(false);
        }
        let left_incompatible: BTreeSet<String> =
            cached.left_incompatible_vectors.into_iter().collect();
        let right_incompatible: BTreeSet<String> =
            cached.right_incompatible_vectors.into_iter().collect();
        let left_records = left.fast_records(&cached.left_title_overrides, &left_incompatible)?;
        let right_records = match right {
            Some(right) => {
                right.fast_records(&cached.right_title_overrides, &right_incompatible)?
            }
            None => BTreeMap::new(),
        };
        if left.visible()? != left_rev || right.map(Source::visible).transpose()? != right_rev {
            return Ok(false);
        }
        let light_notes = left_records
            .values()
            .chain(right_records.values())
            .map(|record| record.note.clone())
            .collect();
        if !self.graph.restore_lightweight_settled(light_notes, &cached.edges, &owners) {
            return Ok(false);
        }
        let owner_pair = match right {
            Some(right) => (right_rev.expect("right revision"), right.vectors.revision),
            None => (left_rev, left.vectors.revision),
        };
        if !self.labels.restore_settled_trusted(
            auto_tags,
            self.graph.topic_policy(),
            owner_pair,
            cached_labels,
        ) {
            return Ok(false);
        }
        self.left.revision = left_rev;
        self.left.vector_revision = left.vectors.revision;
        self.left.scan = None;
        self.left.seen.clear();
        self.left.records = left_records;
        self.left.wiki.clear_pending();
        self.left.synced = true;
        self.left.backlog = false;
        if let Some(right) = right {
            self.right.revision = right_rev.expect("right revision");
            self.right.vector_revision = right.vectors.revision;
            self.right.scan = None;
            self.right.seen.clear();
            self.right.records = right_records;
            self.right.wiki.clear_pending();
            self.right.synced = true;
            self.right.backlog = false;
        }
        self.hydrated = false;
        self.restore_checked = true;
        self.fast_restore_attempted = true;
        self.auto_tags = auto_tags;
        self.disk_dirty = false;
        self.revision += 1;
        Ok(true)
    }

    /// Returns `(more, fast_or_idle)` where `fast_or_idle` means no disk note scan was needed.
    pub fn advance(
        &mut self,
        left: &Source,
        right: Option<&Source>,
        options: aura_config::NativeAssociationSettings,
        budget: usize,
    ) -> MemoryResult<(bool, bool)> {
        let auto_tags = options.auto_tags;
        let vectors_waiting =
            left.vectors.is_waiting() || right.is_some_and(|r| r.vectors.is_waiting());
        if self.was_vectors_waiting && !vectors_waiting {
            self.restore_checked = false;
            self.fast_restore_attempted = false;
        }
        self.was_vectors_waiting = vectors_waiting;
        if self.left.vector_revision != left.vectors.revision
            || right.is_some_and(|r| self.right.vector_revision != r.vectors.revision)
        {
            self.restore_checked = false;
            self.fast_restore_attempted = false;
        }
        if !self.left.synced
            && self.left.scan.is_none()
            && !self.fast_restore_attempted
            && !vectors_waiting
        {
            let restored = self.try_fast_restore(left, right, auto_tags)?;
            self.fast_restore_attempted = true;
            if restored {
                return Ok((false, true));
            }
        }
        if let Some(outcome) =
            self.try_apply_metadata_only(left, right, auto_tags, vectors_waiting, budget)?
        {
            return Ok(outcome);
        }
        if !self.hydrated {
            let left_rev = left.visible()?;
            let right_rev = right.map(Source::visible).transpose()?;
            let unchanged = left_rev == self.left.revision
                && left.vectors.revision == self.left.vector_revision
                && right.is_none_or(|r| {
                    right_rev == Some(self.right.revision)
                        && r.vectors.revision == self.right.vector_revision
                })
                && self.auto_tags == auto_tags;
            if unchanged && self.rebuilding.is_none() {
                return Ok((false, true));
            }
            if self.rebuilding.as_ref().is_none_or(|staging| !staging.matches(left, right, options))
            {
                self.rebuilding = Some(Box::new(StoredProjection::new_hydrated(
                    left,
                    right,
                    options,
                    self.disk.clone(),
                    self.fingerprint.clone(),
                )));
            }
            let staging = self.rebuilding.as_mut().expect("staging projection initialized");
            staging.advance(left, right, options, budget)?;
            if staging.left.synced && right.is_none_or(|_| staging.right.synced) {
                let prev_rev = self.revision;
                let mut ready = self.rebuilding.take().expect("staging projection ready");
                ready.revision = prev_rev.max(ready.revision) + 1;
                *self = *ready;
                return Ok((self.pending(), false));
            }
            return Ok((true, false));
        }
        let left_changed = self.left.apply(left, right, &mut self.graph, budget)?;
        let right_changed = match right {
            Some(right) => self.right.apply(right, Some(left), &mut self.graph, budget)?,
            None => false,
        };
        if !self.left.synced || right.is_some_and(|_| !self.right.synced) {
            self.restore_checked = false;
        }
        let was_checked = self.restore_checked;
        let mut restored_clean = false;
        if !self.restore_checked && self.left.synced && right.is_none_or(|_| self.right.synced) {
            self.restore_checked = true;
            let owner = if right.is_some() { &self.right } else { &self.left };
            let current_hash = graph_corpus_hash(&self.graph);
            if let Some(cached) = persistence::load::<Cached>(&self.disk)
                && cached.version == DERIVED_VERSION
                && cached.fingerprint == self.fingerprint
            {
                let graph_ok = cached.corpus_hash.as_deref() == Some(current_hash.as_str())
                    && cached
                        .owners
                        .as_deref()
                        .is_some_and(|owners| self.graph.restore_settled(&cached.edges, owners));
                if graph_ok {
                    let labels_ok = cached.labels.is_some_and(|labels| {
                        self.labels.restore_settled(
                            auto_tags,
                            self.graph.topic_policy(),
                            (owner.revision, owner.vector_revision),
                            &owner.records,
                            labels,
                        )
                    });
                    if labels_ok {
                        restored_clean = true;
                        self.disk_dirty = false;
                        self.auto_tags = auto_tags;
                        self.revision += 1;
                    } else if !vectors_waiting {
                        self.disk_dirty = true;
                    }
                } else {
                    self.graph.restore_edges(cached.edges);
                    if !vectors_waiting {
                        self.disk_dirty = true;
                    }
                }
            } else if !vectors_waiting {
                self.disk_dirty = true;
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
        if !self.labels.pending() && (owner.synced || !auto_tags) {
            self.auto_tags = auto_tags;
        }
        if left_changed || right_changed || batch.owners != 0 || label_change {
            self.revision += 1;
            if was_checked && !restored_clean && !vectors_waiting {
                self.disk_dirty = true;
            }
        }
        let pending = self.pending() || right.is_some_and(|_| !self.right.synced);
        if !pending && self.disk_dirty && !vectors_waiting {
            self.save_cache(left, right, auto_tags)?;
        }
        let idle =
            !pending && !left_changed && !right_changed && batch.owners == 0 && !label_change;
        Ok((pending, idle))
    }

    fn save_cache(
        &mut self,
        left: &Source,
        right: Option<&Source>,
        auto_tags: bool,
    ) -> MemoryResult<()> {
        let owner = if right.is_some() { &self.right } else { &self.left };
        let corpus_hash = graph_corpus_hash(&self.graph);
        let vault_digest = vault_state_digest(&self.fingerprint, auto_tags, left, right)?;
        let labels =
            self.labels.snapshot_settled(auto_tags, self.graph.topic_policy(), &owner.records);
        persistence::save(
            &self.disk,
            &Cached {
                version: DERIVED_VERSION,
                fingerprint: self.fingerprint.clone(),
                edges: self.graph.cached_edges(),
                vault_digest: Some(vault_digest),
                corpus_hash: Some(corpus_hash),
                owners: Some(self.graph.snapshot_settled_owners()),
                labels: Some(labels),
                left_title_overrides: collect_title_overrides(&self.left.records),
                right_title_overrides: collect_title_overrides(&self.right.records),
                left_incompatible_vectors: collect_incompatible_vectors(left, &self.left.records),
                right_incompatible_vectors: right
                    .map(|r| collect_incompatible_vectors(r, &self.right.records))
                    .unwrap_or_default(),
            },
        )?;
        self.disk_dirty = false;
        self.auto_tags = auto_tags;
        Ok(())
    }

    pub(super) fn try_apply_metadata_only(
        &mut self,
        left: &Source,
        right: Option<&Source>,
        auto_tags: bool,
        vectors_waiting: bool,
        budget: usize,
    ) -> MemoryResult<Option<(bool, bool)>> {
        if self.rebuilding.is_some()
            || !self.left.synced
            || right.is_some_and(|_| !self.right.synced)
            || !self.left.vector_queue.is_empty()
            || !self.right.vector_queue.is_empty()
            || self.auto_tags != auto_tags
            || vectors_waiting
        {
            return Ok(None);
        }
        let left_rev = left.visible()?;
        let right_rev = right.map(Source::visible).transpose()?;
        let left_changed =
            left_rev != self.left.revision || left.vectors.revision != self.left.vector_revision;
        let right_changed = right.is_some_and(|r| {
            right_rev != Some(self.right.revision)
                || r.vectors.revision != self.right.vector_revision
        });
        if !left_changed && !right_changed {
            return Ok(None);
        }

        struct Patch {
            path: String,
            new_hash: String,
            new_vec_rev: Option<String>,
            standing: bool,
            updated_at: Option<aura_domain_common::UtcTimestamp>,
        }

        let plan_side = |mirror: &Mirror,
                         source: &Source,
                         rev: u64|
         -> MemoryResult<Option<(Vec<Patch>, u64, bool)>> {
            let (paths, through, backlog) = if rev != mirror.revision {
                let Some((paths, through)) =
                    source.metadata_only_changes(mirror.revision, budget)?
                else {
                    return Ok(None);
                };
                (paths, through, through < rev)
            } else {
                (BTreeSet::new(), rev, false)
            };
            if mirror.vector_revision != source.vectors.revision {
                for (path, record) in &mirror.records {
                    if paths.contains(path) {
                        continue;
                    }
                    if !source.vectors.expected_state_matches(
                        path,
                        &record.note.content_hash,
                        &record.note.vector,
                    ) {
                        return Ok(None);
                    }
                }
            }
            let mut patches = Vec::with_capacity(paths.len());
            for path in paths {
                let Some(record) = mirror.records.get(&path) else {
                    return Ok(None);
                };
                let Some(row) = source.row_only(&path)? else {
                    return Ok(None);
                };
                let day =
                    row.times.created_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
                let modified_day =
                    row.times.updated_at.map(|at| at.value().unix_timestamp().div_euclid(86_400));
                let sources: BTreeSet<String> =
                    row.metadata.source_sessions.iter().take(16).map(ToString::to_string).collect();
                let (note_tags, display_tags) = source.tags_for_row(&row)?;
                let category: String = row.metadata.category.chars().take(100).collect();
                if record.note.key.id != row.metadata.id.to_string()
                    || record.status != row.metadata.status
                    || record.canonical_title != row.title
                    || record.category != category
                    || record.note.day != day
                    || record.note.modified_day != modified_day
                    || record.note.sources != sources
                    || record.note.tags != note_tags
                    || record.tags != display_tags
                {
                    return Ok(None);
                }
                let new_vec_rev = match &record.note.vector {
                    aura_memory_canvas_core::VectorEvidence::Current { space, .. } => {
                        if !source.vectors.has_current_row(&path, &row.content_hash) {
                            return Ok(None);
                        }
                        Some(
                            ContentHash::blake3(format!("{space}:{}", row.content_hash).as_bytes())
                                .to_string(),
                        )
                    }
                    other => {
                        if !source.vectors.expected_state_matches(&path, &row.content_hash, other) {
                            return Ok(None);
                        }
                        None
                    }
                };
                patches.push(Patch {
                    path,
                    new_hash: row.content_hash,
                    new_vec_rev,
                    standing: row.standing,
                    updated_at: row.times.updated_at,
                });
            }
            Ok(Some((patches, through, backlog)))
        };

        let left_plan = if left_changed {
            let Some(plan) = plan_side(&self.left, left, left_rev)? else {
                return Ok(None);
            };
            Some(plan)
        } else {
            None
        };
        let right_plan = if let Some(right) = right
            && right_changed
        {
            let Some(plan) = plan_side(&self.right, right, right_rev.expect("right revision"))?
            else {
                return Ok(None);
            };
            Some(plan)
        } else {
            None
        };

        let apply_plan =
            |mirror: &mut Mirror,
             graph: &mut Projection,
             labels: &mut super::labels::Labels,
             vector_rev: u64,
             (patches, through, backlog): (Vec<Patch>, u64, bool)| {
                for patch in patches {
                    if let Some(record) = mirror.records.get_mut(&patch.path) {
                        record.standing = patch.standing;
                        record.updated_at = patch.updated_at;
                        record.note.content_hash = patch.new_hash.clone();
                        if let (
                            Some(rev),
                            aura_memory_canvas_core::VectorEvidence::Current { revision, .. },
                        ) = (patch.new_vec_rev.as_deref(), &mut record.note.vector)
                        {
                            *revision = rev.to_owned();
                        }
                        graph.rehash_metadata_only(
                            &record.note.key,
                            patch.new_hash.clone(),
                            patch.new_vec_rev.as_deref(),
                        );
                        labels.rehash_key(&record.note.key, &patch.new_hash);
                    }
                }
                mirror.revision = through;
                mirror.vector_revision = vector_rev;
                mirror.backlog = backlog;
            };

        if let Some(plan) = left_plan {
            apply_plan(
                &mut self.left,
                &mut self.graph,
                &mut self.labels,
                left.vectors.revision,
                plan,
            );
        }
        if let (Some(right), Some(plan)) = (right, right_plan) {
            apply_plan(
                &mut self.right,
                &mut self.graph,
                &mut self.labels,
                right.vectors.revision,
                plan,
            );
        }
        let owner_pair = match right {
            Some(_) => (self.right.revision, self.right.vector_revision),
            None => (self.left.revision, self.left.vector_revision),
        };
        self.labels.rebind_source(owner_pair);
        self.revision += 1;
        if !self.left.backlog && !self.right.backlog {
            if self.hydrated {
                self.disk_dirty = true;
                if !self.pending() {
                    self.save_cache(left, right, auto_tags)?;
                }
            } else if let Some(mut cached) = persistence::load::<Cached>(&self.disk)
                && cached.version == DERIVED_VERSION
                && cached.fingerprint == self.fingerprint
            {
                cached.edges = self.graph.cached_edges();
                cached.vault_digest =
                    Some(vault_state_digest(&self.fingerprint, auto_tags, left, right)?);
                cached.corpus_hash = None;
                persistence::save(&self.disk, &cached)?;
            }
        }
        Ok(Some((self.left.backlog || self.right.backlog, false)))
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
    fn has_pending_vector(&self, key: &aura_memory_canvas_core::NoteKey) -> bool {
        self.vector_queued
            .iter()
            .any(|path| self.records.get(path).is_some_and(|record| &record.note.key == key))
    }

    fn visible_records<'a>(
        &'a self,
        source: &Source,
    ) -> (impl Iterator<Item = &'a Record> + use<'a>, Freshness) {
        let latest = source.visible();
        let busy = matches!(latest, Err(MemoryError::ReadBusy));
        let latest = latest.ok();
        let same_vectors = self.vector_revision == source.vectors.revision;
        let metadata_only_pending = self.synced
            && self.vector_queue.is_empty()
            && latest.is_some_and(|rev| {
                rev != self.revision
                    && source.metadata_only_changes(self.revision, 64).ok().flatten().is_some_and(
                        |(meta_paths, through)| {
                            through == rev
                                && (same_vectors
                                    || self.records.iter().all(|(path, rec)| {
                                        meta_paths.contains(path)
                                            || source.vectors.expected_state_matches(
                                                path,
                                                &rec.note.content_hash,
                                                &rec.note.vector,
                                            )
                                    }))
                        },
                    )
            });
        let waiting = (!metadata_only_pending && (latest != Some(self.revision) || !same_vectors))
            || !self.vector_queue.is_empty();
        let excluded = if latest == Some(self.revision) {
            Some(BTreeSet::new())
        } else if self.synced
            && let Ok(CanvasChanges::Paths { paths, through }) = source.paths(self.revision)
            && Some(through) == latest
        {
            // A complete journal page proves which existing paths can still be used.
            // Keep modified active notes visible while a projection update or background rebuild
            // catches up; immediately exclude deleted, forgotten, or non-active notes.
            let mut removed = BTreeSet::new();
            for path in paths {
                let Some(rec) = self.records.get(&path) else {
                    continue;
                };
                let keep = matches!(
                    source.row_only(&path),
                    Ok(Some(row))
                        if matches!(
                            row.metadata.status,
                            crate::MemoryStatus::Active | crate::MemoryStatus::Conflicted
                        ) && rec.note.key.id == row.metadata.id.to_string()
                            && aura_secret_scanner::detect_text(&row.title).is_none()
                            && aura_secret_scanner::detect_text(&row.path).is_none()
                );
                if !keep {
                    removed.insert(path);
                }
            }
            Some(removed)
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
        mut budget: usize,
    ) -> MemoryResult<bool> {
        let revision = source.visible()?;
        self.backlog = false;
        let vector_revision = source.vectors.revision;
        if (!self.synced && self.scan.is_none())
            || (!self.synced && self.vector_revision != vector_revision)
            || (self.revision != revision && self.scan.is_some())
        {
            self.restart(revision, vector_revision);
        } else if self.synced && self.scan.is_none() && self.vector_revision != vector_revision {
            for (path, record) in &self.records {
                if !source.vectors.expected_state_matches(
                    path,
                    &record.note.content_hash,
                    &record.note.vector,
                ) && self.vector_queued.insert(path.clone())
                {
                    self.vector_queue.push_back(path.clone());
                }
            }
            self.vector_revision = vector_revision;
        }
        // A page shares held directories only until this budget is exhausted.
        let mut files = source.vault.fs.read_batch();
        if let Some(after) = &self.scan {
            let rows = source.page(after, budget)?;
            if rows.is_empty() {
                let removed = self
                    .records
                    .keys()
                    .filter(|path| !self.seen.contains(*path))
                    .take(budget)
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
                    let record = source.project(row, other, &mut files)?;
                    self.upsert(&path, record, graph);
                    self.seen.insert(path);
                }
                self.scan = next;
            }
            return Ok(true);
        }
        let mut changed = self.revision != revision;
        if changed {
            match source.changes(self.revision, budget)? {
                CanvasChanges::Rebuild => self.restart(revision, vector_revision),
                CanvasChanges::Paths { paths, through } => {
                    if through > revision {
                        return Err(MemoryError::ReadBusy);
                    }
                    self.backlog = through < revision;
                    budget = budget.saturating_sub(paths.len());
                    for path in paths {
                        self.wiki.invalidate(&path);
                        self.vector_queued.remove(&path);
                        self.upsert(&path, source.single(&path, other, &mut files)?, graph);
                    }
                    self.revision = through;
                }
            }
        }
        if budget > 0
            && let Some((target, paths)) = self.wiki.page(budget)
        {
            for path in &paths {
                self.upsert(path, source.single(path, other, &mut files)?, graph);
            }
            budget = budget.saturating_sub(paths.len());
            self.wiki.complete(target, &paths, budget.saturating_add(paths.len()));
            changed = true;
        }
        while budget > 0 {
            let Some(path) = self.vector_queue.pop_front() else {
                break;
            };
            if !self.vector_queued.remove(&path) {
                continue;
            }
            self.upsert(&path, source.single(&path, other, &mut files)?, graph);
            budget = budget.saturating_sub(1);
            changed = true;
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
        self.vector_queue.clear();
        self.vector_queued.clear();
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

mod remote;

use super::{
    background::{Budget, MatrixRevision, VaultVectors, failure},
    store::{FileRevision, NoteUpdate, VectorStore},
};
use crate::{MemoryVectorCoverage, Vault};
use aura_domain_common::{ContentHash, WorkspacePath};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, EncodedInput, Priority, split,
};
use std::{
    collections::{BTreeMap, VecDeque},
    sync::{Arc, atomic::Ordering},
};

pub(super) struct Work {
    space: ContentHash,
    lexical_revision: u64,
    project_generation: u64,
    epoch: u64,
    stamp: Option<FileRevision>,
    pending: VecDeque<(String, String)>,
    obsolete: Vec<String>,
    coverage: MemoryVectorCoverage,
    withheld_reason: Option<EmbeddingError>,
}

struct LocalBatch<'a> {
    added: &'a mut BTreeMap<String, EncodedInput>,
    budget: Budget,
}

impl VaultVectors {
    pub(super) fn try_hydrate_readonly(
        &self,
        vault: &Vault,
        source: &dyn EmbeddingSource,
    ) -> Result<bool, EmbeddingError> {
        let project_generation =
            vault.active_project_generation().ok_or(EmbeddingError::SelectionChanged)?;
        let space = source.space().id();
        if self.ready(vault, space).is_ok() {
            return Ok(true);
        }
        let mut plan = self.reconcile.try_lock().map_err(|_| EmbeddingError::Pending)?;
        let epoch = self.engine.epoch.load(Ordering::Acquire);
        let revision = vault.recall_revision().map_err(|_| EmbeddingError::Pending)?;
        {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.reset {
                return Ok(false);
            }
        }
        let Some(observed) = FileRevision::read(&self.path) else {
            return Ok(false);
        };
        let Some(db) =
            VectorStore::open_readonly(&self.path, vault.identity(), &space.to_string())?
        else {
            return Ok(false);
        };
        let work = Work::new(vault, &db, space, revision, project_generation, epoch)?;
        if !work.pending.is_empty() || !work.obsolete.is_empty() || db.has_orphan_vectors()? {
            return Ok(false);
        }
        let matrix = db.load(source.space().spec().dimensions)?;
        drop(db);
        if FileRevision::read(&self.path).as_ref() != Some(&observed) {
            return Ok(false);
        }
        let still_current = vault.recall_revision().ok() == Some(revision)
            && self.engine.epoch.load(Ordering::Acquire) == epoch
            && vault.active_project_generation() == Some(project_generation);
        if !still_current {
            return Ok(false);
        }
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.reset {
            return Ok(false);
        }
        state.commit_revision = state.commit_revision.wrapping_add(1);
        let changed = state.commit_revision;
        state.vectors = Some(MatrixRevision {
            space: space.clone(),
            revision: changed,
            file: observed,
            matrix: Arc::new(matrix),
        });
        let mut coverage = work.coverage;
        coverage.pending = false;
        coverage.failure = work.withheld_reason.map(failure);
        state.coverage = coverage;
        state.withheld_reason = work.withheld_reason;
        state.retry_after = None;
        state.complete = Some((space.clone(), revision));
        *plan = None;
        Ok(true)
    }

    pub(super) fn reconcile(
        &self,
        vault: &Vault,
        source: &dyn EmbeddingSource,
        budget: Budget,
    ) -> Result<bool, EmbeddingError> {
        let project_generation =
            vault.active_project_generation().ok_or(EmbeddingError::SelectionChanged)?;
        let space = source.space().id();
        if self.ready(vault, space).is_ok() {
            return Ok(false);
        }
        if self.try_hydrate_readonly(vault, source)? {
            return Ok(false);
        }
        let mut plan = self.reconcile.try_lock().map_err(|_| EmbeddingError::Pending)?;
        let epoch = self.engine.epoch.load(Ordering::Acquire);
        let revision = vault.recall_revision().map_err(|_| EmbeddingError::Pending)?;
        {
            let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.reset {
                VectorStore::discard(&self.path)?;
                state.vectors = None;
                state.reset = false;
                *plan = None;
            }
            state.complete = None;
        }

        let observed = FileRevision::read(&self.path);
        let mut db = VectorStore::open(&self.path, vault.identity(), &space.to_string())?;
        if plan.as_ref().is_none_or(|work| {
            work.space != *space
                || work.lexical_revision != revision
                || work.project_generation != project_generation
                || work.epoch != epoch
                || work.stamp != observed
        }) {
            *plan = Some(Work::new(vault, &db, space, revision, project_generation, epoch)?);
        }
        let work = plan.as_mut().expect("created backfill plan");
        if !work.pending.is_empty() {
            source.prepare()?;
        }
        let dimensions = source.space().spec().dimensions;
        let mut base = {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if state.vectors.as_ref().is_some_and(|matrix| {
                matrix.space == *space && Some(&matrix.file) == observed.as_ref()
            }) {
                None
            } else {
                Some(())
            }
        }
        .map(|()| db.load(dimensions))
        .transpose()?;

        let mut prepared = Vec::new();
        let mut added = BTreeMap::new();
        let mut interruption = None;
        if source.remote() {
            (prepared, added) = self.prepare_remote(vault, source, &db, work, budget)?;
        } else {
            let mut batch = LocalBatch { added: &mut added, budget };
            for indexed in work.pending.iter().take(budget.notes) {
                if !prepared.is_empty() && budget.spent() {
                    break;
                }
                if self.engine.epoch.load(Ordering::Acquire) != epoch
                    || vault.active_project_generation() != Some(project_generation)
                {
                    return Err(EmbeddingError::SelectionChanged);
                }
                match self.prepare_note(vault, source, &db, indexed, project_generation, &mut batch)
                {
                    Ok(Some(update)) => prepared.push(update),
                    Ok(None) => break,
                    Err(error) => {
                        interruption = Some(error);
                        break;
                    }
                }
            }
        }
        if self.engine.epoch.load(Ordering::Acquire) != epoch
            || vault.active_project_generation() != Some(project_generation)
        {
            return Err(EmbeddingError::SelectionChanged);
        }
        let complete = prepared.len() == work.pending.len();
        let needs_prune = complete && (!work.obsolete.is_empty() || db.has_orphan_vectors()?);
        if !prepared.is_empty() || !added.is_empty() || needs_prune {
            db.commit(&prepared, added, needs_prune.then_some(work.obsolete.as_slice()))?;
        }
        let updates = prepared
            .iter()
            .map(|note| db.load_updated(note, dimensions))
            .collect::<Result<Vec<_>, _>>()?;
        drop(db);
        let file = FileRevision::read(&self.path).ok_or(EmbeddingError::Cache)?;
        work.stamp = Some(file.clone());
        work.pending.drain(..prepared.len());
        for note in &prepared {
            work.count(note.withheld);
        }
        let still_current = vault.recall_revision().ok() == Some(revision)
            && self.engine.epoch.load(Ordering::Acquire) == epoch
            && vault.active_project_generation() == Some(project_generation);

        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.reset {
            return Err(EmbeddingError::Pending);
        }
        if base.is_none() && state.vectors.is_none() {
            return Err(EmbeddingError::Pending);
        }
        if base.is_some()
            || !prepared.is_empty()
            || (complete && !work.obsolete.is_empty())
            || state.vectors.as_ref().is_none_or(|matrix| matrix.file != file)
        {
            state.commit_revision = state.commit_revision.wrapping_add(1);
        }
        if let Some(base) = base.take() {
            state.vectors = Some(MatrixRevision {
                space: space.clone(),
                revision: state.commit_revision,
                file: file.clone(),
                matrix: Arc::new(base),
            });
        }
        let changed = state.commit_revision;
        let snapshot = state.vectors.as_mut().expect("existing or newly loaded matrix");
        snapshot.revision = changed;
        snapshot.file = file;
        if !prepared.is_empty() || (complete && !work.obsolete.is_empty()) {
            let matrix = Arc::make_mut(&mut snapshot.matrix);
            for (update, row) in prepared.into_iter().zip(updates) {
                if let Some(row) = row {
                    matrix.insert(update.path, row);
                } else {
                    matrix.remove(&update.path);
                }
            }
            if complete {
                for obsolete in &work.obsolete {
                    matrix.remove(obsolete);
                }
            }
        }
        work.coverage.pending = !complete || !still_current;
        work.coverage.failure = work.withheld_reason.map(failure);
        state.coverage = work.coverage.clone();
        state.withheld_reason = work.withheld_reason;
        state.retry_after = None;
        if complete {
            if still_current {
                state.complete = Some((space.clone(), revision));
            }
            *plan = None;
        }
        interruption.map_or(Ok(!complete || !still_current), Err)
    }

    fn prepare_note(
        &self,
        vault: &Vault,
        source: &dyn EmbeddingSource,
        db: &VectorStore,
        indexed: &(String, String),
        project_generation: u64,
        batch: &mut LocalBatch<'_>,
    ) -> Result<Option<NoteUpdate>, EmbeddingError> {
        let added = &mut batch.added;
        let budget = batch.budget;
        let (path, version) = indexed;
        let relative = WorkspacePath::parse(path).map_err(|_| EmbeddingError::Pending)?;
        let (_, note) = crate::recall::read_current_document(vault, &relative, Some(version))
            .map_err(|_| EmbeddingError::Pending)?
            .ok_or(EmbeddingError::Pending)?;
        let mut segments = Vec::new();
        // Scan across boundaries too, so a credential split in two cannot be sent.
        let mut withheld =
            aura_secret_scanner::detect_text(&note.body).map(|_| EmbeddingError::Credentials);
        if withheld.is_none() {
            let (body, _) =
                aura_memory_association_core::text::strip_managed_wikilink_lines(&note.body);
            for segment in split(&body, source.space().spec().max_input_bytes) {
                let input = EmbeddingInput { kind: EmbeddingKind::Note, text: segment };
                let key = input.revision().to_string();
                if !added.contains_key(&key) && !db.has_vector(&key)? {
                    if added.len() >= budget.segments || (!added.is_empty() && budget.spent()) {
                        // The committed segments can be reused by this note on the next round.
                        // Its note revision stays pending until every segment is encoded.
                        return Ok(None);
                    }
                    let vector = match self.engine.scheduler.encode_checked(
                        source,
                        &[input],
                        Priority::Background,
                        || vault.active_project_generation() == Some(project_generation),
                    ) {
                        Ok(batch) => batch.inputs.into_iter().next().expect("validated batch"),
                        Err(error @ (EmbeddingError::Credentials | EmbeddingError::InputLimit)) => {
                            withheld = Some(error);
                            break;
                        }
                        Err(error) => return Err(error),
                    };
                    if vector.truncated {
                        withheld = Some(EmbeddingError::InputLimit);
                        break;
                    }
                    added.insert(key.clone(), vector);
                }
                segments.push(key);
            }
        }
        if withheld.is_some() {
            segments.clear();
        }
        Ok(Some(NoteUpdate { path: path.clone(), revision: version.clone(), segments, withheld }))
    }
}

impl Work {
    fn new(
        vault: &Vault,
        db: &VectorStore,
        space: &ContentHash,
        revision: u64,
        project_generation: u64,
        epoch: u64,
    ) -> Result<Self, EmbeddingError> {
        let index = aura_persistence_v2::memory::MemoryIndex::open_recall_reader(&vault.cache)
            .map_err(|_| EmbeddingError::Pending)?;
        if index
            .recall_readiness(vault.identity(), vault.scope())
            .map_err(|_| EmbeddingError::Pending)?
            != "ready"
        {
            return Err(EmbeddingError::Pending);
        }
        let notes = index.active_memory_revisions().map_err(|_| EmbeddingError::Pending)?;
        let mut indexed = db.indexed_notes()?;
        let mut work = Self {
            space: space.clone(),
            lexical_revision: revision,
            project_generation,
            epoch,
            stamp: None,
            pending: VecDeque::new(),
            obsolete: Vec::new(),
            coverage: MemoryVectorCoverage {
                space_id: Some(space.clone()),
                total: notes.len() as u32,
                pending: true,
                ..Default::default()
            },
            withheld_reason: None,
        };
        for (path, version) in notes {
            match indexed.remove(&path) {
                Some((stored, reason)) if stored == version => work.count(reason),
                _ => work.pending.push_back((path, version)),
            }
        }
        work.obsolete = indexed.into_keys().collect();
        Ok(work)
    }

    fn count(&mut self, withheld: Option<EmbeddingError>) {
        if let Some(reason) = withheld {
            self.coverage.withheld += 1;
            if self.withheld_reason.is_none() || reason == EmbeddingError::Credentials {
                self.withheld_reason = Some(reason);
            }
        } else {
            self.coverage.covered += 1;
        }
    }
}

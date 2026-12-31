mod pacing;
use super::{HybridProfile, matrix::VectorMatrix, rebuild::Work, store::FileRevision};
pub(super) use pacing::Budget;
#[cfg(test)]
mod pacing_tests;
use crate::{MemoryVectorCoverage as VectorCoverage, Vault};
use aura_domain_common::{ContentHash, UtcTimestamp};
use aura_memory_embedding::{EmbeddingError, EmbeddingScheduler, EmbeddingSource};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{
        Arc, Mutex, OnceLock, Weak,
        atomic::{AtomicBool, AtomicU64, Ordering},
    },
    thread::{self, Thread},
    time::{Duration, Instant},
};

pub type SelectedEmbedding = (Arc<dyn EmbeddingSource>, HybridProfile);
type Selection = dyn Fn() -> Result<Option<SelectedEmbedding>, EmbeddingError> + Send + Sync;
type ProjectResumer = dyn Fn() -> bool + Send + Sync;
type CanvasWorker = dyn Fn(usize) -> bool + Send + Sync;

// Idle poll observes external deletion. Work with more notes yields to queries between rounds.
const POLL_INTERVAL: Duration = Duration::from_millis(250);
const ERROR_RETRY: Duration = Duration::from_secs(5);

pub struct SemanticEngine {
    selection: Mutex<Arc<Selection>>,
    pub(super) scheduler: EmbeddingScheduler,
    registered: Mutex<BTreeMap<String, Weak<Vault>>>,
    project_resumer: Mutex<Option<Arc<ProjectResumer>>>,
    canvas_worker: Mutex<Option<Arc<CanvasWorker>>>,
    input_until: Mutex<Option<Instant>>,
    started: AtomicBool,
    runner: OnceLock<Thread>,
    manual: bool,
    pub(super) epoch: AtomicU64,
}

pub(crate) struct VaultVectors {
    pub(super) vault: Weak<Vault>,
    pub engine: Arc<SemanticEngine>,
    pub path: PathBuf,
    pub(super) state: Mutex<State>,
    pub(super) reconcile: Mutex<Option<Work>>,
}

pub(super) struct MatrixRevision {
    pub space: ContentHash,
    pub revision: u64,
    pub file: FileRevision,
    pub matrix: Arc<VectorMatrix>,
}

#[derive(Default)]
pub(super) struct State {
    pub complete: Option<(ContentHash, u64)>,
    pub reset: bool,
    pub retry_after: Option<(u64, Instant, EmbeddingError)>,
    pub withheld_reason: Option<EmbeddingError>,
    pub coverage: VectorCoverage,
    pub vectors: Option<MatrixRevision>,
    pub commit_revision: u64,
}

impl SemanticEngine {
    pub fn configured(
        selection: impl Fn() -> Result<Option<SelectedEmbedding>, EmbeddingError>
        + Send
        + Sync
        + 'static,
    ) -> Arc<Self> {
        Self::with_background(selection, false)
    }

    #[cfg(feature = "test-fixtures")]
    pub fn new(
        selection: impl Fn() -> Result<Option<Arc<dyn EmbeddingSource>>, EmbeddingError>
        + Send
        + Sync
        + 'static,
        profile: HybridProfile,
    ) -> Arc<Self> {
        Self::configured(move || Ok(selection()?.map(|source| (source, profile))))
    }

    #[cfg(feature = "test-fixtures")]
    pub fn manual(
        selection: impl Fn() -> Result<Option<Arc<dyn EmbeddingSource>>, EmbeddingError>
        + Send
        + Sync
        + 'static,
        profile: HybridProfile,
    ) -> Arc<Self> {
        Self::manual_profiled(move || Ok(selection()?.map(|source| (source, profile))))
    }

    #[cfg(feature = "test-fixtures")]
    pub fn manual_profiled(
        selection: impl Fn() -> Result<Option<SelectedEmbedding>, EmbeddingError>
        + Send
        + Sync
        + 'static,
    ) -> Arc<Self> {
        Self::with_background(selection, true)
    }

    fn with_background(
        selection: impl Fn() -> Result<Option<SelectedEmbedding>, EmbeddingError>
        + Send
        + Sync
        + 'static,
        manual: bool,
    ) -> Arc<Self> {
        Arc::new(Self {
            selection: Mutex::new(Arc::new(selection)),
            scheduler: EmbeddingScheduler::default(),
            registered: Mutex::default(),
            project_resumer: Mutex::default(),
            canvas_worker: Mutex::default(),
            input_until: Mutex::default(),
            started: AtomicBool::default(),
            runner: OnceLock::new(),
            manual,
            epoch: AtomicU64::default(),
        })
    }

    pub fn attach(self: &Arc<Self>, vault: &Arc<Vault>) {
        vault.semantic.get_or_init(|| VaultVectors {
            vault: Arc::downgrade(vault),
            engine: Arc::clone(self),
            path: vault.cache.with_extension("vectors.db"),
            state: Mutex::default(),
            reconcile: Mutex::default(),
        });
        self.registered
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .insert(vault.identity().into(), Arc::downgrade(vault));
        self.wake();
    }

    pub(crate) fn detach(&self, vault: &Arc<Vault>) {
        let mut registered = self.registered.lock().unwrap_or_else(|e| e.into_inner());
        if registered
            .get(vault.identity())
            .is_some_and(|known| known.ptr_eq(&Arc::downgrade(vault)))
        {
            registered.remove(vault.identity());
        }
    }

    pub(crate) fn set_project_resumer(&self, resume: impl Fn() -> bool + Send + Sync + 'static) {
        *self.project_resumer.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(resume));
        self.wake();
    }

    pub(crate) fn set_canvas_worker(
        &self,
        advance: impl Fn(usize) -> bool + Send + Sync + 'static,
    ) {
        *self.canvas_worker.lock().unwrap_or_else(|e| e.into_inner()) = Some(Arc::new(advance));
        self.wake();
    }

    pub(crate) fn drives_canvas(&self) -> bool {
        self.canvas_worker.lock().unwrap_or_else(|e| e.into_inner()).is_some()
    }

    pub fn settings_changed(self: &Arc<Self>) {
        self.epoch.fetch_add(1, Ordering::AcqRel);
        self.retry_selected();
    }

    pub(crate) fn retry_selected(self: &Arc<Self>) {
        if let Ok(Some((source, _))) = self.selected() {
            source.clear_backoff();
            let _ = source.prepare();
        }
        self.start_if_enabled();
        self.wake();
    }

    pub fn start_if_enabled(self: &Arc<Self>) {
        if self.started.load(Ordering::Acquire) || matches!(self.selected(), Ok(None)) {
            return;
        }
        self.start();
    }

    pub(crate) fn replace_selection(self: &Arc<Self>, replacement: &Self) {
        let selection = replacement.selection.lock().unwrap_or_else(|e| e.into_inner()).clone();
        *self.selection.lock().unwrap_or_else(|e| e.into_inner()) = selection;
        self.settings_changed();
    }

    pub(super) fn selected(&self) -> Result<Option<SelectedEmbedding>, EmbeddingError> {
        let selection = self.selection.lock().unwrap_or_else(|e| e.into_inner()).clone();
        selection()
    }

    pub(crate) fn start(self: &Arc<Self>) {
        if self.manual || self.started.swap(true, Ordering::AcqRel) {
            return;
        }
        let weak = Arc::downgrade(self);
        let started =
            thread::Builder::new().name("memory-embedding-index".into()).spawn(move || {
                let mut host = pacing::Host::new();
                let mut pace = pacing::Pacer::new(Instant::now());
                let mut cursor = 0;
                while let Some(engine) = weak.upgrade() {
                    let _ = engine.runner.set(thread::current());
                    let now = Instant::now();
                    let active = engine
                        .input_until
                        .lock()
                        .unwrap_or_else(|e| e.into_inner())
                        .is_some_and(|until| until > now);
                    if active {
                        pace.interacting();
                    }
                    let wait = match pace.next(now, || {
                        let pressure = host.sample();
                        if active { pressure.max(pacing::Pressure::Elevated) } else { pressure }
                    }) {
                        Ok(budget) => {
                            let pending = engine.tick(budget, &mut cursor);
                            pace.after_work(Instant::now(), pending)
                        }
                        Err(delay) => delay,
                    };
                    drop(engine);
                    if wait.is_zero() {
                        thread::yield_now();
                    } else {
                        thread::park_timeout(wait);
                    }
                }
            });
        if started.is_err() {
            self.started.store(false, Ordering::Release);
        }
    }

    pub(crate) fn canvas_input(&self) {
        // Cover the interval to the next active pull, even if a release packet is lost.
        *self.input_until.lock().unwrap_or_else(|e| e.into_inner()) =
            Some(Instant::now() + Duration::from_millis(650));
        self.wake();
    }

    pub(crate) fn wake(&self) {
        if let Some(thread) = self.runner.get() {
            thread.unpark();
        }
    }

    fn tick(&self, budget: Budget, cursor: &mut usize) -> bool {
        let selected = self.selected();
        if matches!(selected, Ok(None)) {
            let canvas = self.canvas_worker.lock().unwrap_or_else(|e| e.into_inner()).clone();
            return canvas.is_some_and(|advance| advance(budget.notes));
        }
        let mut more = if matches!(selected, Ok(Some(_))) {
            let resume = self.project_resumer.lock().unwrap_or_else(|e| e.into_inner()).clone();
            resume.is_some_and(|resume| resume())
        } else {
            false
        };
        let vaults = {
            let mut registered = self.registered.lock().unwrap_or_else(|e| e.into_inner());
            registered.retain(|_, weak| weak.strong_count() > 0);
            registered.values().filter_map(Weak::upgrade).collect::<Vec<_>>()
        };
        // Stop between vaults when the slice expires. Rotate the starting
        // point so a long global backfill cannot starve the last project.
        for index in 0..vaults.len() {
            if index > 0 && budget.spent() {
                more = true;
                break;
            }
            let vault = &vaults[*cursor % vaults.len()];
            *cursor = (*cursor + 1) % vaults.len();
            if vault.active_project_generation().is_none() {
                continue;
            }
            let Some(vectors) = vault.semantic.get() else { continue };
            let epoch = self.epoch.load(Ordering::Acquire);
            if vectors
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .retry_after
                .is_some_and(|(retry_epoch, when, _)| retry_epoch == epoch && when > Instant::now())
            {
                continue;
            }
            let result = match &selected {
                Ok(Some((source, _))) => vectors.reconcile(vault, source.as_ref(), budget),
                Err(error) => Err(*error),
                Ok(None) => unreachable!("disabled before visiting vaults"),
            };
            match result {
                Ok(pending) => more |= pending,
                Err(error) => {
                    vectors.record_failure(error);
                    if !matches!(error, EmbeddingError::Pending | EmbeddingError::SelectionChanged)
                    {
                        vectors.state.lock().unwrap_or_else(|e| e.into_inner()).retry_after =
                            Some((epoch, Instant::now() + ERROR_RETRY, error));
                    }
                }
            }
        }
        let canvas = self.canvas_worker.lock().unwrap_or_else(|e| e.into_inner()).clone();
        let graph_pending = canvas.is_some_and(|advance| advance(budget.notes));
        more | graph_pending
    }

    /// Reconcile using the same batched worker path without waiting for its next sweep.
    pub fn reconcile_now(&self, vault: &Vault) -> Result<(), EmbeddingError> {
        let (source, _) = self.selected()?.ok_or(EmbeddingError::NotInstalled)?;
        let vectors = vault.semantic.get().ok_or(EmbeddingError::Pending)?;
        while vectors.reconcile(vault, source.as_ref(), Budget::MANUAL)? {}
        Ok(())
    }
}

impl Vault {
    pub(crate) fn hydrate_vectors_if_current(&self) {
        if let Some(vectors) = self.semantic.get()
            && let Ok(Some((source, _))) = vectors.engine.selected()
        {
            let _ = vectors.try_hydrate_readonly(self, source.as_ref());
        }
    }

    pub(crate) fn rebind_vectors_for_metadata_edit(
        &self,
        path: &str,
        old_hash: &str,
        new_hash: &str,
        before_recall_rev: Option<u64>,
    ) {
        if let Some(vectors) = self.semantic.get() {
            vectors.rebind_note_revision(self, path, old_hash, new_hash, before_recall_rev);
            vectors.engine.wake();
        }
    }

    pub fn vector_path(&self) -> PathBuf {
        self.cache.with_extension("vectors.db")
    }

    #[cfg(feature = "test-fixtures")]
    pub fn resident_vector_bytes(&self) -> usize {
        self.semantic
            .get()
            .and_then(|vectors| {
                let state = vectors.state.lock().ok()?;
                state.vectors.as_ref().map(|v| v.matrix.resident_bytes())
            })
            .unwrap_or_default()
    }

    pub fn vector_coverage(&self) -> VectorCoverage {
        self.semantic.get().map_or_else(VectorCoverage::default, |vectors| {
            let selected = vectors.engine.selected();
            let state = vectors.state.lock().unwrap_or_else(|e| e.into_inner());
            let mut coverage = state.coverage.clone();
            match selected {
                Ok(None) => VectorCoverage::default(),
                Ok(Some((source, _))) => {
                    if !state.current(self, &vectors.path, source.space().id()) {
                        coverage.pending = true;
                    }
                    if coverage.space_id.as_ref() != Some(source.space().id()) {
                        coverage = VectorCoverage {
                            pending: true,
                            space_id: Some(source.space().id().clone()),
                            failure: coverage.failure,
                            ..Default::default()
                        };
                    }
                    coverage
                }
                Err(error) => {
                    coverage.pending = true;
                    if coverage.failure.as_ref().is_none_or(|last| last.code != error.code()) {
                        coverage.failure = Some(failure(error));
                    }
                    coverage
                }
            }
        })
    }

    pub fn request_vector_rebuild(&self) -> Result<VectorCoverage, EmbeddingError> {
        let vectors = self.semantic.get().ok_or(EmbeddingError::NotInstalled)?;
        vectors.engine.selected()?.ok_or(EmbeddingError::NotInstalled)?;
        {
            let mut state = vectors.state.lock().unwrap_or_else(|e| e.into_inner());
            state.reset = true;
            state.complete = None;
            state.coverage.covered = 0;
            state.coverage.withheld = 0;
            state.coverage.pending = true;
        }
        vectors.engine.settings_changed();
        Ok(self.vector_coverage())
    }
}

impl State {
    fn matrix(
        &self,
        path: &std::path::Path,
        space: &ContentHash,
        publishing: bool,
    ) -> Option<&MatrixRevision> {
        if self.reset {
            return None;
        }
        self.vectors.as_ref().filter(|matrix| {
            if &matrix.space != space {
                return false;
            }
            let observed = FileRevision::read(path);
            // While the writer commits, the previous immutable rows are still useful after
            // Markdown verification. Only the exact committed file can back a recall memo.
            if publishing { observed.is_some() } else { observed.as_ref() == Some(&matrix.file) }
        })
    }

    fn current(&self, vault: &Vault, path: &std::path::Path, space: &ContentHash) -> bool {
        self.complete.as_ref().is_some_and(|(stored, revision)| {
            stored == space
                && vault.recall_revision().ok() == Some(*revision)
                && self.matrix(path, space, false).is_some()
        })
    }
}

impl VaultVectors {
    pub(crate) fn rebind_note_revision(
        &self,
        vault: &Vault,
        path: &str,
        old_hash: &str,
        new_hash: &str,
        before_recall_rev: Option<u64>,
    ) {
        if !self.path.is_file() {
            return;
        }
        let Ok(plan) = self.reconcile.try_lock() else {
            return;
        };
        let Ok(Some((source, _))) = self.engine.selected() else {
            return;
        };
        let space = source.space().id();
        let Ok(mut db) =
            super::store::VectorStore::open(&self.path, vault.identity(), &space.to_string())
        else {
            return;
        };
        if !matches!(db.rebind_note_revision(path, old_hash, new_hash), Ok(true)) {
            return;
        }
        drop(db);
        let file = FileRevision::read(&self.path);
        let after_recall_rev = Some(vault.recall_revision_blocking());
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.reset {
            return;
        }
        if state.vectors.as_ref().is_some_and(|m| m.space == *space) {
            state.commit_revision = state.commit_revision.wrapping_add(1);
            let next_revision = state.commit_revision;
            if let Some(snapshot) = state.vectors.as_mut() {
                Arc::make_mut(&mut snapshot.matrix).rebind_revision(path, old_hash, new_hash);
                snapshot.revision = next_revision;
                if let Some(file) = file {
                    snapshot.file = file;
                }
            }
            if plan.is_none()
                && let (Some(before), Some(after)) = (before_recall_rev, after_recall_rev)
                && state.complete.as_ref() == Some(&(space.clone(), before))
            {
                state.complete = Some((space.clone(), after));
            }
        }
    }

    pub fn ready(&self, vault: &Vault, space: &ContentHash) -> Result<u32, EmbeddingError> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.current(vault, &self.path, space) {
            return Ok(state.coverage.covered);
        }
        let epoch = self.engine.epoch.load(Ordering::Acquire);
        Err(state
            .retry_after
            .filter(|(retry_epoch, _, _)| *retry_epoch == epoch)
            .map_or(EmbeddingError::Pending, |(_, _, error)| error))
    }

    pub(super) fn matrix(&self, space: &ContentHash) -> Option<(u64, Arc<VectorMatrix>)> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let version = state.matrix(&self.path, space, self.reconcile.try_lock().is_err())?;
        Some((version.revision, version.matrix.clone()))
    }

    pub(super) fn matrix_revision(&self, space: &ContentHash) -> Option<u64> {
        self.state
            .lock()
            .ok()?
            .matrix(&self.path, space, self.reconcile.try_lock().is_err())
            .map(|matrix| matrix.revision)
    }

    pub(super) fn complete_matrix_revision(
        &self,
        vault: &Vault,
        space: &ContentHash,
    ) -> Option<u64> {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state
            .vectors
            .as_ref()
            .filter(|_| state.coverage.withheld == 0 && state.current(vault, &self.path, space))
            .map(|vectors| vectors.revision)
    }

    pub fn record_failure(&self, error: EmbeddingError) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.coverage.failure = Some(failure(error));
    }

    pub fn record_success(&self) {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.coverage.failure = state.withheld_reason.map(failure);
    }
}

pub(super) fn failure(error: EmbeddingError) -> crate::MemoryRecallFailure {
    crate::MemoryRecallFailure { code: error.code().into(), at: UtcTimestamp::now() }
}

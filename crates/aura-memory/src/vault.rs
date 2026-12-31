use crate::{MemoryError, MemoryHistory, MemoryResult, MemoryScope, VaultScope};
use aura_domain_common::{MemoryId, WorkspacePath};
use aura_fs_tools::vault::VaultFileSystem;
use aura_persistence_v2::memory::{MemoryIndex, VaultIndexStatus};
use std::{
    collections::HashMap,
    path::{Path, PathBuf},
    sync::{
        Arc, Mutex, MutexGuard, OnceLock, Weak,
        atomic::{AtomicU64, Ordering},
    },
};

pub struct Vault {
    pub(crate) state: Mutex<VaultState>,
    pub(crate) fs: Arc<VaultFileSystem>,
    root: PathBuf,
    scope: VaultScope,
    identity: String,
    _registration: Arc<OpenVault>,
    pub(crate) cache: PathBuf,
    pub(crate) tag_sources: crate::canvas::tag_sources::TagSources,
    pub(crate) recall_reader: Mutex<Option<MemoryIndex>>,
    pub(crate) rebuilding: std::sync::atomic::AtomicBool,
    pub(crate) index_wait: (Mutex<()>, std::sync::Condvar),
    pub(crate) import_lock: Mutex<crate::import::ImportState>,
    #[cfg(any(test, feature = "test-fixtures"))]
    pub(crate) reconcile_pause: crate::index_fixture::ReconcilePauseSlot,
    pub(crate) recall_updates: AtomicU64,
    project_generation: AtomicU64,
    pub(crate) semantic: OnceLock<crate::semantic::VaultVectors>,
}
pub(crate) struct VaultState {
    pub fs: Arc<VaultFileSystem>,
    pub index: MemoryIndex,
    pub recovery_required: bool,
    pub audit: crate::audit::AuditLog,
    pub forget_records: crate::forgotten::records::ForgetRecords,
    pub previews: std::collections::BTreeMap<String, crate::repair::PendingRepair>,
}
pub(crate) type OpenVault = Mutex<Weak<Vault>>;
type Vaults = Mutex<HashMap<String, Weak<OpenVault>>>;
static VAULTS: OnceLock<Vaults> = OnceLock::new();

impl Vault {
    /// The caller resolves roots once and owns the cache directory. Neither this
    /// constructor nor reads, rebuilds or watchers create the Vault directory.
    pub fn open(root: PathBuf, scope: VaultScope, cache: &Path) -> MemoryResult<Arc<Self>> {
        Self::open_with_access(root, scope, cache, false, Ok)
    }

    pub(crate) fn open_with_access(
        root: PathBuf,
        scope: VaultScope,
        cache: &Path,
        recall: bool,
        register: impl FnOnce(Arc<Self>) -> MemoryResult<Arc<Self>>,
    ) -> MemoryResult<Arc<Self>> {
        if !cache.is_absolute() || !root.is_absolute() || cache.starts_with(&root) {
            return Err(MemoryError::Invalid("absolute cache outside Vault"));
        }
        let root = crate::roots::normalize_root(&root)?;
        let identity = crate::service::cache_key(&root);
        let registration = Self::registration(&root);
        // Rebuilding one Vault must not hold the registry for other roots.
        let mut registered_vault = if recall {
            registration.try_lock().map_err(|_| MemoryError::ReadBusy)?
        } else {
            registration.lock().unwrap_or_else(|e| e.into_inner())
        };
        if let Some(vault) = registered_vault.upgrade() {
            if vault.scope != scope {
                return Err(MemoryError::Invalid("Vault already belongs to another scope"));
            }
            return register(vault);
        }
        if let Some(parent) = cache.parent() {
            std::fs::create_dir_all(parent)?;
        }
        if recall && cache.try_exists()? {
            MemoryIndex::check_recall_access(cache)?;
        }
        let fs = Arc::new(VaultFileSystem::with_file_limit(
            root.clone(),
            crate::MAX_STORED_NOTE_BYTES as u64,
        )?);
        let (index, created) = MemoryIndex::open_for_vault(cache, &identity, scope)?;
        let audit = crate::audit::AuditLog::new(cache)?;
        let mut state = VaultState {
            fs: Arc::clone(&fs),
            index,
            recovery_required: false,
            audit,
            forget_records: crate::forgotten::records::ForgetRecords::new(cache, scope),
            previews: std::collections::BTreeMap::new(),
        };
        // An interrupted batch is settled before anything reads or indexes the files.
        let recovered = crate::journal::recover(&mut state);
        let vault = Arc::new(Self {
            fs,
            root,
            scope,
            identity,
            _registration: Arc::clone(&registration),
            cache: cache.to_path_buf(),
            tag_sources: crate::canvas::tag_sources::TagSources::new(cache, scope),
            recall_reader: Mutex::default(),
            rebuilding: std::sync::atomic::AtomicBool::new(false),
            index_wait: Default::default(),
            import_lock: Mutex::default(),
            #[cfg(any(test, feature = "test-fixtures"))]
            reconcile_pause: Default::default(),
            recall_updates: AtomicU64::new(0),
            project_generation: AtomicU64::default(),
            semantic: OnceLock::new(),
            state: Mutex::new(state),
        });
        vault.synchronize(created, recovered)?;
        *registered_vault = Arc::downgrade(&vault);
        register(vault)
    }

    pub(crate) fn registration(root: &Path) -> Arc<OpenVault> {
        let key = root.display().to_string().to_lowercase();
        let mut registry =
            VAULTS.get_or_init(Mutex::default).lock().unwrap_or_else(|e| e.into_inner());
        let entry = registry.entry(key).or_default();
        entry.upgrade().unwrap_or_else(|| {
            let registration = Arc::new(OpenVault::default());
            *entry = Arc::downgrade(&registration);
            registration
        })
    }
    pub(crate) fn active_project_generation(&self) -> Option<u64> {
        let generation = self.project_generation.load(Ordering::Acquire);
        (generation & 1 == 0).then_some(generation)
    }

    pub(crate) fn suspend_project(&self) {
        self.project_generation.fetch_or(1, Ordering::AcqRel);
    }

    pub(crate) fn resume_project(&self) -> bool {
        self.project_generation
            .fetch_update(Ordering::AcqRel, Ordering::Acquire, |old| {
                (old & 1 == 1).then(|| old.wrapping_add(1))
            })
            .is_ok()
    }

    pub(crate) fn require_available(&self) -> MemoryResult<()> {
        if self.active_project_generation().is_none() {
            return Err(MemoryError::Invalid(
                "project Vault unavailable while the Workspace is archived or offline",
            ));
        }
        Ok(())
    }

    pub fn root(&self) -> &Path {
        &self.root
    }
    pub const fn scope(&self) -> VaultScope {
        self.scope
    }
    pub fn identity(&self) -> &str {
        &self.identity
    }
    pub fn status(&self) -> MemoryResult<VaultIndexStatus> {
        Ok(self.lock().index.status()?)
    }
    pub fn source_revision(&self) -> u64 {
        self.revision_with(&self.lock())
    }
    pub fn recall_revision(&self) -> MemoryResult<u64> {
        let state = self.try_recall_lock()?;
        Ok(self.revision_with(&state))
    }
    pub(crate) fn recall_revision_blocking(&self) -> u64 {
        let state = self.lock();
        self.revision_with(&state)
    }
    fn revision_with(&self, state: &VaultState) -> u64 {
        state.index.source_revision().wrapping_add(self.recall_updates.load(Ordering::Acquire))
    }
    pub(crate) fn try_recall_lock(&self) -> MemoryResult<MutexGuard<'_, VaultState>> {
        let state = self.state.try_lock().map_err(|_| MemoryError::ReadBusy)?;
        self.require_available()?;
        Ok(state)
    }
    pub(crate) fn lock(&self) -> std::sync::MutexGuard<'_, VaultState> {
        self.state.lock().unwrap_or_else(|e| e.into_inner())
    }
    pub fn read_id(&self, id: MemoryId) -> MemoryResult<MemoryRead> {
        let state = self.lock();
        self.require_available()?;
        let path = state.index.path_for_id(&id.to_string())?.ok_or(MemoryError::NotFound)?;
        let mut read = read_path(
            &state,
            &WorkspacePath::parse(path).map_err(|_| MemoryError::Invalid("indexed path"))?,
            self.scope.scope(),
        )?;
        if read.note.metadata.id != id {
            return Err(MemoryError::NotFound);
        }
        drop(state);
        self.project_structure(&mut read);
        Ok(read)
    }
    pub fn read_path(&self, path: &WorkspacePath) -> MemoryResult<MemoryRead> {
        let state = self.lock();
        self.require_available()?;
        let mut read = read_path(&state, path, self.scope.scope())?;
        drop(state);
        self.project_structure(&mut read);
        Ok(read)
    }

    fn project_structure(&self, read: &mut MemoryRead) {
        let structure = read.note.structured_evidence(self.scope);
        if structure.state != crate::StructureState::Missing {
            read.structured_evidence = Some(structure);
        }
    }
    pub fn history(&self, id: Option<MemoryId>, limit: u32) -> MemoryResult<Vec<MemoryHistory>> {
        Ok(self.lock().index.recent_history(id.map(|i| i.to_string()).as_deref(), limit)?)
    }
    pub fn validate(&self) -> MemoryResult<Vec<(String, String)>> {
        self.reconcile()?;
        Ok(self.lock().index.invalid_files()?)
    }
}

pub use aura_memory_domain::MemoryRead;

pub(crate) fn read_path(
    state: &VaultState,
    path: &WorkspacePath,
    scope: MemoryScope,
) -> MemoryResult<MemoryRead> {
    let read = state.fs.read(path)?;
    let text =
        std::str::from_utf8(&read.bytes).map_err(|_| MemoryError::Invalid("UTF-8 Markdown"))?;
    let note = crate::parse(text)?;
    if note.metadata.scope != scope {
        return Err(MemoryError::Invalid("Vault scope"));
    }
    let id = note.metadata.id.to_string();
    let history = state.index.recent_history(Some(&id), 10)?;
    let creation = state.index.creation_history(&id)?;
    let provenance = Some(crate::provenance::view(&note, creation.as_ref(), &history));
    Ok(MemoryRead {
        path: path.clone(),
        note,
        hash: read.hash,
        history,
        provenance,
        structured_evidence: None,
    })
}

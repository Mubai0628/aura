mod project_lifecycle;

use crate::{
    MemoryError, MemoryRecallFailure, MemoryResult, MemoryScope, MemorySelector, Vault, VaultRoots,
    VaultScope, VaultWatcher,
};
use aura_domain_common::{MemoryId, WorkspaceId};
use std::{
    collections::BTreeMap,
    path::PathBuf,
    sync::{Arc, Mutex, OnceLock},
};

#[derive(Clone, Debug)]
pub struct MemoryWorkspace {
    pub workspace_id: WorkspaceId,
    pub root: PathBuf,
}
pub(crate) struct LiveVault {
    vault: Arc<Vault>,
    _watcher: VaultWatcher,
}
pub struct MemoryService {
    roots: VaultRoots,
    pub(crate) canvas: crate::canvas::CanvasService,
    pub(crate) canvas_streams: crate::canvas::Streams,
    pub(crate) references: crate::native_tools::References,
    pub(crate) semantic: OnceLock<Arc<crate::semantic::SemanticEngine>>,
    projects: project_lifecycle::ProjectLifecycle,
    pub(crate) embedding_controls: Mutex<Option<Arc<crate::semantic::EmbeddingControls>>>,
    pub(crate) live: Mutex<BTreeMap<String, LiveVault>>,
    pub(crate) exports: Mutex<crate::export::Exports>,
    pub(crate) recall_failures: Mutex<BTreeMap<Option<WorkspaceId>, MemoryRecallFailure>>,
}
impl MemoryService {
    pub fn new(roots: VaultRoots) -> Self {
        Self {
            canvas: crate::canvas::CanvasService::new(&roots),
            canvas_streams: Default::default(),
            references: crate::native_tools::References::new(&roots),
            roots,
            semantic: OnceLock::new(),
            projects: project_lifecycle::ProjectLifecycle::default(),
            embedding_controls: Mutex::default(),
            live: Mutex::default(),
            exports: Mutex::default(),
            recall_failures: Mutex::default(),
        }
    }
    pub fn install_semantic_engine(&self, engine: Arc<crate::semantic::SemanticEngine>) {
        let active = self.semantic.get_or_init(|| Arc::clone(&engine));
        if !Arc::ptr_eq(active, &engine) {
            active.replace_selection(&engine);
            return;
        }
        let live = self.live.lock().unwrap_or_else(|e| e.into_inner());
        for entry in live.values() {
            active.attach(&entry.vault);
        }
        active.start_if_enabled();
    }

    pub fn semantic_settings_changed(&self) {
        if let Some(engine) = self.semantic.get() {
            engine.settings_changed();
        }
    }

    pub fn retry_semantic(&self) {
        if let Some(engine) = self.semantic.get() {
            engine.retry_selected();
        }
    }

    pub fn roots(&self) -> &VaultRoots {
        &self.roots
    }
    pub fn vault(
        &self,
        scope: MemoryScope,
        workspace: &MemoryWorkspace,
    ) -> MemoryResult<Arc<Vault>> {
        let (scope, root) = self.vault_location(scope, workspace)?;
        self.open_vault(scope, root, false)
    }
    pub fn vault_for_recall(
        &self,
        scope: MemoryScope,
        workspace: &MemoryWorkspace,
    ) -> MemoryResult<Option<Arc<Vault>>> {
        let (scope, root) = self.vault_location(scope, workspace)?;
        self.open_existing_vault(scope, root)
    }

    pub fn global_vault_for_recall(&self) -> MemoryResult<Option<Arc<Vault>>> {
        self.open_existing_vault(VaultScope::Global, self.roots.global.clone())
    }

    fn open_existing_vault(
        &self,
        scope: VaultScope,
        root: PathBuf,
    ) -> MemoryResult<Option<Arc<Vault>>> {
        if !root.try_exists()? {
            return Ok(None);
        }
        self.open_vault(scope, root, true).map(Some)
    }
    fn vault_location(
        &self,
        scope: MemoryScope,
        workspace: &MemoryWorkspace,
    ) -> MemoryResult<(VaultScope, PathBuf)> {
        let location = match scope {
            MemoryScope::Global => (VaultScope::Global, self.roots.global.clone()),
            MemoryScope::Project => {
                self.projects.verify_root(workspace.workspace_id, &workspace.root)?;
                (
                    VaultScope::Project { workspace_id: workspace.workspace_id },
                    VaultRoots::project(&workspace.root),
                )
            }
        };
        Ok(location)
    }
    pub fn global_vault(&self) -> MemoryResult<Arc<Vault>> {
        self.open_vault(VaultScope::Global, self.roots.global.clone(), false)
    }
    fn open_vault(
        &self,
        scope: VaultScope,
        root: PathBuf,
        recall: bool,
    ) -> MemoryResult<Arc<Vault>> {
        let root = crate::roots::normalize_root(&root)?;
        let key = cache_key(&root);
        if let Some(vault) = self.find_live(&key, scope)? {
            return Ok(vault);
        }
        Vault::open_with_access(
            root,
            scope,
            &self.roots.cache.join(format!("{key}.db")),
            recall,
            |vault| {
                if let Some(live) = self.find_live(&key, scope)? {
                    return Ok(live);
                }
                let verify_project = || {
                    if let VaultScope::Project { workspace_id } = scope {
                        let root = vault
                            .root()
                            .parent()
                            .ok_or(MemoryError::Invalid("project Vault parent"))?;
                        self.projects.verify_root(workspace_id, root)?;
                    }
                    Ok::<(), MemoryError>(())
                };
                verify_project()?;
                if vault.resume_project()
                    && let Err(error) = vault.reconcile()
                {
                    vault.suspend_project();
                    return Err(error);
                }
                let watcher = VaultWatcher::start(&vault)?;
                let mut live = self.live.lock().unwrap_or_else(|e| e.into_inner());
                // Recheck under the same lock that retires live Vaults.
                if let Err(error) = verify_project() {
                    vault.suspend_project();
                    return Err(error);
                }
                if let Some(engine) = self.semantic.get() {
                    engine.attach(&vault);
                    engine.start_if_enabled();
                }
                live.insert(key, LiveVault { vault: vault.clone(), _watcher: watcher });
                Ok(vault)
            },
        )
    }

    fn find_live(&self, key: &str, scope: VaultScope) -> MemoryResult<Option<Arc<Vault>>> {
        let vault = self
            .live
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .get(key)
            .map(|live| live.vault.clone());
        if vault.as_ref().is_some_and(|vault| vault.scope() != scope) {
            return Err(MemoryError::Invalid("Vault already belongs to another scope"));
        }
        Ok(vault)
    }
    pub fn selector_scope(
        &self,
        selector: &MemorySelector,
        workspace: &MemoryWorkspace,
    ) -> MemoryResult<MemoryScope> {
        match selector {
            MemorySelector::Path { scope, .. } => Ok(*scope),
            MemorySelector::Id { id } => self.id_scope(*id, workspace),
        }
    }
    fn id_scope(&self, id: MemoryId, workspace: &MemoryWorkspace) -> MemoryResult<MemoryScope> {
        let mut found = None;
        for scope in [MemoryScope::Project, MemoryScope::Global] {
            let vault = self.vault(scope, workspace)?;
            if vault.lock().index.path_for_id(&id.to_string())?.is_some() {
                if found.is_some() {
                    return Err(MemoryError::Invalid(
                        "ID exists in both Vaults; use scope and path",
                    ));
                }
                found = Some(scope);
            }
        }
        found.ok_or(MemoryError::NotFound)
    }
}

/// The name a Vault's index and records have in the cache directory.
pub(crate) fn cache_key(root: &std::path::Path) -> String {
    blake3::hash(root.display().to_string().to_lowercase().as_bytes()).to_hex().to_string()
}

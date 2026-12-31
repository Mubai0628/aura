//! Workspace owns access and sends only lifecycle changes. Actual Vault IO runs off that path.
use super::*;
use std::{collections::BTreeSet, path::Path};

type ResolveProject = dyn Fn(WorkspaceId) -> Option<PathBuf> + Send + Sync;

#[derive(Default)]
pub(super) struct ProjectLifecycle {
    resolve: Mutex<Option<Arc<ResolveProject>>>,
    pending: Mutex<BTreeSet<WorkspaceId>>,
}

impl ProjectLifecycle {
    fn resolver(&self) -> Option<Arc<ResolveProject>> {
        self.resolve.lock().unwrap_or_else(|error| error.into_inner()).clone()
    }

    pub(super) fn verify_root(
        &self,
        workspace_id: WorkspaceId,
        selected: &Path,
    ) -> MemoryResult<()> {
        if let Some(resolve) = self.resolver() {
            let available = resolve(workspace_id).ok_or(MemoryError::Invalid(
                "project Vault unavailable while the Workspace is archived or offline",
            ))?;
            if available != selected
                && !std::fs::canonicalize(selected).is_ok_and(|actual| actual == available)
            {
                return Err(MemoryError::Invalid(
                    "Workspace location changed; refresh project Memory",
                ));
            }
        }
        Ok(())
    }
}

impl MemoryService {
    pub fn install_project_lifecycle(
        self: &Arc<Self>,
        resolve: impl Fn(WorkspaceId) -> Option<PathBuf> + Send + Sync + 'static,
    ) {
        *self.projects.resolve.lock().unwrap_or_else(|error| error.into_inner()) =
            Some(Arc::new(resolve));
        if let Some(engine) = self.semantic.get() {
            let memory = Arc::downgrade(self);
            engine.set_project_resumer(move || {
                memory.upgrade().is_some_and(|memory| memory.resume_one_project())
            });
            let memory = Arc::downgrade(self);
            engine.set_canvas_worker(move |budget| {
                memory
                    .upgrade()
                    .is_some_and(|memory| memory.advance_canvas_batch(budget).unwrap_or(false))
            });
        }
    }

    pub fn project_online_changed(&self, id: WorkspaceId, online: bool) {
        self.native_archive_changed();
        let mut pending = self.projects.pending.lock().unwrap_or_else(|error| error.into_inner());
        if online {
            pending.insert(id);
        } else {
            pending.remove(&id);
        }
        drop(pending);
        if !online {
            self.canvas.retire(id);
            let mut live = self.live.lock().unwrap_or_else(|error| error.into_inner());
            let retired = live
                .extract_if(.., |_, entry| {
                    entry.vault.scope() == (VaultScope::Project { workspace_id: id })
                })
                .map(|(_, entry)| {
                    entry.vault.suspend_project();
                    if let Some(engine) = self.semantic.get() {
                        engine.detach(&entry.vault);
                    }
                    entry
                })
                .collect::<Vec<_>>();
            drop(live);
            // Joining a retired watcher must not hold the live Vault registry.
            drop(retired);
        }
        if let Some(engine) = self.semantic.get() {
            engine.wake();
        }
    }

    fn resume_one_project(&self) -> bool {
        let id =
            self.projects.pending.lock().unwrap_or_else(|error| error.into_inner()).pop_first();
        let Some(id) = id else {
            return false;
        };
        if let Some(root) = self.projects.resolver().and_then(|resolve| resolve(id)) {
            let workspace = MemoryWorkspace { workspace_id: id, root };
            if matches!(
                self.vault_for_recall(MemoryScope::Project, &workspace),
                Err(MemoryError::ReadBusy)
            ) {
                self.projects.pending.lock().unwrap_or_else(|error| error.into_inner()).insert(id);
                return false;
            }
        }
        !self.projects.pending.lock().unwrap_or_else(|error| error.into_inner()).is_empty()
    }
}

use crate::recall::RecallFailure;
use crate::*;
use aura_domain_common::{UtcTimestamp, WorkspaceId};
use std::sync::Arc;
impl MemoryService {
    pub fn desktop_vault(
        &self,
        scope: MemoryScope,
        workspace: Option<&MemoryWorkspace>,
    ) -> MemoryResult<Arc<Vault>> {
        match scope {
            MemoryScope::Global => self.global_vault(),
            MemoryScope::Project => self.vault(
                scope,
                workspace
                    .ok_or(MemoryError::Invalid("select a workspace for its project Vault"))?,
            ),
        }
    }
    pub fn desktop_snapshot(
        &self,
        workspace: Option<&MemoryWorkspace>,
    ) -> MemoryResult<MemoryDesktopSnapshot> {
        let mut vaults = vec![self.desktop_status(self.global_vault()?.as_ref())?];
        if let Some(workspace) = workspace {
            let project = self.vault(MemoryScope::Project, workspace)?;
            vaults.push(self.desktop_status(&project)?);
        }
        Ok(MemoryDesktopSnapshot { schema_version: MemoryDesktopRevision::CURRENT, vaults })
    }

    pub fn desktop_status(&self, vault: &Vault) -> MemoryResult<MemoryVaultStatus> {
        let mut status = vault.desktop_status()?;
        status.weight_day_recovery = self.canvas.weight_day_recovery();
        let key = match vault.scope() {
            VaultScope::Global => None,
            VaultScope::Project { workspace_id } => Some(workspace_id),
        };
        let failures = self.recall_failures.lock().unwrap_or_else(|error| error.into_inner());
        status.last_recall_failure =
            failures.get(&key).cloned().or_else(|| vault.vector_coverage().failure);
        Ok(status)
    }

    pub fn record_recall(
        &self,
        workspace_id: WorkspaceId,
        checked: &[MemoryScope],
        failures: &[RecallFailure],
    ) {
        if checked.is_empty() && failures.is_empty() {
            return;
        }
        let key = |scope| (scope == MemoryScope::Project).then_some(workspace_id);
        let mut last = self.recall_failures.lock().unwrap_or_else(|error| error.into_inner());
        for &scope in checked {
            last.remove(&key(scope));
        }
        for failure in failures {
            last.insert(
                key(failure.scope),
                MemoryRecallFailure { code: failure.kind.code().into(), at: UtcTimestamp::now() },
            );
        }
    }
}
impl Vault {
    pub fn desktop_status(&self) -> MemoryResult<MemoryVaultStatus> {
        let status = self.status()?;
        let exists = self.lock().fs.exists()?;
        let mut recent_changes = self.history(None, 20)?;
        for event in &mut recent_changes {
            self.display_history_title(event);
        }
        Ok(MemoryVaultStatus {
            schema_version: MemoryDesktopRevision::CURRENT,
            scope: self.scope().scope(),
            directory: {
                let root = self.root();
                root.to_str().ok_or(MemoryError::Invalid("Vault directory encoding"))?;
                // Held in Windows' verbatim form; people read, and Explorer opens, the ordinary one.
                aura_domain_common::display_path(root)
            },
            directory_identity: if exists { self.fs.directory_identity().ok() } else { None },
            exists,
            valid: status.valid,
            invalid: status.invalid,
            rebuilding: status.rebuilding,
            watcher_error: status.watcher_error,
            recent_changes,
            last_recall_failure: None,
            weight_day_recovery: None,
        })
    }
}

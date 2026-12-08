use crate::{MemoryError, MemoryResult, Vault};
use std::{sync::atomic::Ordering, time::Duration};

const REBUILD_WAIT: Duration = Duration::from_secs(5);

pub(crate) struct IndexSync<'a>(&'a Vault);

impl Vault {
    pub(crate) fn begin_index_sync(&self, rebuild: bool) -> MemoryResult<Option<IndexSync<'_>>> {
        if rebuild {
            self.wait_for_index_sync(REBUILD_WAIT).map(Some)
        } else {
            let _transition = self.index_wait.0.lock().unwrap_or_else(|e| e.into_inner());
            Ok((!self.rebuilding.swap(true, Ordering::AcqRel)).then(|| IndexSync(self)))
        }
    }

    pub(crate) fn wait_for_index_sync(&self, timeout: Duration) -> MemoryResult<IndexSync<'_>> {
        let (transition, available) = &self.index_wait;
        let ready = transition.lock().unwrap_or_else(|e| e.into_inner());
        let (_transition, _) = available
            .wait_timeout_while(ready, timeout, |_| self.rebuilding.load(Ordering::Acquire))
            .unwrap_or_else(|e| e.into_inner());
        if self.rebuilding.swap(true, Ordering::AcqRel) {
            return Err(MemoryError::RebuildBusy);
        }
        Ok(IndexSync(self))
    }

    pub(crate) fn reserve_index_rebuild(&self) -> MemoryResult<IndexSync<'_>> {
        self.wait_for_index_sync(REBUILD_WAIT)
    }
}

impl Drop for IndexSync<'_> {
    fn drop(&mut self) {
        let (transition, available) = &self.0.index_wait;
        // The Vault state has already been released. Waiters take it after obtaining a permit.
        let _transition = transition.lock().unwrap_or_else(|e| e.into_inner());
        self.0.rebuilding.store(false, Ordering::Release);
        available.notify_all();
    }
}

#[cfg(test)]
#[test]
fn explicit_index_wait_can_time_out_and_never_releases_another_caller() {
    let root = tempfile::tempdir().expect("isolated Vault");
    let memory = crate::MemoryService::new(crate::VaultRoots::new(
        root.path().join("notes"),
        root.path().join("cache"),
    ));
    let vault = memory.global_vault().expect("open Vault");
    let first = vault.begin_index_sync(false).expect("reconcile").expect("claim");
    assert!(vault.begin_index_sync(false).expect("coalesce reconcile").is_none());
    assert!(matches!(vault.wait_for_index_sync(Duration::ZERO), Err(MemoryError::RebuildBusy)));
    drop(first);
    assert!(vault.wait_for_index_sync(Duration::ZERO).is_ok());
}

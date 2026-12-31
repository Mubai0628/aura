//! A desktop can leave an asynchronous request while its file publisher is still running.
//! Protect the reviewed session until that publisher has actually finished. After process
//! loss the sealed per-path plan, not this in-memory reservation, is the evidence.
use super::*;
use std::collections::BTreeSet;
use std::sync::Mutex;

static RESTORING: Mutex<BTreeSet<SessionId>> = Mutex::new(BTreeSet::new());

#[must_use]
pub struct FileRestoreClaim(SessionId);

impl FileRestoreClaim {
    /// Called on the Agent Store writer, alongside the last turn and queue checks.
    pub fn acquire(session: SessionId) -> StoreResult<Self> {
        if !RESTORING.lock().map_err(|_| Error::Conflict)?.insert(session) {
            return Err(Error::Invalid("agent.file_restore_in_progress"));
        }
        Ok(Self(session))
    }
    pub fn ensure_idle(session: SessionId) -> StoreResult<()> {
        if RESTORING.lock().map_err(|_| Error::Conflict)?.contains(&session) {
            return Err(Error::Invalid("agent.file_restore_in_progress"));
        }
        Ok(())
    }
}

impl Drop for FileRestoreClaim {
    fn drop(&mut self) {
        if let Ok(mut sessions) = RESTORING.lock() {
            sessions.remove(&self.0);
        }
    }
}

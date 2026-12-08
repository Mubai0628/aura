use std::sync::{Arc, atomic::Ordering};

use serde_json::json;

use super::{PersistenceCoordinator, PersistenceInner};
use crate::{diagnostics::append_persistence_log, projection_retention::retired_runtime};

impl PersistenceCoordinator {
    /// Ready may be published again after a reconnect. Run the cleanup only once.
    pub fn schedule_retired_projections_cleanup(&self) {
        if self.inner.projection_cleanup_scheduled.swap(true, Ordering::AcqRel) {
            return;
        }
        let owner = Arc::downgrade(&self.inner);
        if std::thread::Builder::new()
            .name("aura-retired-projections".to_owned())
            .spawn(move || {
                if let Some(inner) = owner.upgrade() {
                    match retired_runtime::after_ready(&Self { inner }) {
                        Ok((rows, keys)) => append_persistence_log(
                            "retired_projections_pruned",
                            json!({"outbox_rows": rows, "revision_keys": keys}),
                        ),
                        Err(_) => append_persistence_log(
                            "retired_projection_cleanup_deferred",
                            json!({"reason": "store_unavailable"}),
                        ),
                    }
                }
            })
            .is_err()
        {
            self.inner.projection_cleanup_scheduled.store(false, Ordering::Release);
            append_persistence_log(
                "retired_projection_cleanup_deferred",
                json!({"reason": "worker_unavailable"}),
            );
        }
    }
}

impl Drop for PersistenceInner {
    fn drop(&mut self) {
        // The writer closes admission and waits a bounded time for jobs already in flight.
        if !self.writer.health().joined {
            let _ = self.writer.shutdown(crate::writer::SHUTDOWN_JOIN_BUDGET);
        }
    }
}

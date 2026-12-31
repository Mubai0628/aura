//! Bounded read helpers executing on the read-only connection pool without acquiring the writer lock.
use super::*;

struct SnapshotGuard<'a> {
    connection: &'a Connection,
    active: bool,
}

impl Drop for SnapshotGuard<'_> {
    fn drop(&mut self) {
        if self.active {
            let _ = self.connection.execute_batch("ROLLBACK");
        }
    }
}

impl AgentStore {
    /// One bounded read returning `anyhow::Result`, executed on the reader pool when available.
    pub async fn read_anyhow<T, F>(self: &Arc<Self>, step: StoreStep, work: F) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> anyhow::Result<T> + Send + 'static,
    {
        self.read_on_pool(step, false, work).await
    }

    /// One bounded read that holds a deferred WAL snapshot transaction across all statements on a
    /// reader connection without acquiring the writer lock.
    pub async fn read_snapshot<T, F>(
        self: &Arc<Self>,
        step: StoreStep,
        work: F,
    ) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> anyhow::Result<T> + Send + 'static,
    {
        self.read_on_pool(step, true, work).await
    }

    async fn read_on_pool<T, F>(
        self: &Arc<Self>,
        step: StoreStep,
        snapshot: bool,
        work: F,
    ) -> anyhow::Result<T>
    where
        T: Send + 'static,
        F: FnOnce(&Connection) -> anyhow::Result<T> + Send + 'static,
    {
        let operation = step.operation;
        let readers = self.readers.clone();
        let journal = Arc::clone(&self.journal);
        let identity = step.identity();
        #[cfg(debug_assertions)]
        let hold = self.hold_slot();
        let counters = Arc::clone(&self.counters);
        let settle_owner = Arc::clone(self);
        let lane =
            if self.readers.is_some() { SyncSection::StoreRead } else { SyncSection::JournalRead };
        self.boundary.set_read_limit(aura_core_base::disk_pressure::read_limit());
        let _waiting = step.waited_for().then(aura_core_base::busy::wait_for_store);
        let admission = self
            .boundary
            .run_settled(
                lane,
                SyncSubject::new().request(step.identity()).method(operation),
                move || -> Result<T, SectionAnswer> {
                    #[cfg(debug_assertions)]
                    let _permit = hold.and_then(|barrier| {
                        barrier.arrive_identified(
                            aura_persistence::barrier::Point::WriterExecution,
                            HOLD_LABEL,
                            Some(&identity),
                        )
                    });
                    let lent = readers
                        .as_ref()
                        .and_then(|readers| readers.take().ok().map(|c| (readers, c)));
                    let on_reader = lent.is_some();
                    let result = match lent {
                        Some((readers, (number, connection))) => {
                            let value = {
                                let _lent = readers::Lent::to(number);
                                let begun = if snapshot && connection.is_autocommit() {
                                    connection
                                        .execute_batch("BEGIN DEFERRED")
                                        .map(|()| true)
                                        .map_err(|e| {
                                            SectionAnswer::of(anyhow::Error::new(
                                                PersistenceCoreError::from(e),
                                            ))
                                        })
                                } else {
                                    Ok(false)
                                };
                                match begun {
                                    Ok(active) => {
                                        let guard =
                                            SnapshotGuard { connection: &connection, active };
                                        let out = work(guard.connection).map_err(SectionAnswer::of);
                                        drop(guard);
                                        out
                                    }
                                    Err(err) => Err(err),
                                }
                            };
                            readers.put_back((number, connection));
                            value
                        }
                        None => {
                            let store = journal
                                .lock()
                                .map_err(|e| SectionAnswer::of(anyhow::Error::from(e)))?;
                            work(store.database.connection()).map_err(SectionAnswer::of)
                        }
                    };
                    if let Ok(mut counters) = counters.lock() {
                        if on_reader {
                            counters.reads_on_reader = counters.reads_on_reader.saturating_add(1);
                        } else {
                            counters.reads_on_writer = counters.reads_on_writer.saturating_add(1);
                        }
                    }
                    result
                },
                move |result: &Result<T, SectionAnswer>| match result {
                    Ok(_) => settle_owner.settle_success(StoreAccess::Read, None),
                    Err(SectionAnswer::Store(error)) => {
                        settle_owner.settle_failure(StoreAccess::Read, None, error);
                    }
                    Err(SectionAnswer::Owned(_)) => settle_owner.settle_owned(None),
                },
            )
            .await;
        match admission {
            BlockingAdmission::Completed(Ok(value)) => Ok(value),
            BlockingAdmission::Completed(Err(SectionAnswer::Store(error))) => {
                Err(anyhow::Error::new(self.failure(operation, step, error)))
            }
            BlockingAdmission::Completed(Err(SectionAnswer::Owned(error))) => Err(error),
            BlockingAdmission::Refused { waited_ms } => {
                self.bump(|counters| counters.refused = counters.refused.saturating_add(1));
                Err(anyhow::Error::new(StoreError::Refused { operation, waited_ms }))
            }
            BlockingAdmission::Unknown { waited_ms } => {
                self.bump(|counters| counters.unknown = counters.unknown.saturating_add(1));
                Err(anyhow::Error::new(StoreError::Unknown { operation, waited_ms, receipt: None }))
            }
        }
    }
}

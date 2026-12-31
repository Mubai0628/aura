//! Persist admitted compactions and their terminal receipts.
use super::*;

impl CompactionLifecycleSink for Execution {
    fn mark_attempt_running<'a>(
        &'a self,
        operation: &'a ContextCompactionOperationSpec,
        a: &'a PreparedCompactionModelAttempt,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            // Admission validated the request before any operation becomes visible in the store.
            let journal = Arc::clone(&self.app.execution.journal);
            let record = self.record.clone();
            let record_id = record.id;
            let source_content = self.source_content.clone();
            let manual = self.manual.clone();
            let snapshot = a.execution_snapshot.clone();
            let attempt_ordinal = a.attempt_ordinal;
            let sequence = operation.sequence;
            let run_id = self.record.agent_run_id;
            self.app
                .store
                .run_critical(
                    StoreStep::run(run_id, "agent.compaction.attempt_running"),
                    StoreAccess::Write,
                    move || {
                        journal
                            .lock()
                            .and_then(|mut journal| {
                                journal.database.unit_of_work(|tx| {
                                    let now = UtcTimestamp::now();
                                    if attempt_ordinal == 1 {
                                        store::begin(tx, &record, source_content.as_bytes())?;
                                        if let Some(manual) = &manual {
                                            aura_persistence_v2::context::manual_compaction::consume(
                                                tx,
                                                manual,
                                                Some(&record),
                                                now,
                                            )?;
                                        }
                                    }
                                    store::start_attempt(
                                        tx,
                                        record_id,
                                        &snapshot,
                                        CompactionModelAttemptRecord {
                                            source_context_snapshot_id: record_id,
                                            compaction_sequence: sequence,
                                            attempt_ordinal,
                                            attempt_context_snapshot_id: snapshot
                                                .context_snapshot_id,
                                            model_step_id: snapshot.model_step_id,
                                            model_execution_snapshot_id: snapshot.id,
                                            transport_attempt_id: None,
                                            state: CompactionModelAttemptState::Running,
                                            error_code: None,
                                            started_at: now,
                                            terminal_at: None,
                                        },
                                    )
                                })
                            })
                            .map_err(|e| anyhow::anyhow!(e.to_string()))
                    },
                )
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn mark_attempt_failed_for_retry<'a>(
        &'a self,
        f: &'a CompactionAttemptFailureCommit,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            let journal = Arc::clone(&self.app.execution.journal);
            let record_id = self.record.id;
            let agent_run_id = self.record.agent_run_id;
            let failure = f.clone();
            self.app
                .store
                .run_critical(
                    StoreStep::run(agent_run_id, "agent.compaction.fail_for_retry"),
                    StoreAccess::Write,
                    move || {
                        journal
                            .lock()
                            .and_then(|mut j| {
                                j.database.unit_of_work(|tx| {
                                    let a = failure.attempt.as_ref().ok_or(
                                        aura_persistence_core::PersistenceCoreError::Conflict,
                                    )?;
                                    store::fail_attempt_for_retry(
                                        tx,
                                        record_id,
                                        a.attempt_ordinal,
                                        failure.transport_attempt_id,
                                        Some(failure.error_code.clone()),
                                        UtcTimestamp::now(),
                                    )
                                })
                            })
                            .map_err(|e| anyhow::anyhow!(e.to_string()))
                    },
                )
                .await
                .map_err(|e| e.to_string())
        })
    }
    fn finish_operation<'a>(
        &'a self,
        f: &'a CompactionAttemptFailureCommit,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move { self.fail(f.clone()).await })
    }
    fn commit_completed<'a>(
        &'a self,
        c: &'a ValidatedCompactionCommit,
    ) -> Pin<Box<dyn Future<Output = Result<(), String>> + Send + 'a>> {
        Box::pin(async move {
            if self.cancel.is_cancelled()
                || !dependencies::visible(&self.record.background_sources, &self.source_access)
            {
                let cancelled = self.cancel.is_cancelled();
                let code = if cancelled {
                    "context.compaction_cancelled"
                } else {
                    "context.compaction_sources_changed"
                };
                self.fail(CompactionAttemptFailureCommit {
                    operation: c.operation.clone(),
                    attempt: Some(c.attempt.clone()),
                    state: if cancelled {
                        CompactionModelAttemptState::Cancelled
                    } else {
                        CompactionModelAttemptState::Failed
                    },
                    transport_attempt_id: Some(c.transport_attempt_id),
                    error_code: code.into(),
                    reason: None,
                })
                .await?;
                return Err(code.into());
            }
            let result = ContextReadCompactionResult {
                source_context_snapshot_id: self.record.id,
                sequence: self.record.sequence,
                historical_snapshot: c.parsed.historical_snapshot.clone(),
                active_turn_summary: c.parsed.active_turn_summary.clone(),
                structured_compaction: c.parsed.structured_compaction.clone(),
                source_span: self.record.source_span.clone(),
                anchor_manifest: self.record.anchors.clone(),
            };
            // Boundary: the completed-compaction commit is one bounded write.
            let journal = Arc::clone(&self.app.execution.journal);
            let record_id = self.record.id;
            let attempt_ordinal = c.attempt.attempt_ordinal;
            let transport_attempt_id = c.transport_attempt_id;
            let run_id = self.record.agent_run_id;
            self.app
                .store
                .run_critical(
                    StoreStep::run(run_id, "agent.compaction.commit_completed"),
                    StoreAccess::Write,
                    move || {
                        journal
                            .lock()
                            .and_then(|mut j| {
                                j.database.unit_of_work(|tx| {
                                    store::complete(
                                        tx,
                                        record_id,
                                        attempt_ordinal,
                                        transport_attempt_id,
                                        result,
                                        UtcTimestamp::now(),
                                    )
                                })
                            })
                            .map_err(|e| anyhow::anyhow!(e.to_string()))
                    },
                )
                .await
                .map_err(|e| e.to_string())
        })
    }
}
impl Execution {
    async fn fail(&self, f: CompactionAttemptFailureCommit) -> Result<(), String> {
        let journal = Arc::clone(&self.app.execution.journal);
        let record = self.record.clone();
        let agent_run_id = record.agent_run_id;
        // Boundary: the failure commit for this attempt is one bounded write.
        self.app
            .store
            .run_critical(
                StoreStep::run(agent_run_id, "agent.compaction.fail"),
                StoreAccess::Write,
                move || {
                    journal
                        .lock()
                        .and_then(|mut j| {
                            j.database.unit_of_work(|tx| {
                                let now = UtcTimestamp::now();
                                if let Some(a) = &f.attempt {
                                    store::finish_attempt(
                                        tx,
                                        record.id,
                                        a.attempt_ordinal,
                                        f.state,
                                        f.transport_attempt_id,
                                        Some(f.error_code.clone()),
                                        now,
                                    )?;
                                }
                                store::record_failure(tx, &record, &f.error_code, f.reason, now)
                            })
                        })
                        .map_err(|e| anyhow::anyhow!(e.to_string()))
                },
            )
            .await
            .map_err(|e| e.to_string())
    }
}

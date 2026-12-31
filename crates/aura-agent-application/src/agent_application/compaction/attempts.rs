use super::*;

impl CompactionAttemptFactory for Execution {
    fn prepare_attempt<'a>(
        &'a self,
        _: &'a ContextCompactionOperationSpec,
        ordinal: u8,
    ) -> Pin<
        Box<
            dyn Future<Output = Result<PreparedCompactionModelAttempt, CompactionExecutionFailure>>
                + Send
                + 'a,
        >,
    > {
        Box::pin(async move {
            let built: anyhow::Result<_> = async {
                anyhow::ensure!(!self.cancel.is_cancelled(), "context.compaction_cancelled");
                anyhow::ensure!(
                    dependencies::visible(&self.record.background_sources, &self.source_access),
                    "context.compaction_sources_changed"
                );
                let turn = self.app.turn_blocking(self.record.agent_run_id).await?;
                if turn.mode == AgentTaskMode::Goal {
                    // Boundary: the Goal budget guard is one bounded read; the section is
                    // entered from the compaction runtime's own awaitable callback.
                    let turn_task_id = turn.turn_task_id;
                    let run_id = self.record.agent_run_id;
                    self.app
                        .store
                        .read_anyhow(
                            StoreStep::run(run_id, "agent.compaction.goal_budget"),
                            move |db| {
                                anyhow::ensure!(
                                    !aura_persistence_v2::agent::work::goal(db, turn_task_id)?
                                        .budget_exhausted(),
                                    "agent.goal_budget_exhausted"
                                );
                                Ok(())
                            },
                        )
                        .await?;
                }
                let mut snapshot = self.template.clone();
                snapshot.id = ModelExecutionSnapshotId::new();
                snapshot.model_step_id = ModelStepId::new();
                snapshot.context_snapshot_id = ContextProjectionSnapshotId::new();
                snapshot.created_at = UtcTimestamp::now();
                self.prefix_attempt(&self.prefix, snapshot, ordinal)
            }
            .await;
            built.map_err(|error| CompactionExecutionFailure {
                code: error.to_string(),
                reason: None,
                retryable: false,
                side_effect_unknown: false,
            })
        })
    }

    fn prepare_tool_call_retry<'a>(
        &'a self,
        _: &'a ContextCompactionOperationSpec,
        failed: CompactionToolCallFailure<'a>,
        ordinal: u8,
    ) -> CompactionToolRetryFuture<'a> {
        Box::pin(async move {
            match self.tool_call_retry_attempt(failed.failed_attempt, failed.output, ordinal).await
            {
                Ok(Some(attempt)) => Some(Ok(attempt)),
                Ok(None) => {
                    aura_core_base::append_core_log(
                        "context.compaction.tool_retry_skipped",
                        serde_json::json!({
                            "compaction": self.record.id,
                            "source_step": self.record.source_step_id,
                            "reason": "ineligible_or_insufficient_room",
                        }),
                    );
                    None
                }
                Err(error) => {
                    aura_core_base::append_core_log(
                        "context.compaction.tool_retry_skipped",
                        serde_json::json!({
                            "compaction": self.record.id,
                            "source_step": self.record.source_step_id,
                            "reason": error.to_string(),
                        }),
                    );
                    None
                }
            }
        })
    }
}

//! Publish the command's unsent preview with the same transaction that completes it.
use super::*;

impl AgentApplication {
    pub(super) async fn finish_compaction_with_inspection(
        self: &Arc<Self>,
        draft: Box<PreparedContextDraft>,
        snapshot: &ModelExecutionSnapshot,
        unchanged_from: Option<ModelStepId>,
        reduction: Option<PromptInspectorReductionView>,
    ) -> anyhow::Result<bool> {
        use aura_persistence_v2::agent::{completion, inspector};

        let run_id = draft.context.snapshot.agent_run_id;
        let at = draft.context.snapshot.created_at;
        let mut view = draft.prompt_inspector;
        view.reduction = reduction;
        let mut preview = snapshot.clone();
        preview.context_snapshot_id = draft.context.context_snapshot_id;
        preview.created_at = at;
        preview.historical_tool_call_wire_bindings.clear();

        let journal = Arc::clone(&self.execution.journal);
        self.store
            .run_critical(
                StoreStep::run(run_id, "agent.compaction.finish_command"),
                StoreAccess::Write,
                move || {
                    Ok(journal.lock()?.database.unit_of_work(|tx| {
                        completion::finish_compaction_command(tx, preview.model_step_id, at, || {
                            if let Some(step) = unchanged_from
                                && let Some(previous) = inspector::frozen_projection(tx, step)?
                                && previous.session_id == view.session_id
                                && previous.model_profile_id == view.model_profile_id
                                && previous.budget.as_ref().is_some_and(|budget| {
                                    budget.runtime_effective_window_tokens
                                        == preview.runtime_effective_window_tokens
                                })
                            {
                                // A no-op publishes the same figures at the command's new time.
                                view.budget = previous.budget;
                                view.sections = previous.sections;
                                view.tools = previous.tools;
                                view.attachments = previous.attachments;
                                view.context_usage = previous.context_usage;
                                view.overflow = previous.overflow;
                            }
                            if let Some(budget) = &view.budget {
                                preview.request_options.effective_max_output_tokens =
                                    budget.output_reserve_tokens;
                            }
                            inspector::freeze_compaction_preview(tx, &view, &preview, at)
                        })
                    })?)
                },
            )
            .await
    }
}

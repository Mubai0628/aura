use super::{RecallAccess, Sources, *};
use aura_memory::recall::association_token_budget;

impl AgentApplication {
    pub(in crate::agent_application::context) async fn attach_association(
        &self,
        turn: &TurnTask,
        mut input: ContextPreparationInput,
        state: &Value,
        access: RecallAccess,
        compiler: &ContextPreparationCompiler<'_>,
        base: Box<PreparedContextDraft>,
    ) -> anyhow::Result<Box<PreparedContextDraft>> {
        let Some(task) = input
            .section_inputs
            .iter()
            .position(|s| s.kind == ContextSectionKind::CurrentTaskState)
        else {
            return Ok(base);
        };
        let budget = &base.context.snapshot.budget;
        let allowance = association_token_budget(
            budget.request_input_budget_tokens.saturating_sub(budget.estimated_input_tokens),
        );
        if allowance == 0 {
            return Ok(base);
        }
        let Some(mut recalled) = self.recall_sources(turn, &input, state, access).await else {
            return Ok(base);
        };

        let memory = self.execution.journal.memory();
        let session = turn.session_id;
        let workspace = turn.workspace_id;
        if !recalled.memory.is_empty() {
            match memory.recall_references(session, workspace, &recalled.memory) {
                Ok(numbers) => recalled.numbers = numbers,
                Err(error) => {
                    append_core_log(
                        "memory.recall_numbers_failed",
                        json!({"session_id":session,"error": error.to_string()}),
                    );
                    recalled.memory.clear();
                }
            }
        }

        // Only the request without association may trigger compaction or tool-result reduction.
        // Reject trials against that request's input budget so association cannot take output room.
        let slot = input.section_inputs[task].fragments.len();
        while let Some(fragment) = recalled.fragment(turn, access.notes) {
            let fragments = &mut input.section_inputs[task].fragments;
            fragments.truncate(slot);
            fragments.push(fragment);
            let mut trial = compiler.compile_for_inspection(input.clone())?;
            let trial_budget = &trial.context.snapshot.budget;
            let estimated = trial_budget.estimated_input_tokens;
            if trial_budget.effective_max_output_tokens >= budget.effective_max_output_tokens
                && estimated <= budget.request_input_budget_tokens
                && estimated.saturating_sub(budget.estimated_input_tokens) <= allowance
            {
                if !recalled.memory.is_empty()
                    && let Err(error) = memory.publish_recall_references(
                        session,
                        workspace,
                        &recalled.memory,
                        &recalled.numbers,
                    )
                {
                    append_core_log(
                        "memory.recall_numbers_failed",
                        json!({"session_id":session,"error": error.to_string()}),
                    );
                    recalled.memory.clear();
                    recalled.numbers.clear();
                    continue;
                }
                if let Some(section) = trial
                    .prompt_inspector
                    .sections
                    .iter_mut()
                    .find(|section| section.kind == ContextSectionKind::CurrentTaskState)
                {
                    let original = base
                        .prompt_inspector
                        .sections
                        .iter()
                        .find(|section| section.kind == ContextSectionKind::CurrentTaskState)
                        .map_or(0, |section| section.estimated_tokens);
                    section.association_tokens =
                        Some(section.estimated_tokens.saturating_sub(original));
                }
                return Ok(trial);
            }
            recalled.drop_lowest();
        }
        Ok(base)
    }
}

impl Sources {
    fn drop_lowest(&mut self) {
        // As before, the small set of relevant user quotations takes priority over note hits.
        if self.memory.pop().is_some() {
            self.numbers.pop();
        } else {
            self.historic.pop();
        }
    }

    fn fragment(&self, turn: &TurnTask, include_notes: bool) -> Option<ContextFragment> {
        if self.historic.is_empty() && self.memory.is_empty() {
            return None;
        }
        let mut historic = self.historic.iter().collect::<Vec<_>>();
        historic.sort_by_key(|hit| hit.at);
        let mut background = json!({"original_user_messages": historic});
        if include_notes {
            let mut notes =
                aura_memory::recall::association_note_fragments(&self.memory, &self.partners);
            for ((note, hit), reference) in notes.iter_mut().zip(&self.memory).zip(&self.numbers) {
                note["reference"] = json!(reference);
                if hit.associated {
                    note["origin"] = json!("关联带出");
                }
            }
            background["memory_notes"] = json!(notes);
        }
        Some(fragment(
            turn,
            RELATED_SOURCES,
            NetworkDataClass::WorkspaceSource,
            json!({"related_background": background}),
        ))
    }
}

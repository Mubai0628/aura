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
        if association_token_budget(
            budget.request_input_budget_tokens.saturating_sub(budget.estimated_input_tokens),
        ) == 0
        {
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
        let ordinary_continuation = input
            .tool_continuation_facts
            .as_ref()
            .is_some_and(|facts| facts.accepted_additions.is_empty());
        let slot = input.section_inputs[task].fragments.len();
        while let Some(fragment) = recalled.fragment(turn, access.notes) {
            let fragments = &mut input.section_inputs[task].fragments;
            fragments.truncate(slot);
            fragments.push(fragment);
            let mut trial = compiler.compile_for_inspection(input.clone())?;
            // A new leading fragment can invalidate native assistant records. Their
            // removal can make a larger prompt look cheaper. It is not spare space.
            if ordinary_continuation
                && !keeps_provider_history(
                    &base.context.snapshot.conversation_items,
                    &trial.context.snapshot.conversation_items,
                )
            {
                return Ok(base);
            }
            let state_tokens = |draft: &PreparedContextDraft| {
                draft
                    .prompt_inspector
                    .sections
                    .iter()
                    .find(|section| section.kind == ContextSectionKind::CurrentTaskState)
                    .map_or(0, |section| section.estimated_tokens)
            };
            let section_growth = state_tokens(&trial).saturating_sub(state_tokens(&base));
            if fits_association(
                budget,
                &trial.context.snapshot.budget,
                ordinary_continuation,
                section_growth,
            ) {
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
                    section.association_tokens = Some(section_growth);
                }
                return Ok(trial);
            }
            recalled.drop_lowest();
        }
        Ok(base)
    }
}

fn fits_association(
    base: &ContextBudgetSnapshot,
    trial: &ContextBudgetSnapshot,
    ordinary: bool,
    section_growth: u64,
) -> bool {
    if trial.effective_max_output_tokens < base.effective_max_output_tokens
        || trial.estimated_input_tokens > base.request_input_budget_tokens
    {
        return false;
    }
    // Removing the previously sent background for the base trial can invalidate
    // native records. Reinstating the same authorized background restores them.
    // Reserve that history first. Only the new material spends the smaller allowance.
    let restored = if ordinary {
        native_history_tokens(trial).saturating_sub(native_history_tokens(base))
    } else {
        0
    };
    let committed = base.estimated_input_tokens.saturating_add(restored);
    let allowance =
        association_token_budget(base.request_input_budget_tokens.saturating_sub(committed));
    let added = trial.estimated_input_tokens.saturating_sub(committed).max(section_growth);
    allowance > 0 && added <= allowance
}

fn keeps_provider_history(
    base: &[LogicalConversationItem],
    trial: &[LogicalConversationItem],
) -> bool {
    base.iter().enumerate().all(|(i, item)| {
        !matches!(item, LogicalConversationItem::Assistant { provider_history: Some(_), .. })
            || trial.get(i) == Some(item)
    })
}

impl Sources {
    fn drop_lowest(&mut self) {
        // Under tight budgets drop supplemental preferences first, then query-matched notes.
        if self.preferences.pop().is_some() {
            return;
        }
        if self.memory.pop().is_some() {
            self.numbers.pop();
        } else if self.historic.pop().is_none() {
            self.delivery_check = false;
        }
    }

    fn fragment(&self, turn: &TurnTask, include_notes: bool) -> Option<ContextFragment> {
        let include_prefs = include_notes && !self.preferences.is_empty();
        if !self.delivery_check
            && self.historic.is_empty()
            && self.memory.is_empty()
            && !include_prefs
        {
            return None;
        }
        let mut historic = self.historic.iter().collect::<Vec<_>>();
        historic.sort_by_key(|hit| hit.at);
        let mut background = json!({"original_user_messages": historic});
        if self.delivery_check {
            background["delivery_check"] = json!(
                "External delivery, release or handoff. Apply verified project requirements for the recipient, naming and sign-off. Check missing requirements when relevant and allowed. Do not invent a rule."
            );
        }
        if include_notes && !self.memory.is_empty() {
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
        if include_prefs {
            background["active_preferences"] = json!(
                self.preferences
                    .iter()
                    .map(|pref| json!({
                        "scope": pref.scope,
                        "path": pref.path,
                        "title": pref.title,
                        "rule": pref.rule,
                    }))
                    .collect::<Vec<_>>()
            );
        }
        Some(fragment(
            turn,
            RELATED_SOURCES,
            NetworkDataClass::WorkspaceSource,
            json!({"related_background": background}),
        ))
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_domain_common::EndpointId;
    use aura_model_domain::{
        LogicalProviderHistory, ModelApiFormat, ProviderHistoryData, ProviderToolCallReuseDomain,
    };

    #[test]
    fn restored_history_is_input_but_not_new_association_material() {
        let plain = ContextBudgetSnapshot {
            policy: CONTEXT_BUDGET_POLICY_V1.into(),
            runtime_effective_window_tokens: 540_000,
            estimated_input_tokens: 85_500,
            request_input_budget_tokens: 119_784,
            effective_max_output_tokens: 393_216,
            output_reserve_tokens: 393_216,
            safety_reserve_tokens: 27_000,
            item_estimates: Vec::new(),
        };
        let mut trial = plain.clone();
        trial.estimated_input_tokens += 3_858 + 437;
        trial.item_estimates.push(ContextItemEstimate {
            ordinal: 1,
            content_hash: ContentHash::sha256(b"retained"),
            estimated_tokens: 3_858,
            byte_length: 17_000,
            estimator: TokenEstimatorIdentity {
                estimator_id: "native_reasoning_v1".into(),
                estimator_version: 1,
                exactness: TokenEstimateExactness::Approximate,
            },
        });
        assert!(fits_association(&plain, &trial, true, 437));
        assert!(!fits_association(&plain, &trial, false, 437));
        assert!(!fits_association(&plain, &trial, true, 3_100));
        let mut no_gain = plain.clone();
        no_gain.item_estimates.clone_from(&trial.item_estimates);
        assert!(!fits_association(&no_gain, &trial, true, 437));
        let mut reduced = trial.clone();
        reduced.effective_max_output_tokens -= 1;
        assert!(!fits_association(&plain, &reduced, true, 437));
        trial.estimated_input_tokens = plain.request_input_budget_tokens + 1;
        assert!(!fits_association(&plain, &trial, true, 437));
    }

    #[test]
    fn optional_background_cannot_spend_tokens_recovered_by_losing_native_reasoning() {
        let assistant = LogicalConversationItem::Assistant {
            source_event_id: EventId::new(),
            content: None,
            content_hash: None,
            tool_calls: vec![],
            provider_history: Some(LogicalProviderHistory {
                reuse_domain: ProviderToolCallReuseDomain {
                    endpoint_id: EndpointId::new(),
                    endpoint_security_fingerprint: ContentHash::sha256(b"fixture"),
                    api_format: ModelApiFormat::OpenAiResponses,
                },
                model_name: "test-model".into(),
                data: ProviderHistoryData::Responses {
                    reasoning_items: vec![
                        json!({"type":"reasoning","encrypted_content":"x".repeat(400)}),
                    ],
                },
                reasoning_tokens: Some(120),
            }),
        };
        let mut lost = assistant.clone();
        let LogicalConversationItem::Assistant { provider_history, .. } = &mut lost else {
            unreachable!()
        };
        *provider_history = None;
        let original = std::slice::from_ref(&assistant);
        let shorter = std::slice::from_ref(&lost);
        assert!(!keeps_provider_history(original, shorter));
        assert!(keeps_provider_history(original, original));
        assert!(keeps_provider_history(shorter, original));
        let mut other = assistant.clone();
        let LogicalConversationItem::Assistant { source_event_id, .. } = &mut other else {
            unreachable!()
        };
        *source_event_id = EventId::new();
        assert!(!keeps_provider_history(original, &[other]));
    }
}

//! A transient service failure should not turn every subsequent tool call
//! into another long summary request while an ordinary request still fits.
use super::*;

pub(super) fn candidate(
    request: &CompactionRequest<'_>,
    input: &ContextPreparationInput,
) -> Option<ModelStep> {
    if request.manual.is_some()
        || request.force_rebuild
        || !request.missing_adopted.is_empty()
        || !matches!(request.step.continuation, AgentContinuation::ToolBatch { .. })
        || !input.tool_continuation_facts.as_ref()?.accepted_additions.is_empty()
    {
        return None;
    }
    Some(request.step.clone())
}

/// At the hard limit always try to make a summary, except on a transient
/// retry of the very same continuation that already failed to summarize.
/// A retry still reassembles from authorized sources and must pass the budget.
pub(super) fn defer(
    failure: &store::SummaryFailure,
    current: &ModelExecutionSnapshot,
    budget: &ContextBudgetSnapshot,
) -> bool {
    let prior = &failure.attempt;
    (budget.estimated_input_tokens <= budget.request_input_budget_tokens
        || failure.retrying_continuation)
        && super::super::transient::summary_outage(&failure.code)
        && prior.model_profile_id == current.model_profile_id
        && prior.provider_id == current.provider_id
        && prior.api_format == current.api_format
        && prior.model_name == current.model_name
        && prior.model_config_revision == current.model_config_revision
        && prior.runtime_effective_window_tokens == current.runtime_effective_window_tokens
        && prior.endpoint_id == current.endpoint_id
        && prior.endpoint_fingerprint == current.endpoint_fingerprint
        && prior.endpoint_config_revision == current.endpoint_config_revision
        && prior.credential_binding_fingerprint == current.credential_binding_fingerprint
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_context_fixtures::p06_prepared_context_fixture;

    #[test]
    fn context_pressure_cooldown_applies_only_to_repeated_work_on_the_failed_route() {
        let fixture = p06_prepared_context_fixture().expect("fixture");
        let current = fixture.execution_snapshot;
        let mut budget = fixture.prepared.context.snapshot.budget;
        let mut failure = store::SummaryFailure {
            code: "model_transport_streamidle_timeout".into(),
            attempt: current.clone(),
            retrying_continuation: false,
        };
        assert!(defer(&failure, &current, &budget));
        budget.estimated_input_tokens = budget.request_input_budget_tokens + 1;
        assert!(!defer(&failure, &current, &budget), "a different batch has hit the hard limit");
        failure.retrying_continuation = true;
        assert!(defer(&failure, &current, &budget));
        let mut changed = current.clone();
        changed.endpoint_id = EndpointId::new();
        assert!(!defer(&failure, &changed, &budget));
        changed = current.clone();
        changed.runtime_effective_window_tokens += 1;
        assert!(!defer(&failure, &changed, &budget));
        for code in ["internal_server_error", "model_transport_firstevent_timeout"] {
            failure.code = code.into();
            assert!(defer(&failure, &current, &budget));
        }
        for code in [
            "context.compaction_window_insufficient",
            "context.compaction_sources_changed",
            "context.compaction_cancelled",
        ] {
            failure.code = code.into();
            assert!(!defer(&failure, &current, &budget));
        }
    }
}

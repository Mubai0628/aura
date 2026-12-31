//! Authorize and issue a single frozen request. Only a validated receipt may replace history.
use super::*;

pub async fn execute_context_compaction<Factory, Caller, Sink, Facts>(
    operation: ContextCompactionOperationSpec,
    factory: &Factory,
    caller: &Caller,
    sink: &Sink,
    authorization_facts: &Facts,
) -> ContextCompactionExecutionOutcome
where
    Factory: CompactionAttemptFactory,
    Caller: CompactionModelCaller,
    Sink: CompactionLifecycleSink,
    Facts: crate::ModelEgressAuthorizationFacts,
{
    if let Err(failure) = validate_compaction_operation(&operation) {
        return finish_without_attempt(operation, sink, failure, 0).await;
    }
    let mut attempt_ordinal: u8 = 1;
    let mut attempt = match factory.prepare_attempt(&operation, attempt_ordinal).await {
        Ok(attempt) => attempt,
        Err(failure) => {
            return finish_without_attempt(operation, sink, failure, 0).await;
        }
    };
    if let Err(failure) = validate_prepared_compaction_attempt(&operation, &attempt) {
        return finish_without_attempt(operation, sink, failure, 0).await;
    }
    if let Err(error) = crate::ModelEgressAuthorizer::new(authorization_facts)
        .validate(operation.session_id, operation.model_profile_id, &attempt.egress_manifest)
        .await
    {
        return finish_without_attempt(
            operation,
            sink,
            CompactionExecutionFailure {
                code: error.to_string(),
                reason: None,
                retryable: false,
                side_effect_unknown: false,
            },
            0,
        )
        .await;
    }
    if let Err(error_code) = sink.mark_attempt_running(&operation, &attempt).await {
        return ContextCompactionExecutionOutcome::PersistenceInterrupted { error_code };
    }

    loop {
        match caller.call(&attempt).await {
            CompactionModelCallTerminal::Completed { output, transport_attempt_id } => {
                match answer::usable_answer(&attempt, &output) {
                    Ok(parsed) => {
                        let completed = ValidatedCompactionCommit {
                            operation,
                            attempt,
                            transport_attempt_id,
                            parsed,
                        };
                        if let Err(error_code) = sink.commit_completed(&completed).await {
                            return ContextCompactionExecutionOutcome::PersistenceInterrupted {
                                error_code,
                            };
                        }
                        return ContextCompactionExecutionOutcome::Completed {
                            attempt_ordinal,
                            transport_attempt_id,
                        };
                    }
                    Err(failure) => {
                        let can_retry_tool_call = attempt_ordinal == 1
                            && attempt.shape == CompactionRequestShape::SessionPrefix
                            && failure.code == "context.compaction.model_output_invalid.tool_calls"
                            && !output.tool_calls.is_empty();
                        if can_retry_tool_call {
                            let next_ordinal = attempt_ordinal + 1;
                            let prepared = factory
                                .prepare_tool_call_retry(
                                    &operation,
                                    CompactionToolCallFailure {
                                        failed_attempt: &attempt,
                                        output: &output,
                                        transport_attempt_id,
                                    },
                                    next_ordinal,
                                )
                                .await;
                            if let Some(Ok(next_attempt)) = prepared
                                && validate_prepared_compaction_attempt(&operation, &next_attempt)
                                    .is_ok()
                                && crate::ModelEgressAuthorizer::new(authorization_facts)
                                    .validate(
                                        operation.session_id,
                                        operation.model_profile_id,
                                        &next_attempt.egress_manifest,
                                    )
                                    .await
                                    .is_ok()
                            {
                                let retry_commit = CompactionAttemptFailureCommit {
                                    operation: operation.clone(),
                                    attempt: Some(attempt),
                                    state: CompactionModelAttemptState::Failed,
                                    transport_attempt_id: Some(transport_attempt_id),
                                    error_code: failure.code.clone(),
                                    reason: failure.reason,
                                };
                                if let Err(error_code) =
                                    sink.mark_attempt_failed_for_retry(&retry_commit).await
                                {
                                    return ContextCompactionExecutionOutcome::PersistenceInterrupted {
                                        error_code,
                                    };
                                }
                                if let Err(error_code) =
                                    sink.mark_attempt_running(&operation, &next_attempt).await
                                {
                                    return ContextCompactionExecutionOutcome::PersistenceInterrupted {
                                        error_code,
                                    };
                                }
                                attempt = next_attempt;
                                attempt_ordinal = next_ordinal;
                                continue;
                            }
                        }
                        let commit = CompactionAttemptFailureCommit {
                            operation: operation.clone(),
                            attempt: Some(attempt),
                            state: CompactionModelAttemptState::Failed,
                            transport_attempt_id: Some(transport_attempt_id),
                            error_code: failure.code.clone(),
                            reason: failure.reason,
                        };
                        return finish_with_attempt(commit, sink, failure, attempt_ordinal).await;
                    }
                }
            }
            CompactionModelCallTerminal::Failed { error_code, transport_attempt_id, retryable } => {
                let failure = CompactionExecutionFailure {
                    code: error_code.clone(),
                    reason: None,
                    retryable,
                    side_effect_unknown: false,
                };
                let commit = CompactionAttemptFailureCommit {
                    operation: operation.clone(),
                    attempt: Some(attempt),
                    state: CompactionModelAttemptState::Failed,
                    transport_attempt_id,
                    error_code,
                    reason: None,
                };
                return finish_with_attempt(commit, sink, failure, attempt_ordinal).await;
            }
            CompactionModelCallTerminal::Cancelled { error_code, transport_attempt_id } => {
                let commit = CompactionAttemptFailureCommit {
                    operation,
                    attempt: Some(attempt),
                    state: CompactionModelAttemptState::Cancelled,
                    transport_attempt_id,
                    error_code: error_code.clone(),
                    reason: None,
                };
                if let Err(error_code) = sink.finish_operation(&commit).await {
                    return ContextCompactionExecutionOutcome::PersistenceInterrupted {
                        error_code,
                    };
                }
                return ContextCompactionExecutionOutcome::Cancelled {
                    error_code,
                    completed_attempts: attempt_ordinal,
                };
            }
            CompactionModelCallTerminal::UnknownSideEffect { error_code, transport_attempt_id } => {
                let failure = CompactionExecutionFailure {
                    code: error_code.clone(),
                    reason: None,
                    retryable: false,
                    side_effect_unknown: true,
                };
                let commit = CompactionAttemptFailureCommit {
                    operation,
                    attempt: Some(attempt),
                    state: CompactionModelAttemptState::UnknownSideEffect,
                    transport_attempt_id: Some(transport_attempt_id),
                    error_code,
                    reason: None,
                };
                return finish_with_attempt(commit, sink, failure, attempt_ordinal).await;
            }
        }
    }
}

fn validate_compaction_operation(
    operation: &ContextCompactionOperationSpec,
) -> Result<(), CompactionExecutionFailure> {
    let source_refs = operation
        .anchor_manifest
        .anchors
        .iter()
        .map(|anchor| anchor.source_ref.clone())
        .collect::<Vec<_>>();
    if operation.sequence == 0
        || operation.output_character_limit == 0
        || operation.source_span.start_sequence > operation.source_span.end_sequence
        || operation.source_span.source_refs != source_refs
        || canonical_json_v1_sha256(&operation.anchor_manifest.anchors)
            .map_or(true, |hash| hash != operation.anchor_manifest.manifest_hash)
    {
        return Err(CompactionExecutionFailure {
            code: "context.compaction.operation_invalid".to_owned(),
            reason: None,
            retryable: false,
            side_effect_unknown: false,
        });
    }
    Ok(())
}

async fn finish_without_attempt<Sink: CompactionLifecycleSink>(
    operation: ContextCompactionOperationSpec,
    sink: &Sink,
    failure: CompactionExecutionFailure,
    completed_attempts: u8,
) -> ContextCompactionExecutionOutcome {
    let commit = CompactionAttemptFailureCommit {
        operation,
        attempt: None,
        state: CompactionModelAttemptState::Failed,
        transport_attempt_id: None,
        error_code: failure.code.clone(),
        reason: failure.reason,
    };
    if let Err(error_code) = sink.finish_operation(&commit).await {
        return ContextCompactionExecutionOutcome::PersistenceInterrupted { error_code };
    }
    ContextCompactionExecutionOutcome::Failed { failure, completed_attempts }
}

async fn finish_with_attempt<Sink: CompactionLifecycleSink>(
    commit: CompactionAttemptFailureCommit,
    sink: &Sink,
    failure: CompactionExecutionFailure,
    completed_attempts: u8,
) -> ContextCompactionExecutionOutcome {
    if let Err(error_code) = sink.finish_operation(&commit).await {
        return ContextCompactionExecutionOutcome::PersistenceInterrupted { error_code };
    }
    ContextCompactionExecutionOutcome::Failed { failure, completed_attempts }
}

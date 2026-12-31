use super::*;

pub(super) fn cancel_interrupted_model_operations(
    persistence: &PersistenceCoordinator,
) -> Result<(), aura_persistence::PersistenceError> {
    persistence.cancel_interrupted_memory_embedding_attempts()?;
    let recovery = persistence.configuration_transport_recovery_snapshot()?;
    for degradation in &recovery.historical_integrity_degradations {
        aura_core_base::append_core_log(
            "p05_historical_integrity_degradation",
            serde_json::json!({
                "migration_key": degradation.migration_key,
                "resolution": "legacy_indeterminate",
                "transport_attempt_id": degradation.transport_attempt_id,
                "discovery_run_id": degradation.discovery_run_id,
                "failure_id": degradation.failure_id,
                "discovery_failed_event_id": degradation.discovery_failed_event_id,
                "original_state": degradation.original_state,
                "source_schema_version": degradation.source_schema_version,
                "canonical_evidence_hash": degradation.canonical_evidence_hash,
                "reconciled_at": degradation.reconciled_at,
            }),
        );
    }
    let interrupted_attempts = recovery.runtime_safety_blockers;

    // Only an already-cancelled owner supplies enough durable evidence to
    // forward-cancel its legacy non-terminal Attempt. Every current active or
    // otherwise-terminal owner remains a RuntimeSafetyBlocker; startup must
    // not infer whether a DispatchPrepared-or-later request reached Provider.
    let mut safely_cancelled_attempts = Vec::new();
    for attempt in &interrupted_attempts {
        match &attempt.request_evidence.operation_context {
            TransportOperationContext::ModelDiscovery { discovery_run_id } => {
                let record = persistence.model_discovery_run(*discovery_run_id)?.ok_or_else(|| {
                    aura_persistence::PersistenceError::InvalidRequest(format!(
                        "non-terminal configuration transport attempt {} has no discovery owner",
                        attempt.id
                    ))
                })?;
                if record.endpoint_id != attempt.endpoint_id {
                    return Err(aura_persistence::PersistenceError::InvalidRequest(format!(
                        "non-terminal discovery transport attempt {} contradicts its owner",
                        attempt.id
                    )));
                }
                if record.state == ModelDiscoveryState::Cancelled {
                    safely_cancelled_attempts.push((attempt.clone(), record.correlation_id));
                } else {
                    return Err(aura_persistence::PersistenceError::InvalidRequest(format!(
                        "current discovery {} owns non-terminal runtime safety blocker {}",
                        record.id, attempt.id
                    )));
                }
            }
            TransportOperationContext::ModelAvailabilityTest {
                model_availability_test_id,
                model_profile_id,
            } => {
                let record = persistence
                    .model_availability_test(*model_availability_test_id)?
                    .ok_or_else(|| {
                        aura_persistence::PersistenceError::InvalidRequest(format!(
                            "non-terminal configuration transport attempt {} has no availability-test owner",
                            attempt.id
                        ))
                    })?;
                if record.endpoint_id != attempt.endpoint_id
                    || record.model_profile_id != *model_profile_id
                {
                    return Err(aura_persistence::PersistenceError::InvalidRequest(format!(
                        "non-terminal availability transport attempt {} contradicts its owner",
                        attempt.id
                    )));
                }
                if record.state == ModelAvailabilityTestState::Cancelled {
                    safely_cancelled_attempts.push((attempt.clone(), record.correlation_id));
                } else {
                    return Err(aura_persistence::PersistenceError::InvalidRequest(format!(
                        "current availability test {} owns non-terminal runtime safety blocker {}",
                        record.id, attempt.id
                    )));
                }
            }
            TransportOperationContext::AgentModelAttempt { .. }
            | TransportOperationContext::MemoryEmbedding { .. }
            | TransportOperationContext::MemoryEmbeddingTarget { .. }
            | TransportOperationContext::MemoryImport { .. } => {
                unreachable!(
                    "the P05 recovery query only includes discovery and availability attempts"
                )
            }
        }
    }

    // The owner is already durably Cancelled, so this write does not infer a
    // Provider result and only closes an incomplete cancellation sequence.
    for (interrupted, correlation_id) in &safely_cancelled_attempts {
        let mut cancelled = interrupted.clone();
        cancelled.state = TransportAttemptState::Cancelled;
        cancelled.finished_at = Some(aura_domain_common::UtcTimestamp::now());
        persistence.cancel_transport_attempt(
            *correlation_id,
            &cancelled,
            CancellationSource::CoreShutdown,
        )?;
    }

    for mut record in persistence.active_model_discovery_runs()? {
        for attempt in &safely_cancelled_attempts {
            if matches!(
                &attempt.0.request_evidence.operation_context,
                TransportOperationContext::ModelDiscovery { discovery_run_id }
                    if *discovery_run_id == record.id
            ) && !record.transport_attempt_ids.contains(&attempt.0.id)
            {
                record.transport_attempt_ids.push(attempt.0.id);
            }
        }
        let expected = record.revision;
        record.revision = Revision::new(expected.value().checked_add(1).ok_or_else(|| {
            aura_persistence::PersistenceError::InvalidRequest(
                "model discovery revision exhausted during restart recovery".to_owned(),
            )
        })?);
        record.state = ModelDiscoveryState::Cancelled;
        record.outcome = None;
        record.cancellation_reason = Some(ModelOperationCancellationReason::ApplicationRestarted);
        record.result = None;
        record.failure_id = None;
        record.provider_error = None;
        record.finished_at = Some(aura_domain_common::UtcTimestamp::now());
        persistence.transition_model_discovery_run(
            expected,
            &record,
            Some(ModelDiscoveryTerminalEventContext::Cancelled {
                cancelled_by: ModelOperationCancellationReason::ApplicationRestarted,
            }),
            Vec::new(),
        )?;
    }
    for mut record in persistence.active_model_availability_tests()? {
        for attempt in &safely_cancelled_attempts {
            if matches!(
                &attempt.0.request_evidence.operation_context,
                TransportOperationContext::ModelAvailabilityTest {
                    model_availability_test_id,
                    model_profile_id,
                } if *model_availability_test_id == record.id
                    && *model_profile_id == record.model_profile_id
            ) && !record.direct_transport_attempt_ids.contains(&attempt.0.id)
            {
                record.direct_transport_attempt_ids.push(attempt.0.id);
            }
        }
        let expected = record.revision;
        record.revision = Revision::new(expected.value().checked_add(1).ok_or_else(|| {
            aura_persistence::PersistenceError::InvalidRequest(
                "availability-test revision exhausted during restart recovery".to_owned(),
            )
        })?);
        record.state = ModelAvailabilityTestState::Cancelled;
        record.cancellation_reason = Some(ModelOperationCancellationReason::ApplicationRestarted);
        record.result = None;
        record.completed_at = Some(aura_domain_common::UtcTimestamp::now());
        persistence.transition_model_availability_test(
            expected,
            &record,
            Some(ModelOperationCancellationReason::ApplicationRestarted),
            Vec::new(),
        )?;
    }
    Ok(())
}

use aura_domain_common::{ErrorCode, UtcTimestamp};
use rusqlite::params;

use crate::{
    CredentialMutationJournalKind, CredentialMutationJournalRecord, CredentialMutationJournalState,
    MODEL_CONFIG_MUTATION_JOURNAL_KIND, ModelConfigCredentialChildPhase,
    ModelConfigCredentialMetadataCommit, ModelConfigMetadataCommit,
    ModelConfigMutationJournalPayload, ModelConfigMutationJournalRecord,
    ModelConfigMutationJournalState, PersistenceCoordinator, PersistenceError,
    coordinator::insert_event,
    model_binding::clear_prepared_session_model_bindings,
    model_config_journal::{
        MODEL_CONFIG_RESOURCE_ID, MODEL_CONFIG_RESOURCE_KIND, model_config_journal_state_name,
        valid_model_config_journal_transition,
    },
    model_credential::{
        commit_new_configured_model_credential_slot, insert_model_credential_slot,
        load_credential_journal, mark_model_credential_delete_pending,
        validate_credential_projection_drafts,
    },
    model_projection::insert_model_projections,
    mutation_journal::MutationJournalMetadataTransition,
    mutation_journal_header::{assert_current_mutation_lease_header, load_mutation_journal_header},
};

enum PathSegment<'a> {
    Key(&'a str),
    Index(usize),
}

/// Scans a JSON payload for forbidden secret-bearing field names without allocating
/// path strings unless a match is found.
pub(crate) fn first_forbidden_secret_path(value: &serde_json::Value) -> Option<String> {
    let mut stack = Vec::new();
    scan_forbidden_secret_path(value, &mut stack)
}

fn scan_forbidden_secret_path<'a>(
    value: &'a serde_json::Value,
    stack: &mut Vec<PathSegment<'a>>,
) -> Option<String> {
    match value {
        serde_json::Value::Object(values) => {
            for (key, child) in values {
                stack.push(PathSegment::Key(key));
                if is_forbidden_secret_key(key) {
                    return Some(format_secret_path(stack));
                }
                if let Some(found) = scan_forbidden_secret_path(child, stack) {
                    return Some(found);
                }
                stack.pop();
            }
            None
        }
        serde_json::Value::Array(values) => {
            for (index, child) in values.iter().enumerate() {
                stack.push(PathSegment::Index(index));
                if let Some(found) = scan_forbidden_secret_path(child, stack) {
                    return Some(found);
                }
                stack.pop();
            }
            None
        }
        _ => None,
    }
}

fn is_forbidden_secret_key(key: &str) -> bool {
    eq_normalized_key(key, "secret")
        || eq_normalized_key(key, "api_key")
        || eq_normalized_key(key, "authorization")
        || eq_normalized_key(key, "x_api_key")
        || eq_normalized_key(key, "staging_target")
}

fn eq_normalized_key(key: &str, expected: &str) -> bool {
    key.len() == expected.len()
        && key.bytes().zip(expected.bytes()).all(|(actual, target)| {
            let normalized = if actual == b'-' { b'_' } else { actual.to_ascii_lowercase() };
            normalized == target
        })
}

fn format_secret_path(stack: &[PathSegment<'_>]) -> String {
    let mut out = String::from("$");
    for segment in stack {
        match segment {
            PathSegment::Key(key) => {
                out.push('.');
                out.push_str(key);
            }
            PathSegment::Index(index) => {
                out.push('[');
                out.push_str(&index.to_string());
                out.push(']');
            }
        }
    }
    out
}

pub(crate) fn allows_empty_projection_drafts(
    state: Option<ModelConfigMutationJournalState>,
) -> bool {
    matches!(
        state,
        Some(
            ModelConfigMutationJournalState::MetadataCommitted
                | ModelConfigMutationJournalState::CleanupPending
                | ModelConfigMutationJournalState::Completed
                | ModelConfigMutationJournalState::Aborted
        )
    )
}

fn strip_bundle_candidate_values(bundle: &mut serde_json::Value) {
    if let Some(entries) = bundle
        .as_object_mut()
        .and_then(|value| value.get_mut("entries"))
        .and_then(serde_json::Value::as_array_mut)
    {
        for entry in entries {
            if let Some(candidate) = entry
                .as_object_mut()
                .and_then(|value| value.get_mut("candidate"))
                .and_then(serde_json::Value::as_object_mut)
            {
                candidate.insert("values".to_owned(), serde_json::json!({}));
            }
        }
    }
}

/// Drops bulky payload sections once they are durably committed or no longer needed.
/// `MetadataCommitted` keeps `prepared_config_bundle` so activation recovery can finish;
/// terminal `Completed` and `Aborted` states also replace each entry's `candidate.values`
/// with `{}` while preserving revision/event/result fields for validation and replay.
pub(crate) fn compact_payload_for_state(
    payload: &mut ModelConfigMutationJournalPayload,
    next_state: ModelConfigMutationJournalState,
) -> Result<Option<String>, PersistenceError> {
    match next_state {
        ModelConfigMutationJournalState::MetadataCommitted => {
            payload.projection_drafts.clear();
            Ok(Some(serde_json::to_string(payload)?))
        }
        ModelConfigMutationJournalState::Completed | ModelConfigMutationJournalState::Aborted => {
            payload.projection_drafts.clear();
            strip_bundle_candidate_values(&mut payload.prepared_config_bundle);
            Ok(Some(serde_json::to_string(payload)?))
        }
        _ => Ok(None),
    }
}

impl PersistenceCoordinator {
    /// Adopts the lease for an already-decoded model-config journal without re-reading
    /// `payload_json`.
    pub fn adopt_model_config_mutation_journal_record(
        &self,
        mut record: ModelConfigMutationJournalRecord,
    ) -> Result<ModelConfigMutationJournalRecord, PersistenceError> {
        let header = self.adopt_mutation_journal_lease_header(
            record.journal_id,
            MODEL_CONFIG_MUTATION_JOURNAL_KIND,
            MODEL_CONFIG_RESOURCE_KIND,
            MODEL_CONFIG_RESOURCE_ID.to_owned(),
        )?;
        record.owner_runtime_instance_id = header.owner_runtime_instance_id;
        record.lease_epoch = header.lease_epoch;
        record.updated_at = header.updated_at;
        Ok(record)
    }

    /// Transitions an already-decoded model-config journal without re-reading `payload_json`,
    /// compacting stored JSON when entering a terminal state.
    pub fn transition_model_config_mutation_journal_record(
        &self,
        mut record: ModelConfigMutationJournalRecord,
        expected_state: ModelConfigMutationJournalState,
        next_state: ModelConfigMutationJournalState,
        error_code: Option<ErrorCode>,
    ) -> Result<ModelConfigMutationJournalRecord, PersistenceError> {
        if record.state != expected_state
            || !valid_model_config_journal_transition(
                expected_state,
                next_state,
                record.payload.credential_child_phase(),
            )
        {
            return Err(PersistenceError::MutationJournalStateConflict);
        }
        let compacted_payload_json = compact_payload_for_state(&mut record.payload, next_state)?;
        let header = self.transition_mutation_journal_header(
            record.journal_id,
            MODEL_CONFIG_MUTATION_JOURNAL_KIND,
            model_config_journal_state_name(expected_state),
            model_config_journal_state_name(next_state),
            error_code,
            compacted_payload_json,
        )?;
        record.state = next_state;
        record.error_code = header.error_code;
        record.updated_at = header.updated_at;
        Ok(record)
    }

    /// Marks every frozen delete child non-resolvable using the caller's decoded parent
    /// record, avoiding a full `payload_json` reload.
    pub fn begin_model_config_credential_deletes_for_record(
        &self,
        parent: &ModelConfigMutationJournalRecord,
    ) -> Result<Vec<CredentialMutationJournalRecord>, PersistenceError> {
        if parent.state != ModelConfigMutationJournalState::ConfigPublished
            || parent.payload.credential_child_phase()
                != Some(ModelConfigCredentialChildPhase::AfterConfigPublish)
        {
            return Err(PersistenceError::MutationJournalStateConflict);
        }
        let parent_journal_id = parent.journal_id;
        let child_refs = parent.payload.credential_children.clone();
        let runtime_instance_id = self.runtime_instance_id();
        self.dispatch(move |connection| {
            let transaction = connection.transaction()?;
            let parent_header = load_mutation_journal_header(&transaction, parent_journal_id)?
                .ok_or(PersistenceError::MutationJournalNotFound)?;
            if parent_header.journal_kind != MODEL_CONFIG_MUTATION_JOURNAL_KIND
                || parent_header.state
                    != model_config_journal_state_name(
                        ModelConfigMutationJournalState::ConfigPublished,
                    )
            {
                return Err(PersistenceError::MutationJournalStateConflict);
            }
            assert_current_mutation_lease_header(
                &transaction,
                &parent_header,
                runtime_instance_id,
            )?;
            let now = UtcTimestamp::now();
            let mut children = Vec::with_capacity(child_refs.len());
            for child_ref in &child_refs {
                let generic =
                    load_mutation_journal_header(&transaction, child_ref.child_journal_id)?
                        .ok_or(PersistenceError::CredentialJournalNotFound)?;
                assert_current_mutation_lease_header(&transaction, &generic, runtime_instance_id)?;
                let child = load_credential_journal(&transaction, child_ref.child_journal_id)?
                    .ok_or(PersistenceError::CredentialJournalNotFound)?;
                if child.credential_id != child_ref.credential_id
                    || child.parent_journal_id != Some(parent_journal_id)
                    || child.journal_kind != CredentialMutationJournalKind::Delete
                {
                    return Err(PersistenceError::CredentialBindingMismatch);
                }
                mark_model_credential_delete_pending(&transaction, &child, now)?;
                children.push(
                    load_credential_journal(&transaction, child_ref.child_journal_id)?
                        .ok_or(PersistenceError::CredentialJournalNotFound)?,
                );
            }
            transaction.commit()?;
            Ok(children)
        })
    }

    /// Commits events, projections, credential slots and session-binding clears for an
    /// already-decoded journal while atomically clearing `projection_drafts` in SQLite.
    pub fn commit_model_config_mutation_metadata_record(
        &self,
        mut record: ModelConfigMutationJournalRecord,
    ) -> Result<ModelConfigMetadataCommit, PersistenceError> {
        let expected_state = match (record.state, record.payload.credential_children.is_empty()) {
            (ModelConfigMutationJournalState::ConfigPublished, true)
            | (ModelConfigMutationJournalState::CredentialMutationCompleted, false) => record.state,
            _ => return Err(PersistenceError::MutationJournalStateConflict),
        };
        let credential_slot_creations = record.payload.credential_slot_creations.clone();
        let session_binding_clears = record.payload.session_binding_clears.clone();
        let metadata_events = record.payload.metadata_events.clone();
        let projection_drafts = std::mem::take(&mut record.payload.projection_drafts);
        let compacted_payload_json = compact_payload_for_state(
            &mut record.payload,
            ModelConfigMutationJournalState::MetadataCommitted,
        )?;
        let commit = self.commit_mutation_journal_metadata_header_with(
            record.journal_id,
            MutationJournalMetadataTransition {
                journal_kind: MODEL_CONFIG_MUTATION_JOURNAL_KIND,
                expected_state: model_config_journal_state_name(expected_state),
                next_state: model_config_journal_state_name(
                    ModelConfigMutationJournalState::MetadataCommitted,
                ),
            },
            metadata_events,
            projection_drafts,
            compacted_payload_json,
            move |transaction| {
                let now = UtcTimestamp::now();
                for slot in &credential_slot_creations {
                    insert_model_credential_slot(transaction, slot, now)?;
                }
                clear_prepared_session_model_bindings(transaction, &session_binding_clears)?;
                Ok((Vec::new(), Vec::new()))
            },
        )?;
        record.state = ModelConfigMutationJournalState::MetadataCommitted;
        record.error_code = commit.header.error_code;
        record.updated_at = commit.header.updated_at;
        Ok(ModelConfigMetadataCommit {
            journal: record,
            event_row_ids: commit.event_row_ids,
            projection_changes: commit.projection_changes,
            projection_outbox_ids: commit.projection_outbox_ids,
        })
    }

    /// Commits a credential-bearing endpoint creation atomically while clearing
    /// `projection_drafts` in SQLite and avoiding a full `payload_json` reload.
    pub fn commit_model_config_with_credential_metadata_record(
        &self,
        mut parent: ModelConfigMutationJournalRecord,
    ) -> Result<ModelConfigCredentialMetadataCommit, PersistenceError> {
        if parent.state != ModelConfigMutationJournalState::CredentialMutationCompleted
            || parent.payload.credential_child_phase()
                != Some(ModelConfigCredentialChildPhase::BeforeConfigPublish)
            || parent.payload.credential_slot_creations.len() != 1
        {
            return Err(PersistenceError::MutationJournalStateConflict);
        }
        let child_id = parent
            .payload
            .credential_children
            .first()
            .map(|child| child.child_journal_id)
            .ok_or(PersistenceError::MutationJournalStateConflict)?;
        let parent_journal_id = parent.journal_id;
        let reserved_models_revision = parent.payload.reserved_models_revision;
        let slot = parent
            .payload
            .credential_slot_creations
            .first()
            .cloned()
            .ok_or(PersistenceError::CredentialRecordNotFound)?;
        let base_events = parent.payload.metadata_events.clone();
        let projection_drafts = std::mem::take(&mut parent.payload.projection_drafts);
        let compacted_payload_json = compact_payload_for_state(
            &mut parent.payload,
            ModelConfigMutationJournalState::MetadataCommitted,
        )?
        .ok_or(PersistenceError::MutationJournalStateConflict)?;
        let runtime_instance_id = self.runtime_instance_id();
        let (
            updated_at,
            credential_child,
            credential_record,
            event_row_ids,
            projection_changes,
            projection_outbox_ids,
        ) = self.dispatch(move |connection| {
            let transaction = connection.transaction()?;
            let parent_header = load_mutation_journal_header(&transaction, parent_journal_id)?
                .ok_or(PersistenceError::MutationJournalNotFound)?;
            assert_current_mutation_lease_header(
                &transaction,
                &parent_header,
                runtime_instance_id,
            )?;
            if parent_header.journal_kind != MODEL_CONFIG_MUTATION_JOURNAL_KIND
                || parent_header.state
                    != model_config_journal_state_name(
                        ModelConfigMutationJournalState::CredentialMutationCompleted,
                    )
            {
                return Err(PersistenceError::MutationJournalStateConflict);
            }
            let child_header = load_mutation_journal_header(&transaction, child_id)?
                .ok_or(PersistenceError::CredentialJournalNotFound)?;
            assert_current_mutation_lease_header(&transaction, &child_header, runtime_instance_id)?;
            let child = load_credential_journal(&transaction, child_id)?
                .ok_or(PersistenceError::CredentialJournalNotFound)?;
            if child.state != CredentialMutationJournalState::FinalCredentialWritten
                || Some(child.models_revision) != reserved_models_revision
            {
                return Err(PersistenceError::CredentialJournalStateConflict);
            }
            let now = UtcTimestamp::now();
            let atomic_group_id = parent_journal_id.to_string();
            let (credential_record, credential_event) =
                commit_new_configured_model_credential_slot(
                    &transaction,
                    &slot,
                    &child,
                    &atomic_group_id,
                    now,
                )?;
            let credential_status = credential_record.renderer_status()?;
            validate_credential_projection_drafts(
                &projection_drafts,
                slot.endpoint_id,
                &credential_status,
                child.models_revision,
            )?;

            let mut events = base_events;
            for event in &mut events {
                if event.atomic_group_id.as_ref().is_some_and(|group| group != &atomic_group_id) {
                    return Err(PersistenceError::InvalidRequest(
                        "model config event has a conflicting atomic group".to_owned(),
                    ));
                }
                event.atomic_group_id = Some(atomic_group_id.clone());
            }
            events.push(credential_event);
            let mut event_row_ids = Vec::with_capacity(events.len());
            for event in events {
                event_row_ids.push(insert_event(&transaction, &event)?);
            }
            let (projection_changes, projection_outbox_ids) =
                insert_model_projections(&transaction, runtime_instance_id, projection_drafts)?;

            let parent_changed = transaction.execute(
                "UPDATE mutation_journals
                 SET state='metadata_committed', error_code=NULL, payload_json=?1, updated_at=?2
                 WHERE journal_id=?3 AND journal_kind=?4
                   AND state='credential_mutation_completed'
                   AND owner_runtime_instance_id=?5 AND lease_epoch=?6",
                params![
                    compacted_payload_json,
                    now.to_string(),
                    parent_journal_id.to_string(),
                    MODEL_CONFIG_MUTATION_JOURNAL_KIND,
                    runtime_instance_id.to_string(),
                    i64::try_from(parent_header.lease_epoch).map_err(|_| {
                        PersistenceError::InvalidRequest(
                            "model config lease epoch exceeds SQLite range".to_owned(),
                        )
                    })?,
                ],
            )?;
            let child_changed = transaction.execute(
                "UPDATE mutation_journals
                 SET state='metadata_committed', error_code=NULL, updated_at=?1
                 WHERE journal_id=?2 AND journal_kind=?3
                   AND state='final_credential_written'
                   AND owner_runtime_instance_id=?4 AND lease_epoch=?5",
                params![
                    now.to_string(),
                    child_id.to_string(),
                    child_header.journal_kind,
                    runtime_instance_id.to_string(),
                    i64::try_from(child.lease_epoch).map_err(|_| {
                        PersistenceError::InvalidRequest(
                            "credential lease epoch exceeds SQLite range".to_owned(),
                        )
                    })?,
                ],
            )?;
            if parent_changed != 1 || child_changed != 1 {
                return Err(PersistenceError::MutationJournalStateConflict);
            }
            let credential_child = load_credential_journal(&transaction, child_id)?
                .ok_or(PersistenceError::CredentialJournalNotFound)?;
            transaction.commit()?;
            Ok((
                now,
                credential_child,
                credential_record,
                event_row_ids,
                projection_changes,
                projection_outbox_ids,
            ))
        })?;
        parent.state = ModelConfigMutationJournalState::MetadataCommitted;
        parent.error_code = None;
        parent.updated_at = updated_at;
        Ok(ModelConfigCredentialMetadataCommit {
            parent,
            credential_child,
            credential_record,
            event_row_ids,
            projection_changes,
            projection_outbox_ids,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::time::{Duration, Instant};

    use aura_domain_common::{
        CommandInvocationId, CorrelationId, CredentialId, MutationJournalId, Revision,
        RuntimeInstanceId, SessionId,
    };
    use aura_model_domain::{
        ModelExecutionReadinessView, ProviderCatalogProjection, ProviderCatalogState,
        SessionModelSelectorProjection,
    };

    use super::first_forbidden_secret_path;
    use crate::{
        MODEL_CONFIG_MUTATION_JOURNAL_SCHEMA_VERSION, ModelConfigCredentialChildOperation,
        ModelConfigCredentialChildPhase, ModelConfigCredentialChildRef,
        ModelConfigMutationJournalPayload, ModelConfigMutationJournalState, ModelProjectionDraft,
        PersistenceCoordinator, PersistenceOptions, PersistenceStartup, PersistentEventDraft,
        PrepareModelConfigMutationJournalResult,
    };

    fn start() -> (tempfile::TempDir, PersistenceCoordinator) {
        let directory = tempfile::tempdir().expect("temporary directory");
        let persistence = match PersistenceCoordinator::start(PersistenceOptions::new(
            directory.path().join("data/aura.db"),
            directory.path().join("data/artifacts"),
            RuntimeInstanceId::new(),
        ))
        .expect("start persistence")
        {
            PersistenceStartup::Ready(coordinator) => coordinator,
            PersistenceStartup::RecoveryRequired(recovery) => {
                panic!("unexpected recovery: {}", recovery.reason)
            }
        };
        (directory, persistence)
    }

    fn large_payload(
        journal_id: MutationJournalId,
        command_invocation_id: CommandInvocationId,
        correlation_id: CorrelationId,
        session_count: usize,
        padding_entries: usize,
    ) -> ModelConfigMutationJournalPayload {
        let mut padding = serde_json::Map::new();
        for index in 0..padding_entries {
            padding.insert(
                format!("m_{index}"),
                serde_json::json!({ "description": "x".repeat(1200) }),
            );
        }
        let mut drafts = Vec::with_capacity(session_count + 1);
        drafts.push(ModelProjectionDraft::ProviderCatalog(ProviderCatalogProjection {
            state: ProviderCatalogState::Unavailable,
            catalog_revision: None,
            catalog_content_hash: None,
            checked_at: None,
            last_successful_refresh_at: None,
            cards: Vec::new(),
            last_error_code: None,
            projection_revision: Revision::INITIAL,
        }));
        for _ in 0..session_count {
            drafts.push(ModelProjectionDraft::SessionModelSelector(
                SessionModelSelectorProjection {
                    session_id: SessionId::new(),
                    binding_revision: Revision::INITIAL,
                    selected_model_profile_id: None,
                    default_model_profile_id: None,
                    selected_model_execution_readiness: ModelExecutionReadinessView {
                        is_executable: false,
                        issue_code: None,
                    },
                    providers: Vec::new(),
                    endpoints: Vec::new(),
                    models: Vec::new(),
                    projection_revision: Revision::INITIAL,
                },
            ));
        }
        ModelConfigMutationJournalPayload {
            schema_version: MODEL_CONFIG_MUTATION_JOURNAL_SCHEMA_VERSION,
            command_invocation_id,
            correlation_id,
            prepared_config_bundle: serde_json::json!({
                "transaction_id": journal_id,
                "entries": [{
                    "module": "models",
                    "before_revision": 1,
                    "before_content_hash": "blake3:placeholder",
                    "candidate": {
                        "revision": 2,
                        "values": padding,
                    },
                }],
                "created_at": "2026-08-31T00:00:00Z",
            }),
            expected_models_revision: Revision::new(1),
            reserved_models_revision: Some(Revision::new(2)),
            expected_aura_revision: None,
            reserved_aura_revision: None,
            credential_children: vec![ModelConfigCredentialChildRef {
                credential_id: CredentialId::new(),
                child_journal_id: MutationJournalId::new(),
                phase: ModelConfigCredentialChildPhase::AfterConfigPublish,
                operation: ModelConfigCredentialChildOperation::Delete,
            }],
            credential_slot_creations: Vec::new(),
            session_binding_clears: Vec::new(),
            metadata_events: vec![PersistentEventDraft::system(
                "ModelProviderDeleted",
                correlation_id,
                serde_json::json!({"provider_id":"prv_test"}),
            )],
            projection_drafts: drafts,
            success_result: serde_json::json!({"value": {"deleted": true, "models_revision": "2"}}),
        }
    }

    fn payload_byte_len(directory: &tempfile::TempDir, journal_id: MutationJournalId) -> i64 {
        let connection =
            rusqlite::Connection::open(directory.path().join("data/aura.db")).expect("open db");
        connection
            .query_row(
                "SELECT LENGTH(payload_json) FROM mutation_journals WHERE journal_id=?1",
                [journal_id.to_string()],
                |row| row.get::<_, i64>(0),
            )
            .expect("read payload length")
    }

    #[test]
    fn zero_alloc_secret_scan_matches_nested_and_hyphenated_paths() {
        let clean = serde_json::json!({
            "a": [{ "ok": "value", "public_key": "safe" }],
            "b": { "nested": { "token_count": 4 } }
        });
        assert_eq!(first_forbidden_secret_path(&clean), None);

        let dirty = serde_json::json!({
            "entries": [
                { "safe": true },
                { "headers": { "X-Api-Key": "nope" } }
            ]
        });
        assert_eq!(
            first_forbidden_secret_path(&dirty).as_deref(),
            Some("$.entries[1].headers.X-Api-Key")
        );
    }

    #[test]
    fn metadata_commit_compacts_drafts_and_terminal_states_compact_bundle_values() {
        let (directory, persistence) = start();
        let command_id = CommandInvocationId::new();
        let journal_id = MutationJournalId::new();
        let correlation_id = CorrelationId::new();
        let payload = large_payload(journal_id, command_id, correlation_id, 40, 200);
        let original_bytes = serde_json::to_string(&payload).expect("encode").len() as i64;
        assert!(original_bytes > 200_000, "test payload must be large: {original_bytes}");
        let expected_children = payload.credential_children.clone();
        let expected_result = payload.success_result.clone();

        let started = Instant::now();
        let prepared = persistence
            .prepare_model_config_mutation_journal(journal_id, payload)
            .expect("prepare");
        let PrepareModelConfigMutationJournalResult::Prepared(record) = prepared else {
            panic!("expected Prepared");
        };
        let record =
            persistence.adopt_model_config_mutation_journal_record(*record).expect("adopt");
        let record = persistence
            .transition_model_config_mutation_journal_record(
                record,
                ModelConfigMutationJournalState::Prepared,
                ModelConfigMutationJournalState::ConfigPublished,
                None,
            )
            .expect("publish");
        let record = persistence
            .transition_model_config_mutation_journal_record(
                record,
                ModelConfigMutationJournalState::ConfigPublished,
                ModelConfigMutationJournalState::CredentialMutationCompleted,
                None,
            )
            .expect("credential completed");
        let committed = persistence
            .commit_model_config_mutation_metadata_record(record)
            .expect("commit metadata");
        assert!(committed.journal.payload.projection_drafts.is_empty());
        assert!(
            committed.journal.payload.prepared_config_bundle["entries"][0]["candidate"]["values"]
                .as_object()
                .is_some_and(|map| map.len() == 200),
            "MetadataCommitted must keep bundle values for activation recovery"
        );
        let reloaded_mid = persistence
            .model_config_mutation_journal_by_command(command_id)
            .expect("reload mid")
            .expect("mid journal");
        assert_eq!(reloaded_mid.state, ModelConfigMutationJournalState::MetadataCommitted);
        assert!(reloaded_mid.payload.projection_drafts.is_empty());

        let record = persistence
            .transition_model_config_mutation_journal_record(
                committed.journal,
                ModelConfigMutationJournalState::MetadataCommitted,
                ModelConfigMutationJournalState::CleanupPending,
                None,
            )
            .expect("cleanup pending");
        let completed = persistence
            .transition_model_config_mutation_journal_record(
                record,
                ModelConfigMutationJournalState::CleanupPending,
                ModelConfigMutationJournalState::Completed,
                None,
            )
            .expect("completed");
        let elapsed = started.elapsed();

        let terminal_bytes = payload_byte_len(&directory, journal_id);
        assert!(
            terminal_bytes < 16_384 && terminal_bytes * 10 < original_bytes,
            "expected compact terminal payload: {terminal_bytes} vs {original_bytes}"
        );
        assert!(
            elapsed < Duration::from_millis(2000),
            "fast journal lifecycle took too long: {elapsed:?}"
        );
        assert_eq!(completed.state, ModelConfigMutationJournalState::Completed);

        let replayed = persistence
            .model_config_mutation_journal_by_command(command_id)
            .expect("reload completed")
            .expect("completed journal");
        assert_eq!(replayed.state, ModelConfigMutationJournalState::Completed);
        assert_eq!(replayed.payload.success_result, expected_result);
        assert_eq!(replayed.payload.credential_children, expected_children);
        assert!(replayed.payload.projection_drafts.is_empty());
    }

    #[test]
    fn abort_compacts_payload_and_remains_decodable() {
        let (directory, persistence) = start();
        let command_id = CommandInvocationId::new();
        let journal_id = MutationJournalId::new();
        let payload = large_payload(journal_id, command_id, CorrelationId::new(), 20, 120);
        let original_bytes = serde_json::to_string(&payload).expect("encode").len() as i64;

        let PrepareModelConfigMutationJournalResult::Prepared(record) = persistence
            .prepare_model_config_mutation_journal(journal_id, payload)
            .expect("prepare")
        else {
            panic!("expected Prepared");
        };
        let aborted = persistence
            .transition_model_config_mutation_journal_record(
                *record,
                ModelConfigMutationJournalState::Prepared,
                ModelConfigMutationJournalState::Aborted,
                None,
            )
            .expect("abort");
        assert_eq!(aborted.state, ModelConfigMutationJournalState::Aborted);
        let terminal_bytes = payload_byte_len(&directory, journal_id);
        assert!(
            terminal_bytes < 16_384 && terminal_bytes * 10 < original_bytes,
            "expected compact aborted payload: {terminal_bytes} vs {original_bytes}"
        );
        let replayed = persistence
            .model_config_mutation_journal_by_command(command_id)
            .expect("reload aborted")
            .expect("aborted journal");
        assert_eq!(replayed.state, ModelConfigMutationJournalState::Aborted);
        assert!(replayed.payload.projection_drafts.is_empty());
    }
}

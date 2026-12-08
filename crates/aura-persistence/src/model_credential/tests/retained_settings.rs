use super::*;

#[test]
fn j_a_preserves_identity_and_separates_secret_revision_from_row_revision() {
    let directory = tempfile::tempdir().expect("temporary directory");
    let database_path = directory.path().join("data/aura.db");
    let coordinator = start(database_path.clone(), directory.path().join("data/artifacts"));
    let stored_settings = |commit: &crate::model_credential::ModelCredentialMetadataCommit| {
        let db = rusqlite::Connection::open(&database_path).expect("read committed database");
        let (id, revision, payload) = db
            .query_row(
                "SELECT outbox_id, revision, payload_json FROM projection_outbox
                 WHERE projection_kind='model_settings' ORDER BY outbox_id DESC LIMIT 1",
                [],
                |row| Ok((row.get::<_, i64>(0)?, row.get::<_, i64>(1)?, row.get::<_, String>(2)?)),
            )
            .expect("committed settings projection");
        assert!(commit.projection_outbox_ids.contains(&id));
        (revision, payload)
    };
    let endpoint_id = EndpointId::new();
    let credential_id = CredentialId::new();
    let binding = binding(credential_id);
    let created = coordinator
        .create_model_credential_slot(CreateModelCredentialSlot {
            credential_id,
            endpoint_id,
            binding: binding.clone(),
        })
        .expect("create stable slot");
    assert_eq!(created.state, ModelCredentialRecordState::Unconfigured);
    assert_eq!(created.row_revision, Revision::INITIAL);
    assert_eq!(created.last_committed_credential_revision, None);

    let configure = coordinator
        .prepare_model_credential_write(PrepareModelCredentialWrite {
            command_invocation_id: CommandInvocationId::new(),
            endpoint_id,
            credential_id,
            credential_slot: ModelCredentialSlot::ApiKey,
            expected_row_revision: ExpectedRevision::new(1),
            intent: ModelCredentialWriteIntent::Configure,
            binding: binding.clone(),
            models_revision: Revision::new(7),
            correlation_id: CorrelationId::new(),
        })
        .expect("prepare configure");
    let PrepareModelCredentialWriteResult::Prepared(configure) = configure else {
        panic!("new configure command must create a Journal");
    };
    assert_eq!(configure.journal_kind, CredentialMutationJournalKind::Configure);
    assert_eq!(configure.reserved_credential_revision, Some(CredentialRevision::INITIAL));
    assert!(configure.staging_credential_ref().is_ok());
    assert!(
        coordinator
            .credential_for_model_transport(
                credential_id,
                CredentialRevision::INITIAL,
                &binding.credential_binding_fingerprint,
            )
            .is_err(),
        "a live mutation lease must block new model requests"
    );
    advance_final_written(&coordinator, configure.journal_id);
    let configured_status = aura_model_domain::EndpointCredentialStatus {
        endpoint_id,
        slot_name: ModelCredentialSlot::ApiKey,
        credential_id,
        state: EndpointCredentialState::Configured,
        active_credential_revision: Some(CredentialRevision::INITIAL),
        last_committed_credential_revision: Some(CredentialRevision::INITIAL),
        row_revision: Revision::new(2),
        error_code: None,
    };
    let committed = coordinator
        .commit_credential_mutation_metadata(
            configure.journal_id,
            credential_projection_plan(endpoint_id, Revision::new(7), configured_status),
        )
        .expect("commit configure metadata");
    assert_eq!(
        committed.credential_record.last_committed_credential_revision,
        Some(CredentialRevision::INITIAL)
    );
    assert_eq!(committed.credential_record.row_revision, Revision::new(2));
    let configured_projection = stored_settings(&committed);
    finish_cleanup(&coordinator, configure.journal_id);
    assert_eq!(
        coordinator
            .credential_for_model_transport(
                credential_id,
                CredentialRevision::INITIAL,
                &binding.credential_binding_fingerprint,
            )
            .expect("resolve configured credential")
            .credential_ref,
        binding.credential_ref
    );

    let replacement = coordinator
        .prepare_model_credential_write(PrepareModelCredentialWrite {
            command_invocation_id: CommandInvocationId::new(),
            endpoint_id,
            credential_id,
            credential_slot: ModelCredentialSlot::ApiKey,
            expected_row_revision: ExpectedRevision::new(2),
            intent: ModelCredentialWriteIntent::Replace,
            binding: binding.clone(),
            models_revision: Revision::new(7),
            correlation_id: CorrelationId::new(),
        })
        .expect("prepare replacement");
    let PrepareModelCredentialWriteResult::Prepared(replacement) = replacement else {
        panic!("new replace command must create a Journal");
    };
    let credential_revision_two =
        CredentialRevision::new(Revision::new(2)).expect("credential revision two");
    assert_eq!(replacement.journal_kind, CredentialMutationJournalKind::Replace);
    assert_eq!(replacement.reserved_credential_revision, Some(credential_revision_two));
    advance_final_written(&coordinator, replacement.journal_id);
    let replacement_status = aura_model_domain::EndpointCredentialStatus {
        endpoint_id,
        slot_name: ModelCredentialSlot::ApiKey,
        credential_id,
        state: EndpointCredentialState::Configured,
        active_credential_revision: Some(credential_revision_two),
        last_committed_credential_revision: Some(credential_revision_two),
        row_revision: Revision::new(3),
        error_code: None,
    };
    let replaced = coordinator
        .commit_credential_mutation_metadata(
            replacement.journal_id,
            credential_projection_plan(endpoint_id, Revision::new(7), replacement_status),
        )
        .expect("commit replacement metadata");
    let replaced_projection = stored_settings(&replaced);
    finish_cleanup(&coordinator, replacement.journal_id);

    let clear = coordinator
        .prepare_model_credential_clear(PrepareModelCredentialClear {
            command_invocation_id: CommandInvocationId::new(),
            endpoint_id,
            credential_id,
            credential_slot: ModelCredentialSlot::ApiKey,
            expected_row_revision: ExpectedRevision::new(3),
            models_revision: Revision::new(7),
            correlation_id: CorrelationId::new(),
        })
        .expect("prepare clear");
    let PrepareModelCredentialClearResult::Prepared(clear) = clear else {
        panic!("configured credential must produce a clear journal");
    };
    assert_eq!(clear.reserved_credential_revision, None);
    advance_final_written(&coordinator, clear.journal_id);
    let cleared_status = aura_model_domain::EndpointCredentialStatus {
        endpoint_id,
        slot_name: ModelCredentialSlot::ApiKey,
        credential_id,
        state: EndpointCredentialState::Cleared,
        active_credential_revision: None,
        last_committed_credential_revision: Some(credential_revision_two),
        row_revision: Revision::new(4),
        error_code: None,
    };
    let cleared = coordinator
        .commit_credential_mutation_metadata(
            clear.journal_id,
            credential_projection_plan(endpoint_id, Revision::new(7), cleared_status),
        )
        .expect("commit clear metadata");
    assert_eq!(cleared.credential_record.credential_id, credential_id);
    assert_eq!(
        cleared.credential_record.last_committed_credential_revision,
        Some(credential_revision_two)
    );
    assert_eq!(cleared.credential_record.row_revision, Revision::new(4));
    let cleared_projection = stored_settings(&cleared);
    finish_cleanup(&coordinator, clear.journal_id);
    assert!(
        coordinator
            .credential_for_model_transport(
                credential_id,
                credential_revision_two,
                &binding.credential_binding_fingerprint,
            )
            .is_err(),
        "cleared credentials must invalidate existing model channel authorization"
    );

    let repeated_clear = coordinator
        .prepare_model_credential_clear(PrepareModelCredentialClear {
            command_invocation_id: CommandInvocationId::new(),
            endpoint_id,
            credential_id,
            credential_slot: ModelCredentialSlot::ApiKey,
            expected_row_revision: ExpectedRevision::new(4),
            models_revision: Revision::new(7),
            correlation_id: CorrelationId::new(),
        })
        .expect("repeated clear");
    let PrepareModelCredentialClearResult::NoChange(status) = repeated_clear else {
        panic!("repeated clear must be a no-op");
    };
    assert_eq!(status.credential_id, credential_id);
    assert_eq!(status.state, EndpointCredentialState::Cleared);
    assert_eq!(status.last_committed_credential_revision, Some(credential_revision_two));

    drop(coordinator);
    let connection = rusqlite::Connection::open(database_path).expect("open database");
    let event_count = connection
        .query_row(
            "SELECT COUNT(*) FROM events
             WHERE event_type IN (
                'ModelEndpointCredentialConfigured',
                'ModelEndpointCredentialCleared'
             )",
            [],
            |row| row.get::<_, i64>(0),
        )
        .expect("event count");
    assert_eq!(event_count, 3);
    let outbox_payloads = connection
        .prepare(
            "SELECT payload_json FROM projection_outbox
             WHERE projection_kind='model_settings' ORDER BY outbox_id",
        )
        .expect("prepare outbox")
        .query_map([], |row| row.get::<_, String>(0))
        .expect("query outbox")
        .collect::<Result<Vec<_>, _>>()
        .expect("outbox payloads");
    assert_eq!(outbox_payloads.as_slice(), std::slice::from_ref(&cleared_projection.1));
    let rendered = [configured_projection, replaced_projection, cleared_projection];
    assert_eq!(rendered.each_ref().map(|(revision, _)| *revision), [1, 2, 3]);
    for (_, payload) in rendered {
        let lowered = payload.to_ascii_lowercase();
        for forbidden in [
            "credential_ref",
            "wincred",
            "final_target",
            "binding_fingerprint",
            "secret",
            "journal",
        ] {
            assert!(!lowered.contains(forbidden), "Renderer projection leaked {forbidden}");
        }
    }
}

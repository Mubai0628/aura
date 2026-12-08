#![allow(clippy::unwrap_used)]

use crate::support;
use aura_agent_domain::AgentTaskMode;
use aura_domain_common::TransportAttemptId;
use aura_model_domain::{TransportAttemptState, TransportOperationContext};
use aura_persistence_core::{StoreResult, record};
use aura_persistence_v2::{V2Store, agent::plugin_session, model, session_purge};
use rusqlite::params;
use serde_json::json;

#[test]
fn request_evidence_is_shared_only_with_the_byte_identical_attempt_of_that_snapshot() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let snapshot = model::step_snapshot(store.database.connection(), fixture.step.model_step_id)
        .expect("model snapshot");
    let mut equal =
        aura_contract_schema::canonical_fixture().unwrap().models.transport_attempt.unwrap();
    equal.id = TransportAttemptId::new();
    equal.state = TransportAttemptState::Completed;
    equal.request_evidence.adapter.api_format = snapshot.api_format;
    equal.request_evidence.operation_context = TransportOperationContext::AgentModelAttempt {
        model_step_id: snapshot.model_step_id,
        model_execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
    };
    let mut different = equal.clone();
    different.id = TransportAttemptId::new();
    different.request_evidence.body_byte_length += 1;
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            model::record_request(tx, snapshot.id, &equal.request_evidence, fixture.at)?;
            model::insert_transport(tx, snapshot.id, &equal)?;
            model::insert_transport(tx, snapshot.id, &different)?;
            Ok(())
        })
        .unwrap();
    let db = store.database.connection();
    assert_eq!(
        model::request_evidence(db, snapshot.id).unwrap(),
        Some(equal.request_evidence.clone())
    );
    assert_eq!(model::agent_transport::attempt(db, equal.id).unwrap(), equal);
    assert_eq!(model::agent_transport::attempt(db, different.id).unwrap(), different);

    let event: Option<i64> = db
        .query_row(
            "SELECT json_extract(payload,'$.aura_model_evidence') FROM events
         WHERE kind='model.request_evidence' AND owner=?1",
            [snapshot.id.to_string()],
            |row| row.get(0),
        )
        .unwrap();
    assert!(event.is_some(), "fresh evidence should be referenced by its row id");
    let reference = |id: TransportAttemptId| -> i64 {
        db.query_row(
            "SELECT json_extract(payload,'$.request_evidence.aura_model_evidence') FROM transport_attempts WHERE id=?1",
            [id.to_string()],
            |row| row.get(0),
        ).unwrap()
    };
    assert_eq!(event.unwrap(), reference(equal.id));
    assert_ne!(event.unwrap(), reference(different.id));
}

#[test]
fn updating_an_inline_attempt_uses_the_raw_revision_and_preserves_its_evidence() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let snapshot =
        model::step_snapshot(store.database.connection(), fixture.step.model_step_id).unwrap();
    let mut attempt =
        aura_contract_schema::canonical_fixture().unwrap().models.transport_attempt.unwrap();
    attempt.id = TransportAttemptId::new();
    attempt.state = TransportAttemptState::QueuedForEndpoint;
    attempt.started_at = fixture.at;
    attempt.finished_at = None;
    attempt.first_byte_at = None;
    attempt.first_model_event_at = None;
    attempt.failure_id = None;
    attempt.raw_stream_artifact_id = None;
    attempt.endpoint_id = snapshot.endpoint_id;
    attempt.endpoint_fingerprint = snapshot.endpoint_fingerprint.clone();
    attempt.request_evidence.adapter.api_format = snapshot.api_format;
    attempt.request_evidence.operation_context = TransportOperationContext::AgentModelAttempt {
        model_step_id: snapshot.model_step_id,
        model_execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
    };
    let original = format!(" \n{} ", record::encode(&attempt).unwrap());
    store
        .database
        .connection()
        .execute(
            "INSERT INTO transport_attempts VALUES(?1,?2,?3,1,?4)",
            params![
                attempt.id.to_string(),
                snapshot.id.to_string(),
                record::encode(&attempt.state).unwrap(),
                original
            ],
        )
        .unwrap();
    assert_eq!(
        model::agent_transport::attempt(store.database.connection(), attempt.id).unwrap(),
        attempt
    );
    store
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::agent::recovery::interrupt(
                tx,
                fixture.turn.agent_run_id,
                "fixture closed",
                true,
                fixture.at,
            )
        })
        .expect("recovery uses the stored JSON instead of a regenerated value for the comparison");
    let actual = model::agent_transport::attempt(store.database.connection(), attempt.id).unwrap();
    assert_eq!(actual.state, TransportAttemptState::Failed);
    assert_eq!(actual.request_evidence, attempt.request_evidence);
}

#[test]
fn plugin_tools_keep_the_provider_binding_and_call_order_when_evidence_is_packed() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    fixture.admit(&mut store, vec![("fs.write", json!({})), ("fs.read", json!({}))]);
    let events = plugin_session::events(
        store.database.connection(),
        fixture.turn.session_id,
        0,
        plugin_session::EVENTS_WINDOW,
    )
    .unwrap();
    let seen: Vec<String> = events
        .events
        .into_iter()
        .filter_map(|entry| match entry.event {
            aura_agent_domain::PluginSessionEventKind::ToolCall { tool, .. } => Some(tool),
            _ => None,
        })
        .collect();
    assert_eq!(seen, ["fs.write", "fs.read"]);
}

#[test]
fn purge_removes_only_the_evidence_whose_last_reference_was_in_that_session() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let first = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let second = support::Fixture::new_in_workspace(&mut store, AgentTaskMode::Normal, "C:/other");
    first.admit(&mut store, vec![("fs.read", json!({}))]);
    second.admit(&mut store, vec![("fs.read", json!({}))]);
    let attempt = |store: &mut V2Store, fixture: &support::Fixture| {
        let db = store.database.connection();
        let snapshot = model::step_snapshot(db, fixture.step.model_step_id).unwrap();
        let mut attempt =
            aura_contract_schema::canonical_fixture().unwrap().models.transport_attempt.unwrap();
        attempt.id = TransportAttemptId::new();
        attempt.request_evidence = model::request_evidence(db, snapshot.id).unwrap().unwrap();
        store
            .database
            .unit_of_work(|tx| model::insert_transport(tx, snapshot.id, &attempt))
            .unwrap();
        attempt
    };
    let removed = attempt(&mut store, &first);
    let kept = attempt(&mut store, &second);
    session_purge::purge_now(&mut store.database, |db| {
        session_purge::plan_session(db, first.turn.session_id)
    })
    .unwrap();
    let db = store.database.connection();
    let counts = |table: &str| {
        db.query_row(&format!("SELECT count(*) FROM {table}"), [], |row| row.get::<_, i64>(0))
            .unwrap()
    };
    assert_eq!(counts("model_evidence_frames"), 1);
    assert_eq!(counts("model_event_evidence"), 1);
    assert_eq!(counts("model_attempt_evidence"), 1);
    assert!(model::agent_transport::attempt(db, removed.id).is_err());
    assert_eq!(model::agent_transport::attempt(db, kept.id).unwrap(), kept);
    assert_eq!(
        db.query_row("SELECT count(*) FROM pragma_foreign_key_check", [], |row| row
            .get::<_, i64>(0))
            .unwrap(),
        0
    );
}

#[test]
fn a_missing_or_corrupt_evidence_reference_is_a_storage_error() {
    for damage in [
        "UPDATE model_evidence_frames SET codec=9",
        "UPDATE model_evidence_frames SET frame=X'FF'",
        "DELETE FROM model_event_evidence",
        "PRAGMA foreign_keys=OFF; DELETE FROM model_evidence_frames;",
    ] {
        let root = tempfile::tempdir().unwrap();
        let mut store = V2Store::create(&root.path().join("v2")).unwrap();
        let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
        fixture.admit(&mut store, vec![("fs.read", json!({}))]);
        let db = store.database.connection();
        let snapshot = model::step_snapshot(db, fixture.step.model_step_id).unwrap();
        assert!(model::request_evidence(db, snapshot.id).unwrap().is_some());
        db.execute_batch(damage).unwrap();
        assert!(model::request_evidence(db, snapshot.id).is_err(), "{damage}");
    }
}

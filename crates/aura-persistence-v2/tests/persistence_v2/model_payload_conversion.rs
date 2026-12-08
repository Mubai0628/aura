#![allow(clippy::unwrap_used)]

use crate::support::Fixture;
use aura_agent_domain::AgentTaskMode;
use aura_domain_common::{ArtifactId, EventId, TransportAttemptId};
use aura_model_domain::{TransportAttemptState, TransportOperationContext};
use aura_persistence_core::{StoreResult, artifact, event, record, storage_frame};
use aura_persistence_v2::{V2Store, model};
use rusqlite::{Connection, params};
use serde_json::json;

const MANIFEST: &str = "application/vnd.aura.model-egress-manifest+json";

#[test]
fn predecessor_keeps_mixed_records_and_retries_an_uncommitted_conversion_batch() {
    let root = tempfile::tempdir().unwrap();
    let dir = root.path().join("v2");
    let mut store = V2Store::create(&dir).unwrap();
    let fixture = Fixture::new(&mut store, AgentTaskMode::Normal);
    let snapshot =
        model::step_snapshot(store.database.connection(), fixture.step.model_step_id).unwrap();
    let mut completed =
        aura_contract_schema::canonical_fixture().unwrap().models.transport_attempt.unwrap();
    completed.id = TransportAttemptId::new();
    completed.state = TransportAttemptState::Completed;
    completed.request_evidence.adapter.api_format = snapshot.api_format;
    completed.request_evidence.operation_context = TransportOperationContext::AgentModelAttempt {
        model_step_id: snapshot.model_step_id,
        model_execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
    };
    let mut pending = completed.clone();
    pending.id = TransportAttemptId::new();
    pending.state = TransportAttemptState::QueuedForEndpoint;
    pending.finished_at = None;
    let request_event = EventId::new();
    let event_id = request_event.to_string();
    let raw_evidence =
        record::encode(&serde_json::to_value(&completed.request_evidence).unwrap()).unwrap();
    let attempt_raw = |value: &aura_model_domain::TransportAttemptRecord| {
        let mut envelope = serde_json::to_value(value).unwrap();
        envelope["request_evidence"] = json!("evidence placeholder");
        format!(
            " \n{}\n  ",
            record::encode(&envelope).unwrap().replacen(
                "\"evidence placeholder\"",
                &raw_evidence,
                1
            )
        )
    };
    let completed_raw = attempt_raw(&completed);
    let pending_raw = attempt_raw(&pending);
    let manifest = ArtifactId::new();
    let manifest_bytes = format!("{{ \n\"sample\": \"{}\" \n}}\n", "mixed 中文 ".repeat(800));
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            event::append(
                tx,
                &event::EventDraft {
                    id: request_event,
                    owner: &snapshot.id.to_string(),
                    kind: "model.request_evidence",
                    version: 1,
                    payload: &serde_json::to_value(&completed.request_evidence).unwrap(),
                    at: fixture.at,
                },
                "model",
            )?;
            for (attempt, raw) in [(&completed, &completed_raw), (&pending, &pending_raw)] {
                tx.execute(
                    "INSERT INTO transport_attempts VALUES (?1,?2,?3,1,?4)",
                    params![
                        attempt.id.to_string(),
                        snapshot.id.to_string(),
                        record::encode(&attempt.state)?,
                        raw
                    ],
                )?;
            }
            artifact::put(tx, manifest, "example", MANIFEST, manifest_bytes.as_bytes(), fixture.at)
        })
        .unwrap();
    assert_eq!(read_event(&store, &event_id), raw_evidence);

    let model_sql = include_str!("../../src/model.sql")
        .split_once("\nCREATE TABLE model_evidence_frames")
        .unwrap()
        .0;
    let digest = blake3::hash(format!("{model_sql}\n").as_bytes()).to_hex().to_string();
    let db = store.database.connection();
    db.execute_batch(
        "DROP TABLE model_event_evidence; DROP TABLE model_attempt_evidence;
         DROP TABLE model_evidence_frames; DROP TABLE model_packed_manifests;
         DROP TABLE model_payload_conversion;",
    )
    .unwrap();
    db.execute("UPDATE v2_schema_metadata SET digest=?1 WHERE owner='model'", [digest]).unwrap();
    let trigger = update_guard(db);
    let version: i64 = db.pragma_query_value(None, "user_version", |row| row.get(0)).unwrap();
    assert_eq!(version, 1);
    drop(store);

    let mut store = V2Store::open(&dir).unwrap();
    let read = |store: &V2Store, id| {
        model::agent_transport::attempt(store.database.connection(), id).unwrap()
    };
    assert_eq!(
        model::request_evidence(store.database.connection(), snapshot.id).unwrap(),
        Some(completed.request_evidence.clone())
    );
    assert_eq!(read(&store, completed.id), completed);
    let reader = aura_persistence_core::open_reader(&store.database_path()).unwrap();
    let prepare = || model::conversion::Batch::prepare(&reader).unwrap();
    store
        .database
        .connection()
        .execute_batch(
            "CREATE TEMP TRIGGER refuse_conversion_commit BEFORE INSERT ON model_payload_conversion
         BEGIN SELECT RAISE(ABORT, 'fixture commit refusal'); END;",
        )
        .unwrap();
    assert!(prepare().unwrap().apply(&mut store).is_err());
    let db = store.database.connection();
    assert_eq!(read_event(&store, &event_id), raw_evidence);
    assert_eq!(update_guard(db), trigger);
    assert_eq!(
        db.query_row("SELECT count(*) FROM model_evidence_frames", [], |row| row.get::<_, i64>(0))
            .unwrap(),
        0,
    );
    db.execute_batch("DROP TRIGGER refuse_conversion_commit").unwrap();
    assert_eq!(prepare().unwrap().apply(&mut store).unwrap().converted, 1);
    assert_eq!(read(&store, completed.id), completed, "packed event, inline attempt");
    while let Some(batch) = prepare() {
        assert_eq!(batch.apply(&mut store).unwrap().retained_inline, 0);
    }
    let db = store.database.connection();
    assert_eq!(update_guard(db), trigger);
    assert_eq!(db.pragma_query_value(None, "user_version", |row| row.get::<_, i64>(0)).unwrap(), 1);
    assert_eq!(read(&store, completed.id), completed);
    assert_eq!(read(&store, pending.id), pending);
    assert_eq!(
        read_attempt(db, pending.id),
        pending_raw,
        "conversion leaves a live legacy attempt alone"
    );
    let (id, codec, length, bytes): (i64, i64, i64, Vec<u8>) = db.query_row(
        "SELECT f.id, f.codec, f.raw_length, f.frame FROM model_evidence_frames f
         JOIN model_event_evidence e ON e.evidence_id=f.id
         JOIN model_attempt_evidence a ON a.evidence_id=f.id WHERE e.event_id=?1 AND a.attempt_id=?2",
        params![event_id, completed.id.to_string()],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
    ).unwrap();
    let unpacked = storage_frame::decode(codec, &bytes, length as usize).unwrap();
    assert_eq!(unpacked, raw_evidence.as_bytes());
    assert_eq!(
        read_attempt(db, completed.id).replacen(
            &format!("{{\"aura_model_evidence\":{id}}}"),
            &raw_evidence,
            1
        ),
        completed_raw
    );
    assert_eq!(artifact::read(db, manifest, "example").unwrap(), manifest_bytes.as_bytes());
    assert!(artifact::read(db, manifest, "other").is_err());
    assert_eq!(
        artifact::identity(db, manifest, "example").unwrap().hex,
        blake3::hash(manifest_bytes.as_bytes()).to_hex().as_str()
    );
    let logical_length = db
        .query_row(
            "SELECT m.raw_length FROM model_packed_manifests m
         JOIN artifacts a ON a.object_hash=m.object_hash WHERE a.id=?1",
            [manifest.to_string()],
            |row| row.get::<_, i64>(0),
        )
        .unwrap();
    assert_eq!(logical_length, manifest_bytes.len() as i64);
}

fn update_guard(db: &Connection) -> String {
    db.query_row("SELECT sql FROM sqlite_master WHERE name='immutable_event_update'", [], |row| {
        row.get(0)
    })
    .unwrap()
}

fn read_event(store: &V2Store, id: &str) -> String {
    store
        .database
        .connection()
        .query_row("SELECT payload FROM events WHERE event_id=?1", [id], |row| row.get(0))
        .unwrap()
}

fn read_attempt(db: &Connection, id: TransportAttemptId) -> String {
    db.query_row("SELECT payload FROM transport_attempts WHERE id=?1", [id.to_string()], |row| {
        row.get(0)
    })
    .unwrap()
}

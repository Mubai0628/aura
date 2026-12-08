//! Deleting a conversation deletes the journal of the memory organizing its turns asked for. That
//! model step is not one of the conversation's runs: it is reached through the model execution
//! snapshot it was given under the conversation, and its events name the conversation only in
//! their payload. Another conversation's organizing stays.
#![allow(clippy::unwrap_used)]

use aura_domain_common::{ModelExecutionSnapshotId, ModelStepId, SessionId, WorkspaceId};
use aura_persistence_v2::{V2Store, session_purge};
use rusqlite::{Connection, params};

const AT: &str = "2026-11-28T00:00:00Z";

/// A conversation with one memory organizing step: its snapshot under the conversation, then the
/// step's opening and closing events.
fn organized(db: &Connection, workspace: WorkspaceId) -> (SessionId, String) {
    let session = SessionId::new();
    db.execute(
        "INSERT INTO sessions VALUES(?1,?2,'整理过的会话','idle',?3,?3)",
        params![session.to_string(), workspace.to_string(), AT],
    )
    .unwrap();
    let (snapshot, step) = (ModelExecutionSnapshotId::new(), ModelStepId::new().to_string());
    db.execute(
        "INSERT INTO model_execution_snapshots(id,session_id,endpoint_id,profile_id,payload) \
         VALUES(?1,?2,'endpoint','profile',?3)",
        params![
            snapshot.to_string(),
            session.to_string(),
            format!(r#"{{"id":"{snapshot}","model_step_id":"{step}"}}"#)
        ],
    )
    .unwrap();
    for (kind, payload) in [
        (
            "model.memory_maintenance.opened",
            format!(r#"{{"session_id":"{session}","snapshot_id":"{snapshot}"}}"#),
        ),
        ("model.memory_maintenance.closed", r#"{"reason":"completed"}"#.to_owned()),
    ] {
        db.execute(
            "INSERT INTO events(event_id, owner, kind, version, payload, created_at) \
             VALUES(?1, ?2, ?3, 1, ?4, ?5)",
            params![format!("evt-{step}-{kind}"), step, kind, payload, AT],
        )
        .unwrap();
    }
    (session, step)
}

fn events_of(db: &Connection, owner: &str) -> i64 {
    db.query_row("SELECT count(*) FROM events WHERE owner=?1", [owner], |row| row.get(0)).unwrap()
}

#[test]
fn deleting_a_conversation_deletes_the_memory_organizing_it_asked_for() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let workspace = WorkspaceId::new();
    let ((deleted, gone), (_, stays)) = {
        let db = store.database.connection();
        db.execute(
            "INSERT INTO workspaces VALUES(?1,'工作区','D:\\Fixture','online',1,'{}')",
            [workspace.to_string()],
        )
        .unwrap();
        (organized(db, workspace), organized(db, workspace))
    };

    session_purge::purge_now(&mut store.database, |db| session_purge::plan_session(db, deleted))
        .expect("the conversation is purged");

    let db = store.database.connection();
    assert_eq!(events_of(db, &gone), 0, "the organizing step of the deleted conversation goes");
    assert_eq!(events_of(db, &stays), 2, "another conversation's organizing stays");
}

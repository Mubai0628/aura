//! Deleting a conversation deletes the collaboration rows that belong to it: its profile and the
//! profile generations of its turns, its own policies and its place in a team graph. Each points
//! at the conversation, and a purge keeps any row that something outside its plan points at, so a
//! row missing from the plan kept the conversation, and every row of it, in the store for good.
#![allow(clippy::unwrap_used)]

use aura_domain_common::{SessionId, WorkspaceId};
use aura_persistence_v2::{V2Store, session_purge};
use rusqlite::{Connection, params};

const AT: &str = "2026-11-28T00:00:00Z";

/// A conversation with a row in every collaboration table that names it as its own.
fn collaborating(db: &Connection, workspace: WorkspaceId, graph: &str) -> SessionId {
    let session = SessionId::new();
    let id = session.to_string();
    db.execute(
        "INSERT INTO sessions VALUES(?1,?2,'协作会话','idle',?3,?3)",
        params![id, workspace.to_string(), AT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_collaboration_profiles(session_id,revision,payload) VALUES(?1,1,'{}')",
        [&id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_collaboration_generations(id,source_run_id,session_id,base_revision,\
         state,payload,created_at,updated_at) VALUES(?1,?2,?3,0,'finished','{}',?4,?4)",
        params![format!("gen-{id}"), format!("run-{id}"), id, AT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_collaboration_session_policy(session_id,revision,payload,updated_at) \
         VALUES(?1,1,'{}',?2)",
        params![id, AT],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_collaboration_review_policy(session_id,revision,required) \
         VALUES(?1,1,0)",
        [&id],
    )
    .unwrap();
    db.execute(
        "INSERT INTO agent_collaboration_graph_members(session_id,graph_id) VALUES(?1,?2)",
        params![id, graph],
    )
    .unwrap();
    session
}

/// The `table.column`s that still hold `session`.
fn traces(db: &Connection, session: SessionId) -> Vec<String> {
    let mut found = Vec::new();
    for (table, column) in [
        ("sessions", "id"),
        ("agent_collaboration_profiles", "session_id"),
        ("agent_collaboration_generations", "session_id"),
        ("agent_collaboration_session_policy", "session_id"),
        ("agent_collaboration_review_policy", "session_id"),
        ("agent_collaboration_graph_members", "session_id"),
    ] {
        let rows: i64 = db
            .query_row(
                &format!("SELECT count(*) FROM {table} WHERE {column}=?1"),
                [session.to_string()],
                |row| row.get(0),
            )
            .unwrap();
        if rows > 0 {
            found.push(format!("{table}.{column}"));
        }
    }
    found
}

#[test]
fn deleting_a_conversation_deletes_its_collaboration_rows_and_keeps_the_others() {
    let root = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&root.path().join("v2")).unwrap();
    let workspace = WorkspaceId::new();
    let (deleted, kept) = {
        let db = store.database.connection();
        db.execute(
            "INSERT INTO workspaces VALUES(?1,'工作区','D:\\Fixture','online',1,'{}')",
            [workspace.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO agent_collaboration_graphs(id,workspace_id,revision,payload,created_at,\
             updated_at) VALUES('graph-1',?1,1,'{}',?2,?2)",
            params![workspace.to_string(), AT],
        )
        .unwrap();
        (collaborating(db, workspace, "graph-1"), collaborating(db, workspace, "graph-1"))
    };

    session_purge::purge_now(&mut store.database, |db| session_purge::plan_session(db, deleted))
        .expect("the conversation is purged in full");

    let db = store.database.connection();
    assert_eq!(traces(db, deleted), Vec::<String>::new());
    assert_eq!(traces(db, kept).len(), 6, "the other conversation keeps all of its rows");
    let graphs: i64 = db
        .query_row("SELECT count(*) FROM agent_collaboration_graphs", [], |row| row.get(0))
        .unwrap();
    assert_eq!(graphs, 1, "the workspace's graph stays for its other members");
}

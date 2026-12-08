use super::*;

const KINDS: &[&str] = &[
    "session_model_selector",
    "model_profile",
    "provider_catalog",
    "endpoint_detail",
    "model_settings",
    "model_availability_test",
    "model_discovery",
    "tool_definition",
    "tool_settings",
    "tool_package_list",
    "security_runtime",
    "security_session_permission",
    "security_pending_approval",
    "workspace_session",
];

#[test]
fn retention_prunes_only_superseded_rows_in_the_reviewed_projection_kinds() {
    let store = Store::new();
    let db = store.raw();
    for kind in KINDS.iter().copied().chain(["prompt_inspector", "session_tool_activity"]) {
        for revision in 1..=3 {
            let published =
                (revision != 2 || kind != "workspace_session").then_some("2026-01-02T00:00:00Z");
            let published = (!matches!(kind, "model_profile" | "tool_definition"))
                .then_some(published)
                .flatten();
            db.execute(
                "INSERT INTO projection_outbox(
                     projection_kind,projection_key,revision,payload_json,created_at,published_at
                 ) VALUES(?1,'original scope',?2,'{}','2026-01-01T00:00:00Z',?3)",
                rusqlite::params![kind, revision, published],
            )
            .unwrap();
        }
        db.execute("INSERT INTO projection_revisions VALUES(?1,'original scope',3)", [kind])
            .unwrap();
    }
    drop(db);
    store.slim(u64::MAX / 4);
    let db = store.raw();
    for kind in KINDS.iter().copied().chain(["prompt_inspector", "session_tool_activity"]) {
        let expected = match kind {
            "workspace_session" => vec![2, 3],
            "prompt_inspector" | "session_tool_activity" => vec![1, 2, 3],
            _ => vec![3],
        };
        let mut rows = db
            .prepare("SELECT revision FROM projection_outbox WHERE projection_kind=?1 ORDER BY outbox_id")
            .unwrap();
        let revisions: Vec<i64> =
            rows.query_map([kind], |row| row.get(0)).unwrap().collect::<Result<_, _>>().unwrap();
        assert_eq!(revisions, expected, "{kind}");
    }
    assert_eq!(count(&db, "SELECT COUNT(*) FROM projection_revisions WHERE revision=3"), 16);
}

#[test]
fn retention_regular_workspace_publication_keeps_one_latest_row_and_monotonic_revisions() {
    let store = Store::new();
    let coordinator = store.start();
    let updates = coordinator.subscribe_workspace_sessions().unwrap();
    let first = coordinator.rebuild_workspace_session_projection().unwrap();
    let next = coordinator.rebuild_workspace_session_projection().unwrap();
    assert!(next.outbox_id > first.outbox_id);
    assert_eq!(next.source_revision, first.source_revision + 1);
    assert_eq!(updates.try_recv().unwrap().outbox_id, first.outbox_id);
    assert_eq!(updates.try_recv().unwrap().outbox_id, next.outbox_id);
    assert_eq!(coordinator.workspace_session_projection().unwrap(), next.payload);
    assert_eq!(
        count(
            &store.raw(),
            "SELECT COUNT(*) FROM projection_outbox WHERE projection_kind='workspace_session'"
        ),
        1
    );
}

#[test]
fn retention_keeps_a_real_workspace_replay_until_its_receipt_is_settled() {
    let store = Store::new();
    let coordinator = store.start();
    let db = store.raw();
    db.execute_batch(
        "CREATE TRIGGER refuse_workspace_ack BEFORE UPDATE OF published_at ON projection_outbox
         WHEN old.projection_kind='workspace_session'
         BEGIN SELECT RAISE(FAIL, 'unacknowledged'); END;",
    )
    .unwrap();
    let pending = coordinator.rebuild_workspace_session_projection().unwrap();
    db.execute_batch("DROP TRIGGER refuse_workspace_ack").unwrap();
    let latest = coordinator.rebuild_workspace_session_projection().unwrap();
    drop(db);
    drop(coordinator);

    store.slim(u64::MAX / 4);
    let coordinator = store.start();
    let updates = coordinator.subscribe_workspace_sessions().unwrap();
    assert_eq!(coordinator.replay_projection_outbox().unwrap(), 1);
    let replayed = updates.try_recv().unwrap();
    assert_eq!(replayed.outbox_id, pending.outbox_id);
    assert_eq!(replayed.payload, pending.payload);
    assert_eq!(coordinator.replay_projection_outbox().unwrap(), 0);
    let kept: i64 = store
        .raw()
        .query_row(
            "SELECT outbox_id FROM projection_outbox WHERE projection_kind='workspace_session'",
            [],
            |row| row.get(0),
        )
        .unwrap();
    assert_eq!(kept, latest.outbox_id);
    assert_eq!(coordinator.workspace_session_projection().unwrap(), latest.payload);
}

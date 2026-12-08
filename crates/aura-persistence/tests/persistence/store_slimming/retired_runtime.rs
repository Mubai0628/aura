use aura_projection_contract::{ProjectionKey, ProjectionKind, ProjectionScope};
use rusqlite::params;

use super::*;

#[test]
fn retired_runtime_prelaunch_clears_only_reviewed_runtime_keys_and_their_revisions() {
    let store = Store::new();
    let previous = store.start();
    previous.commit_current_tool_global_list_projections().unwrap();
    let runtime = previous.runtime_instance_id();
    drop(previous);
    let unlisted = serde_json::to_string(&ProjectionKey {
        runtime_instance_id: runtime,
        projection_kind: ProjectionKind::ToolDraftList,
        projection_scope: ProjectionScope::Global,
    })
    .unwrap();
    let db = store.raw();
    let keep = [
        ("tool_draft_list", unlisted.as_str()),
        ("tool_package_list", "global"),
        ("tool_package_list", r#"{"runtime_instance_id":"malformed"}"#),
        ("workspace_session", "global"),
    ];
    for (kind, key) in keep {
        db.execute(
            "INSERT INTO projection_outbox(projection_kind,projection_key,revision,payload_json,created_at)
             VALUES(?1,?2,1,'{}','2026-01-01T00:00:00Z')",
            params![kind, key],
        )
        .unwrap();
        db.execute("INSERT INTO projection_revisions VALUES(?1,?2,1)", params![kind, key]).unwrap();
    }
    drop(db);

    store.slim(u64::MAX / 4);
    let db = store.raw();
    for table in ["projection_outbox", "projection_revisions"] {
        let mut statement = db
            .prepare(&format!(
                "SELECT projection_kind,projection_key FROM {table} ORDER BY projection_kind,projection_key"
            ))
            .unwrap();
        let mut expected = keep.map(|(kind, key)| (kind.to_owned(), key.to_owned()));
        expected.sort_unstable();
        let actual: Vec<(String, String)> = statement
            .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
            .unwrap()
            .collect::<Result<_, _>>()
            .unwrap();
        assert_eq!(actual, expected, "{table}");
    }
}

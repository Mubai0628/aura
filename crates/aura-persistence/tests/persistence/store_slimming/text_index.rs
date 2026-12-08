//! Startup retirement of the old workspace full-text table.
use super::*;

#[test]
fn retention_retires_workspace_fts_and_clears_rowids_on_a_healthy_old_store() {
    let store = Store::new();
    let db = store.raw();
    db.execute_batch(
        "INSERT INTO workspace_content_fts(rowid,workspace_id,relative_path,content)
            VALUES(42,'fixture','src/note.txt','one indexed document');
         INSERT INTO workspace_content_index(workspace_id,relative_path,fts_rowid,content_hash)
            VALUES('fixture','src/note.txt',42,'legacy');
         INSERT INTO workspace_content_index(workspace_id,relative_path,needs_reindex)
            VALUES('fixture','src/old.txt',1);
         PRAGMA wal_checkpoint(TRUNCATE);",
    )
    .unwrap();
    let schema: String = db
        .query_row("SELECT sql FROM sqlite_schema WHERE name='workspace_content_fts'", [], |row| {
            row.get(0)
        })
        .unwrap();
    drop(db);
    assert!(store.slim(u64::MAX / 4).workspace_text_cleared);
    let db = store.raw();
    assert_eq!(count(&db, "SELECT COUNT(*) FROM workspace_content_fts"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM workspace_content_index"), 0);
    assert_eq!(count(&db, "SELECT COUNT(*) FROM workspace_content_fts_idx"), 0);
    let after_schema: String = db
        .query_row("SELECT sql FROM sqlite_schema WHERE name='workspace_content_fts'", [], |row| {
            row.get(0)
        })
        .unwrap();
    assert_eq!(after_schema, schema);
    db.execute_batch(
        "INSERT INTO workspace_content_fts(workspace_id,relative_path,content)
        VALUES('fixture','src/note.txt','still writable on downgrade');",
    )
    .unwrap();
    drop(db);
    store.slim(u64::MAX / 4);
    assert_eq!(count(&store.raw(), "SELECT COUNT(*) FROM workspace_content_fts"), 0);
    assert!(!store.slim(u64::MAX / 4).workspace_text_cleared);
}

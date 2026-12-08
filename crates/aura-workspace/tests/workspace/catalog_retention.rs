use std::{sync::Arc, time::Duration};

use aura_domain_common::{CorrelationId, RuntimeInstanceId, WorkspacePath};
use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
use aura_workspace::{CatalogChange, CatalogUpdate, WorkspaceRuntime, WorkspaceRuntimeOptions};
use aura_workspace_domain::{TextEncoding, WorkspaceCreateCommand};

#[test]
fn retention_build_and_notifications_keep_catalog_facts_without_writing_workspace_text() {
    let data = tempfile::tempdir().expect("isolated database");
    let workspace = tempfile::tempdir().expect("isolated workspace");
    let database = data.path().join("aura.db");
    let path = WorkspacePath::parse("note.txt").expect("workspace path");
    std::fs::write(workspace.path().join("note.txt"), b"initial workspace note").expect("file");
    let startup = PersistenceCoordinator::start(PersistenceOptions::new(
        database.clone(),
        data.path().join("artifacts"),
        RuntimeInstanceId::new(),
    ))
    .expect("persistence");
    let PersistenceStartup::Ready(persistence) = startup else { panic!("fixture store not ready") };
    let runtime = WorkspaceRuntime::open(Arc::new(persistence), WorkspaceRuntimeOptions::default())
        .expect("runtime");
    let id = runtime
        .create(
            WorkspaceCreateCommand {
                selected_root: workspace.path().display().to_string(),
                display_name: "Catalog retention".to_owned(),
            },
            CorrelationId::new(),
        )
        .expect("workspace")
        .workspace
        .workspace_id;
    let catalog = runtime.catalog(id).expect("catalog");
    catalog.wait_until_built(Duration::from_secs(20)).expect("cold build");
    let resolver = runtime.resolver(id).expect("resolver");
    drop(runtime);
    let no_text = || {
        let db = rusqlite::Connection::open(&database).expect("inspect fixture");
        let count = |sql| db.query_row(sql, [], |r| r.get::<_, i64>(0)).expect("count");
        assert_eq!(
            count("SELECT COUNT(*) FROM workspace_content_fts"),
            0,
            "body must stay on disk"
        );
        assert_eq!(
            count("SELECT COUNT(*) FROM workspace_content_index"),
            0,
            "no retired text pointers"
        );
    };
    let first = catalog.entry(&path).expect("path").expect("indexed entry");
    assert_eq!(first.text_encoding, Some(TextEncoding::Utf8));
    assert!(first.content_hash.is_some());
    no_text();
    std::fs::write(workspace.path().join("note.txt"), b"changed workspace content").expect("file");
    catalog
        .apply_changes(
            &resolver,
            CatalogUpdate::new(vec![(path.clone(), CatalogChange::Changed)], "file edit"),
            &catalog.options(),
            CorrelationId::new(),
        )
        .expect("catalog notification");
    let edited = catalog.entry(&path).expect("path").expect("changed entry");
    assert_ne!(edited.content_hash, first.content_hash);
    assert_eq!(edited.text_encoding, first.text_encoding);
    no_text();
}

use super::{
    memory_fixture::{MemoryFixture, recalled_notes},
    *,
};
use aura_domain_common::{CorrelationId, WorkspacePath};
use aura_memory::{
    MemoryScope, WriteActor,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{EmbeddingInput, EmbeddingKind, fixture::DeterministicSource};
use aura_workspace_domain::{WorkspaceLifecycleOperation, WorkspaceState};
use std::{
    fs,
    sync::atomic::{AtomicUsize, Ordering},
    time::Duration,
};

#[tokio::test]
async fn archived_project_memory_is_quiet_and_restore_resumes_background_backfill() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::with_initial_project(
        &provider.url,
        "archived-memory",
        PermissionMode::ReadOnly,
        Some("project-a"),
    )
    .await;
    let crate::StartupMode::Ready(services) = &fixture.runtime.startup_mode else {
        panic!("ready")
    };
    let memory = fixture.app.execution.journal.memory().clone();
    let calls = Arc::new(AtomicUsize::new(0));
    let encoded = calls.clone();
    let source = Arc::new(
        DeterministicSource::new(
            "workspace-lifecycle",
            2,
            512,
            move |input: EmbeddingInput<'_>| {
                if matches!(input.kind, EmbeddingKind::Note) {
                    encoded.fetch_add(1, Ordering::Relaxed);
                }
                Ok(vec![1.0, 0.0])
            },
        )
        .expect("test source"),
    );
    let workspace_id = fixture.workspace.workspace_id;
    let workspace = &services.p03_required().workspace;
    wait_for_catalog(services, workspace_id).await;
    crate::r03_tests::workspace_moves::commit_without_follow_up(
        services,
        workspace_id,
        WorkspaceLifecycleOperation::Archive,
    );
    assert!(workspace.resolver(workspace_id).is_err());
    memory.install_semantic_engine(SemanticEngine::configured(move || {
        Ok(Some((source.clone(), HybridProfile::default())))
    }));
    assert!(memory.vault_for_recall(MemoryScope::Project, &fixture.workspace).is_err());
    let cache = &memory.roots().cache;
    assert!(
        !cache.exists()
            || fs::read_dir(cache).expect("list isolated cache").all(|entry| {
                entry
                    .expect("cache entry")
                    .path()
                    .extension()
                    .is_none_or(|extension| extension != "db")
            }),
        "an archived project does not open a Vault cache"
    );
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    let restored = workspace.restore(workspace_id, CorrelationId::new()).expect("restore");
    assert_eq!(restored.state, WorkspaceState::Online);
    wait_for_backfill(&calls, 0).await;

    // An authorized step still reaches the restored project note through its normal path.
    let run = fixture.start("Release Manifest").await;
    fixture.completed(run).await;
    assert!(
        provider.requests.lock().expect("fixture requests").iter().flat_map(recalled_notes).any(
            |note| { note["scope"] == "project" && note["path"] == "rules/release-manifest.md" }
        )
    );

    let vault = fixture.project_vault();
    let relative = WorkspacePath::parse("rules/release-manifest.md").expect("path");
    let old = vault.read_path(&relative).expect("read before archive");
    let mut changed = old.note;
    changed.body.push_str("\nSynthetic revision while the area is offline.\n");
    wait_for_catalog(services, workspace_id).await;
    crate::r03_tests::workspace_moves::commit_without_follow_up(
        services,
        workspace_id,
        WorkspaceLifecycleOperation::Archive,
    );
    assert!(memory.vault_for_recall(MemoryScope::Project, &fixture.workspace).is_err());
    assert!(
        memory
            .invoke(
                "memory.read",
                &json!({"target":{"kind":"path","scope":"project","path":relative}}),
                &fixture.workspace,
                &WriteActor::default(),
            )
            .is_err()
    );
    let count = calls.load(Ordering::Relaxed);
    fs::write(
        vault.root().join(relative.as_str()),
        aura_memory::render(&changed).expect("fixture note"),
    )
    .expect("external editor in archived directory");
    // Keep a previously obtained Arc alive to verify that unregistering a Vault is explicit.
    tokio::time::sleep(Duration::from_millis(850)).await;
    assert_eq!(calls.load(Ordering::Relaxed), count);
    drop(vault);
    let moved = fixture.host.root.path().join("restored-project-location");
    let move_deadline = std::time::Instant::now() + Duration::from_secs(4);
    while let Err(error) = fs::rename(&fixture.workspace.root, &moved) {
        assert!(std::time::Instant::now() < move_deadline, "move disposable project: {error}");
        tokio::time::sleep(Duration::from_millis(60)).await;
    }
    let offline =
        workspace.restore(workspace_id, CorrelationId::new()).expect("restore missing root");
    assert_eq!(offline.state, WorkspaceState::Offline);
    assert!(workspace.resolver(workspace_id).is_err());
    assert!(memory.vault_for_recall(MemoryScope::Project, &fixture.workspace).is_err());
    assert!(
        memory
            .invoke(
                "memory.search",
                &json!({"scope":"project","queries":[{"fields":["body"],"query":"Release Manifest"}]}),
                &fixture.workspace,
                &WriteActor{session_id:Some(aura_domain_common::SessionId::new()),..Default::default()},
            )
            .is_err()
    );
    assert_eq!(calls.load(Ordering::Relaxed), count);
    crate::r03_tests::workspace_moves::commit_without_follow_up(
        services,
        workspace_id,
        WorkspaceLifecycleOperation::Relocate {
            selected_target_root: moved.display().to_string(),
            confirmed_same_logical_project: false,
        },
    );
    wait_for_backfill(&calls, count).await;
    assert!(!fixture.workspace.root.exists(), "reconnection does not recreate the old root");
}

async fn wait_for_catalog(
    services: &crate::RuntimeServices,
    workspace_id: aura_domain_common::WorkspaceId,
) {
    tokio::time::timeout(Duration::from_secs(10), async {
        while services
            .persistence
            .workspace(workspace_id)
            .expect("fixture workspace")
            .catalog_freshness
            != aura_workspace_domain::CatalogFreshness::Fresh
        {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("catalog finished publishing its setup revision");
}

async fn wait_for_backfill(calls: &AtomicUsize, prior: usize) {
    tokio::time::timeout(Duration::from_secs(6), async {
        while calls.load(Ordering::Relaxed) <= prior {
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("online lifecycle should schedule backfill without a memory read");
}

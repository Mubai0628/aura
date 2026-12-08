use super::*;
use aura_domain_common::WorkspacePath;
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus, MemoryWorkspace, MemoryWrite,
    WriteActor,
};

#[tokio::test]
async fn desktop_forget_and_restore_supply_the_inverse_and_conflict_hash() {
    let fixture = Fixture::new();
    let state = fixture.start().await;
    let (root, work, _) = workspace(&fixture, &state).await;
    let memory = services(&state).broker.memory();
    let vault = memory
        .vault(MemoryScope::Project, &MemoryWorkspace { workspace_id: work.workspace_id, root })
        .expect("project Vault");
    let selector = json!({"scope":"project", "workspace_id":work.workspace_id});
    let mut metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
    metadata.status = MemoryStatus::Conflicted;
    metadata.set_always_applies(true);
    let id = metadata.id;
    let initial = vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("rules/amber-reed.md").expect("relative path"),
                note: MemoryDocument {
                    metadata,
                    body: "# Amber reed\nKeep the glossary.\n相关：[[glossary]]\n".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("fixture note")
        .remove(0);
    let original = vault.read_id(id).expect("published");
    let change = |hash: &str| json!({"vault":selector, "id":id, "expected_hash":hash});
    let forgotten = success(&state, "memory.vault.forget", change(&initial)).await;
    assert_eq!(forgotten["status"], "forgotten");
    let hash = forgotten["hash"].as_str().expect("new revision");
    assert_ne!(hash, initial);
    assert_eq!(forgotten["undo"]["action"], "restore");
    assert_eq!(forgotten["undo"]["request"], change(hash));
    let page = success(&state, "memory.vault.forgotten", json!({"vault":selector})).await;
    assert_eq!(page["notes"].as_array().expect("page").len(), 1);
    let note = &page["notes"][0];
    assert_eq!(note["id"], json!(id));
    assert_eq!(note["title"], "Amber reed");
    assert_eq!(note["path"], "rules/amber-reed.md");
    assert_eq!(note["hash"], hash);
    assert_eq!(note["restore_to"], "conflicted");
    assert!(note["forgotten_at"].is_string());
    let stale = request(&state, "memory.vault.restore", change(&initial)).await;
    assert_eq!(stale["error"]["data"]["code"], "memory.conflict");
    assert_eq!(stale["error"]["data"]["details"]["current_hash"], hash);
    let restored =
        success(&state, "memory.vault.restore", forgotten["undo"]["request"].clone()).await;
    assert_eq!(restored["status"], "conflicted");
    assert_eq!(restored["undo"]["action"], "forget");
    assert_eq!(
        restored["undo"]["request"],
        change(restored["hash"].as_str().expect("restored hash"))
    );
    let current = vault.read_id(id).expect("restored");
    assert_eq!(current.note.body, original.note.body);
    assert_eq!(current.note.metadata.updated_at, original.note.metadata.updated_at);
    assert!(current.note.metadata.always_applies());
    let page = success(&state, "memory.vault.forgotten", json!({"vault":selector})).await;
    assert_eq!(page["notes"], json!([]));
    let history = vault.timeline(&Default::default()).expect("timeline");
    for action in ["forget", "restore"] {
        assert!(
            history.entries.iter().any(|e| e.event.actor == "user" && e.event.action == action)
        );
    }
}

#[tokio::test]
async fn forgotten_routes_leave_an_archived_or_unavailable_project_closed() {
    let fixture = Fixture::new();
    let state = fixture.start().await;
    let (root, project, _) = workspace(&fixture, &state).await;
    crate::r03_tests::workspace_moves::commit_without_follow_up(
        services(&state),
        project.workspace_id,
        aura_workspace_domain::WorkspaceLifecycleOperation::Archive,
    );
    for workspace_id in [project.workspace_id, aura_domain_common::WorkspaceId::new()] {
        let selector = json!({"scope":"project","workspace_id":workspace_id});
        for route in ["memory.vault.forget", "memory.vault.restore", "memory.vault.forgotten"] {
            let mut input = json!({"vault":selector});
            if route != "memory.vault.forgotten" {
                input["id"] = json!(aura_domain_common::MemoryId::new());
                input["expected_hash"] = json!("a".repeat(64));
            }
            let reply = request(&state, route, input).await;
            assert_eq!(
                reply["error"]["data"]["code"], "memory.project_unavailable",
                "{route}: {reply}"
            );
        }
    }
    assert!(!root.join(".memories").exists());
}

#[tokio::test]
async fn desktop_snapshot_contains_current_vault_fields() {
    let fixture = Fixture::new();
    let state = fixture.start().await;
    let shown = success(&state, "memory.vaults.get", json!({})).await;
    assert_eq!(shown["schema_version"], 2);
    assert!(shown.get("recent_runs").is_none(), "{shown}");
    let vaults = shown["vaults"].as_array().expect("Vaults");
    assert!(!vaults.is_empty());
    assert!(vaults.iter().all(|v| v.get("maintenance_log").is_none()));
}

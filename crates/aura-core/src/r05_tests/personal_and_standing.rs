use super::*;
use aura_domain_common::WorkspacePath;
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryWorkspace, MemoryWrite, WriteActor,
};

#[tokio::test]
async fn personal_instructions_routes_use_file_hash_conflict_and_restore() {
    let fixture = Fixture::new();
    let state = fixture.start().await;
    let location = &services(&state)._settings.paths().locations.data_root;
    assert!(location.starts_with(fixture.root.path()));
    let file = location.join("AGENTS.md");
    let invalid = request(&state, "memory.instructions.get", json!({"path": "another.md"})).await;
    assert!(invalid.get("error").is_some());
    let invalid = request(
        &state,
        "memory.instructions.save",
        json!({
            "expected_hash": {"algorithm": "blake3", "hex": "short"}, "content": "Malformed hash",
        }),
    )
    .await;
    assert!(invalid.get("error").is_some());
    let first = success(&state, "memory.instructions.get", json!({})).await;
    assert!(first["hash"].is_null());
    assert!(!file.exists());

    let one = success(
        &state,
        "memory.instructions.save",
        json!({
            "expected_hash": null, "content": "Use amber hedgerow.\n"
        }),
    )
    .await;
    let two = success(
        &state,
        "memory.instructions.save",
        json!({
            "expected_hash": one["hash"], "content": "Use teal hedgerow.\n"
        }),
    )
    .await;
    let ordinary = aura_fs_tools::vault::VaultFileSystem::new(location.clone()).expect("data root");
    assert_eq!(
        two["directory_identity"],
        json!(ordinary.directory_identity().expect("held identity"))
    );
    assert_eq!(two["previous_hash"], one["hash"]);
    fs::write(&file, "The editor picked coral.\n").expect("external edit");
    let stale = request(
        &state,
        "memory.instructions.save",
        json!({
            "expected_hash": two["hash"], "content": "Use grey hedgerow.\n"
        }),
    )
    .await;
    assert_eq!(stale["error"]["data"]["code"], "personal_instructions.conflict");
    assert_eq!(fs::read_to_string(&file).expect("personal file"), "The editor picked coral.\n");
    let stale_restore = request(
        &state,
        "memory.instructions.restore",
        json!({
            "expected_hash": two["hash"], "previous_hash": two["previous_hash"],
        }),
    )
    .await;
    assert_eq!(stale_restore["error"]["data"]["code"], "personal_instructions.conflict");

    let fresh = success(&state, "memory.instructions.get", json!({})).await;
    let restored = success(
        &state,
        "memory.instructions.restore",
        json!({
            "expected_hash": fresh["hash"], "previous_hash": fresh["previous_hash"],
        }),
    )
    .await;
    assert_eq!(restored["content"], "Use amber hedgerow.\n");
    assert_eq!(fs::read_to_string(&file).expect("restored file"), "Use amber hedgerow.\n");

    let token = format!("{}{}", "ghp_", &"aB1cD2eF3g".repeat(4)[..36]);
    let rejected = request(
        &state,
        "memory.instructions.save",
        json!({
            "expected_hash": restored["hash"], "content": format!("credential {token}"),
        }),
    )
    .await;
    assert_eq!(rejected["error"]["data"]["code"], "personal_instructions.secret");
    assert_eq!(fs::read_to_string(&file).expect("personal file"), "Use amber hedgerow.\n");
    fs::write(file, token).expect("external scanner fixture");
    let blocked = success(&state, "memory.instructions.get", json!({})).await;
    assert_eq!(blocked["issue"]["kind"], "secret");
    assert!(blocked["content"].is_null());
}

#[tokio::test]
async fn standing_routes_check_hash_and_credit_the_settings_page() {
    let fixture = Fixture::new();
    let state = fixture.start().await;
    let (root, work, _) = workspace(&fixture, &state).await;
    let memory = services(&state).broker.memory();
    let vault = memory
        .vault(MemoryScope::Project, &MemoryWorkspace { workspace_id: work.workspace_id, root })
        .expect("isolated project Vault");
    let path = WorkspacePath::parse("rules/copper-hill.md").expect("note path");
    let metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
    let id = metadata.id;
    vault
        .write(
            &[MemoryWrite {
                path,
                note: MemoryDocument {
                    metadata,
                    body: "# Copper hill\nRemember the second tray.".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("fixture note");
    let first = vault.read_id(id).expect("note");
    let selector = json!({"scope":"project","workspace_id":work.workspace_id});
    let invalid = request(
        &state,
        "memory.vault.standing.set",
        json!({
            "vault": selector, "id": id, "expected_hash": first.hash, "enabled": "true",
        }),
    )
    .await;
    assert!(invalid.get("error").is_some());
    let change = |hash: &str, enabled| {
        json!({
            "vault": selector, "id": id, "expected_hash": hash, "enabled": enabled,
        })
    };
    let set = success(&state, "memory.vault.standing.set", change(&first.hash, true)).await;
    assert_eq!(set["enabled"], true);
    assert_ne!(set["hash"], first.hash);
    let page =
        success(&state, "memory.vault.standing.list", json!({"vault":selector,"after":null})).await;
    assert_eq!(page["notes"], json!([set]));
    let multi =
        success(&state, "memory.vault.read_many", json!({"vault":selector,"ids":[id]})).await;
    assert_eq!(multi["standing_ids"], json!([id]));
    let conflict = request(&state, "memory.vault.standing.set", change(&first.hash, false)).await;
    assert_eq!(conflict["error"]["data"]["code"], "memory.conflict");
    let cancelled = success(
        &state,
        "memory.vault.standing.set",
        change(set["hash"].as_str().expect("new revision"), false),
    )
    .await;
    assert_eq!(cancelled["enabled"], false);
    let shown = vault.timeline(&Default::default()).expect("Vault timeline");
    let changes =
        shown.entries.iter().filter(|change| change.event.actor == "settings_standing").count();
    assert_eq!(changes, 2);
}

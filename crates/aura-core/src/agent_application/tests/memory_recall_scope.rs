use super::{
    memory_fixture::{MemoryFixture, recalled_notes},
    *,
};

use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryWorkspace, MemoryWrite, WriteActor,
};

const QUERY: &str = "写作偏好";
const GLOBAL: &str = "user/writing-preference.md";

#[tokio::test]
async fn automatic_recall_includes_global_by_default_and_only_the_current_project() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "recall-scope", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_global();

    let other_root = fixture.host.root.path().join("other-recall-project");
    std::fs::create_dir(&other_root).expect("second fixture workspace");
    let other = crate::r03_tests::success(
        &fixture.runtime,
        "workspace.create",
        json!({"selected_root":other_root,"display_name":"Other recall workspace"}),
    )
    .await;
    let workspace = MemoryWorkspace {
        workspace_id: serde_json::from_value(other["workspace"]["workspace_id"].clone())
            .expect("other workspace id"),
        root: other_root,
    };
    let memory = fixture.app.execution.journal.memory();
    let ours = fixture.project_vault();
    let theirs = memory.vault(MemoryScope::Project, &workspace).expect("other Vault");
    let path: aura_domain_common::WorkspacePath =
        "rules/shared-name.md".parse().expect("fixture path");
    for (vault, marker) in [(ours, "翠柏夹"), (theirs, "银桦夹")] {
        vault
            .write(
                &[MemoryWrite {
                    path: path.clone(),
                    note: MemoryDocument {
                        metadata: MemoryMetadata::new(MemoryScope::Project, "rules".into()),
                        body: format!("# 写作偏好\n写作偏好查阅{marker}的项目示例。\n"),
                    },
                    expected_hash: None,
                }],
                &WriteActor { kind: "user".into(), ..Default::default() },
            )
            .expect("create scoped note");
    }

    let run = fixture.start(QUERY).await;
    fixture.completed(run).await;
    let after_default = provider.requests.lock().expect("default request").len();
    disable_global_recall(&fixture).await;
    let run = fixture.start("请使用全局记忆 写作偏好").await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("loopback requests");
    let default = recalled_notes(&requests[0]);
    assert!(default.iter().any(|note| note["scope"] == "global" && note["path"] == GLOBAL));
    for request in [&requests[0], &requests[after_default]] {
        let notes = recalled_notes(request);
        assert!(notes.iter().any(|note| {
            note["scope"] == "project"
                && note["path"] == path.as_str()
                && note["quote"].as_str().is_some_and(|quote| quote.contains("翠柏夹"))
        }));
        assert!(notes.iter().all(|note| !note.to_string().contains("银桦夹")));
    }
    assert!(
        requests[after_default..]
            .iter()
            .flat_map(recalled_notes)
            .all(|note| note["scope"] != "global")
    );
}

pub(super) async fn disable_global_recall(fixture: &MemoryFixture) {
    let config =
        crate::r03_tests::success(&fixture.runtime, "memory.settings.get", json!({})).await;
    assert_eq!(config["settings"]["global_auto_recall"], true);
    let mut settings = config["settings"].clone();
    settings["global_auto_recall"] = json!(false);
    let updated = crate::r03_tests::success(
        &fixture.runtime,
        "memory.settings.update",
        json!({"expected_revision":config["revision"], "settings":settings}),
    )
    .await;
    assert_eq!(updated["settings"]["global_auto_recall"], false);
}

#[tokio::test]
async fn automatic_recall_expands_an_alias_outside_the_history_excerpt() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "history-alias", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_project_a();

    let original = format!(
        "saturn又称Release Manifest。\n{}\nsaturn satellite",
        "这里是无关的背景。".repeat(75)
    );
    let first = fixture.start(&original).await;
    fixture.completed(first).await;
    let first_requests = provider.requests.lock().expect("first request").len();

    let next = fixture.start("saturn satellite").await;
    fixture.completed(next).await;
    let requests = provider.requests.lock().expect("follow-up request");
    assert!(
        requests[first_requests..].iter().flat_map(recalled_notes).any(|note| {
            note["scope"] == "project" && note["path"] == "rules/release-manifest.md"
        })
    );
}

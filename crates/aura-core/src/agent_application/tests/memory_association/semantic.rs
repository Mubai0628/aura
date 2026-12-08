use super::*;

#[tokio::test]
async fn unavailable_local_model_keeps_literal_evidence_and_reports_vault_failure() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "semantic-unavailable", PermissionMode::ReadOnly).await;
    fixture.seed_project_a();
    let current =
        crate::r03_tests::success(&fixture.runtime, "memory.settings.get", json!({})).await;
    assert_eq!(current["settings"]["semantic_mode"], "off");
    let mut settings = current["settings"].clone();
    settings["semantic_mode"] = json!("local");
    crate::r03_tests::success(
        &fixture.runtime,
        "memory.settings.update",
        json!({"expected_revision":current["revision"],"settings":settings}),
    )
    .await;

    let run = fixture.start("文档样式 / Document style").await;
    fixture.completed(run).await;
    {
        let requests = provider.requests.lock().expect("loopback dialogue requests");
        let request = requests.first().expect("assembled model request");
        assert!(
            recalled_notes(request).iter().any(|note| note["path"] == "rules/document-style.md")
        );
    }
    let coverage = crate::r03_tests::success(
        &fixture.runtime,
        "memory.vault.vectors.get",
        json!({"scope":"project","workspace_id":fixture.workspace.workspace_id}),
    )
    .await;
    assert_eq!(coverage["failure"]["code"], "memory.embedding_not_installed");
    assert_eq!(coverage["pending"], true);
    let vaults = crate::r03_tests::success(
        &fixture.runtime,
        "memory.vaults.get",
        json!({"workspace_id":fixture.workspace.workspace_id}),
    )
    .await;
    let project = vaults["vaults"]
        .as_array()
        .expect("scoped Vaults")
        .iter()
        .find(|vault| vault["scope"] == "project")
        .expect("current project");
    assert_eq!(project["last_recall_failure"]["code"], "memory.embedding_not_installed");
    assert!(project["last_recall_failure"]["at"].is_string());
}

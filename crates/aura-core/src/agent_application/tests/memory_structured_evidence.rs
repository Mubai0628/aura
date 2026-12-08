use super::{memory_fixture::MemoryFixture, *};

#[tokio::test]
async fn loopback_model_cannot_write_structured_evidence_or_choose_a_memory_path() {
    const CALLS: &[(&str, &str)] = &[(
        "memory.create",
        r##"{
        "scope":"project",
        "items":[{
            "body":"# Iris relay",
            "structured_evidence":{"engineering_mentions":[
                {"path_or_symbol":"src/iris.rs","evidence":[{"field":"body","quote":"src/iris.rs"}]}
            ]}
        }]
    }"##,
    )];
    let provider = Provider::scenario(provider_fixture::Scenario::Sequence { calls: CALLS }).await;
    let fixture =
        MemoryFixture::new(&provider.url, "structure-tool", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.include_fixed_tool("memory.create").await;
    let run = fixture.start("Remember the Iris relay as a project note.").await;
    fixture.completed(run).await;
    let path = "experience/Iris relay.md".parse().expect("tool note path");
    assert!(fixture.project_vault().read_path(&path).is_err());
    let requests = provider.requests.lock().expect("loopback requests");
    let receipt = requests
        .iter()
        .flat_map(|request| request["messages"].as_array().into_iter().flatten())
        .filter(|message| message["role"] == "tool")
        .filter_map(|message| message["content"].as_str())
        .find(|content| content.contains("structured_evidence"))
        .expect("removed-field diagnostic reached the following model request");
    assert!(receipt.contains("additional") || receipt.contains("unknown"));
}

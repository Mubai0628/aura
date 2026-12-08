use super::{
    memory_fixture::{MemoryFixture, recalled_notes, request_object},
    *,
};
use aura_config::ConfigModule;
use std::time::Duration;

const QUERY: &str = "题名规范";
const PATH: &str = "rules/report-b.md";

#[tokio::test]
async fn ce10_assist_recall_can_be_disabled_without_hiding_search_or_read() {
    let provider = Provider::scenario(provider_fixture::Scenario::AssistRecall).await;
    let fixture =
        MemoryFixture::new(&provider.url, "assist-recall", PermissionMode::ReadOnly).await;
    fixture.seed_project_a();
    fixture.include_fixed_tool("memory.read").await;
    fixture.include_fixed_tool("memory.search").await;
    write_memory_settings(&fixture, "assist_recall = false");
    let reloaded = fixture.app.settings.reload(ConfigModule::Memory);

    let run = fixture.start(QUERY).await;
    tokio::time::timeout(Duration::from_secs(30), provider.parked.notified())
        .await
        .expect("the off request is frozen after search and read");
    {
        let requests = provider.requests.lock().expect("loopback requests");
        assert_eq!(requests.len(), 3);
        for request in &*requests {
            assert_not_recalled(request);
        }
        assert!(tool_reply(&requests[2], "call_memory_0").contains(PATH));
        assert!(tool_reply(&requests[2], "call_memory_1").contains("月份 · 项目名"));
    }
    reloaded.expect("load the saved setting");
    let saved = crate::r03_tests::success(&fixture.runtime, "memory.settings.get", json!({})).await;
    assert_eq!(saved["settings"]["assist_recall"], false);
    let enabled = set_assist(&fixture, &saved["revision"], true).await;
    assert_eq!(enabled["settings"]["assist_recall"], true);
    provider.release_window.notify_one();
    tokio::time::timeout(Duration::from_secs(30), provider.parked.notified())
        .await
        .expect("same input reached the model with recall enabled");
    {
        let requests = provider.requests.lock().expect("enabled request");
        assert_eq!(requests.len(), 4);
        assert!(recalled_notes(&requests[3]).iter().any(|note| note["path"] == PATH));
    }
    set_assist(&fixture, &enabled["revision"], false).await;
    provider.release_window.notify_one();
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("continued request");
    assert_eq!(requests.len(), 5);
    assert_not_recalled(&requests[4]);
}

#[tokio::test]
async fn damaged_settings_do_not_reenable_assist_recall() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "damaged-memory", PermissionMode::ReadOnly).await;
    fixture.seed_project_a();
    fixture.include_fixed_tool("memory.read").await;
    write_memory_settings(&fixture, "assist_recall = 'invalid'");
    assert!(fixture.app.settings.reload(ConfigModule::Memory).is_err());
    let run = fixture.start(QUERY).await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    assert!(!requests.is_empty());
    assert!(requests.iter().flat_map(recalled_notes).collect::<Vec<_>>().is_empty());
}

fn write_memory_settings(fixture: &MemoryFixture, settings: &str) {
    let path = fixture.app.settings.paths().config_path(ConfigModule::Memory);
    std::fs::create_dir_all(path.parent().expect("config directory")).expect("prepare settings");
    std::fs::write(path, format!("schema_version = 1\nrevision = 2\n{settings}\n"))
        .expect("write test settings");
}

async fn set_assist(fixture: &MemoryFixture, revision: &Value, enabled: bool) -> Value {
    crate::r03_tests::success(
        &fixture.runtime,
        "memory.settings.update",
        json!({"expected_revision":revision,"settings":{
            "assist_recall":enabled
        }}),
    )
    .await
}

fn assert_not_recalled(request: &Value) {
    assert!(
        request_object(request, "related_background")
            .is_none_or(|v| v["related_background"].get("memory_notes").is_none()),
        "disabled assist_recall injected memory: {:?}",
        recalled_notes(request)
    );
}

fn tool_reply<'a>(request: &'a Value, call_id: &str) -> &'a str {
    request["messages"]
        .as_array()
        .expect("messages")
        .iter()
        .find(|message| message["role"] == "tool" && message["tool_call_id"] == call_id)
        .and_then(|message| message["content"].as_str())
        .expect("tool result reached the model")
}

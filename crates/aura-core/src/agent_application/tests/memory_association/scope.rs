use super::*;
use aura_memory::{MemoryScope, MemorySearch};

const QUERY: &str = "我的称呼偏好是什么？";

#[tokio::test]
async fn an_ordinary_question_recalls_relevant_global_memory() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "global-association", PermissionMode::ReadOnly).await;
    seed_searchable_global_preference(&fixture).await;

    let run = fixture.start(QUERY).await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let notes = recalled_notes(requests.first().expect("first request"));
    assert!(
        notes.iter().any(|note| note["scope"] == "global" && note["path"] == GREETING_NOTE),
        "related global note missing from the ordinary request: {notes:?}"
    );
}

#[tokio::test]
async fn a_new_conversation_with_only_a_greeting_recalls_no_notes() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "greeting-only", PermissionMode::ReadOnly).await;
    seed_searchable_global_preference(&fixture).await;

    let run = fixture.start("你好").await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    let notes = recalled_notes(requests.first().expect("first request"));
    assert!(notes.is_empty(), "greeting with no task or history recalled {notes:?}");
}

#[tokio::test]
async fn turning_off_automatic_global_recall_keeps_standing_and_explicit_reads() {
    let provider = Provider::scenario(provider_fixture::Scenario::Sequence {
        calls: &[(
            "memory.read",
            r#"{"target":{"kind":"path","scope":"global","path":"user/writing-preference.md"}}"#,
        )],
    })
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "global-tool-scope", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    seed_standing_greeting(&fixture);
    super::super::memory_recall_scope::disable_global_recall(&fixture).await;
    let run = fixture.start("请使用全局记忆 写作偏好").await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("loopback requests");
    assert!(requests.iter().all(|request| {
        stable_instructions(request).contains(GREETING_NAME)
            && recalled_notes(request).iter().all(|note| note["scope"] != "global")
    }));
    assert!(
        requests.iter().skip(1).any(|request| {
            request["messages"].as_array().expect("messages").iter().any(|message| {
                message["role"] == "tool"
                    && message["content"].as_str().is_some_and(|content| {
                        content.contains("user/writing-preference.md")
                            && content.contains("schema_version")
                    })
            })
        }),
        "the enabled memory tool should read the global note"
    );
}

async fn seed_searchable_global_preference(fixture: &MemoryFixture) {
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_global();
    let vault = fixture
        .app
        .execution
        .journal
        .memory()
        .vault(MemoryScope::Global, &fixture.workspace)
        .expect("isolated global Vault");
    let hits = vault
        .search_related(&MemorySearch { query: QUERY.into(), ..Default::default() })
        .expect("lookup in the global Vault")
        .hits;
    assert!(hits.iter().any(|hit| hit.path == GREETING_NOTE), "seeded preference is searchable");
}

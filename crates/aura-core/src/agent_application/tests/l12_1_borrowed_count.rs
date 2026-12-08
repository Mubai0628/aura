//! A new conversation's first request is counted at the rate its model's provider counted another
//! conversation at, instead of by the local reference estimate alone; a different provider's count
//! is not borrowed.
use super::l10_15_compaction::{first_request_tokens, start};
use super::*;

async fn answered(
    runtime: &crate::RuntimeState,
    workspace: WorkspaceId,
    model: ModelProfileId,
    text: &str,
) -> SessionId {
    let session = create_session(runtime, workspace, PermissionMode::ReadOnly).await;
    let run = start(runtime, session, model, text).await;
    waiting::wait(runtime, &run, |v| matches!(v.turn.state, TurnTaskState::Completed { .. })).await;
    session
}

#[tokio::test]
async fn a_new_conversation_borrows_the_same_models_count_from_another_conversation() {
    let host = crate::r03_tests::Fixture::new();
    // The provider counts a request well below the reference estimate, so a borrowed count shows
    // against that estimate. Only reference estimates are calibrated: a bound such as a byte count
    // is kept as it is.
    let provider = Provider::scenario(Scenario::PlainMeasured).await;
    let runtime = host.start().await;
    let model = profile(&runtime, &provider.url).await;
    let root = host.root.path().join("borrowed-count-workspace");
    std::fs::create_dir(&root).expect("workspace folder");
    let created = crate::r03_tests::success(
        &runtime,
        "workspace.create",
        json!({"selected_root":root,"display_name":"Borrowed count"}),
    )
    .await;
    let workspace: aura_workspace_domain::WorkspaceSummary =
        serde_json::from_value(created["workspace"].clone()).expect("workspace");
    let workspace = workspace.workspace_id;
    let first = answered(&runtime, workspace, model, "AURA-L121-FIRST: answer briefly").await;
    let estimated = first_request_tokens(&runtime, first).await;
    let second = answered(&runtime, workspace, model, "AURA-L121-AGAIN: answer briefly").await;
    let borrowed = first_request_tokens(&runtime, second).await;
    let elsewhere = profile_after_existing(&runtime, &provider.url).await;
    let third = answered(&runtime, workspace, elsewhere, "AURA-L121-OTHER: answer briefly").await;
    let unborrowed = first_request_tokens(&runtime, third).await;
    println!(
        "first requests: {estimated} estimated, {borrowed} borrowed, {unborrowed} not borrowed"
    );
    assert!(
        borrowed < estimated - 4_096,
        "counted near the provider's rate: {borrowed}, against {estimated} by the reference estimate"
    );
    assert!(
        unborrowed > estimated - 4_096,
        "another provider's count is not borrowed: {unborrowed}, against {estimated} estimated"
    );
}

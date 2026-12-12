use super::*;

const PAGE: &str = ".aura-preview/media-check/play.html";

fn create(path: &str) -> serde_json::Value {
    json!({"path": path, "text":"<p>ready</p>", "expected":{"expected_kind":"absent"}})
}

async fn fixture() -> Fixture {
    Fixture::with_exposure_setup(
        PermissionMode::WorkspaceReadWrite,
        &["fs.write", "browser.open"],
        |root| {
            std::fs::create_dir_all(root.join(".aura-preview/media-check"))
                .expect("media directory");
        },
    )
    .await
}

#[tokio::test]
async fn same_batch_preview_waits_for_the_matching_write_and_rechecks_the_file() {
    let f = fixture().await;
    let batch = f.admit(&[
        ("fs.write", create("other.html")),
        ("fs.write", create(PAGE)),
        ("browser.open", json!({"path":PAGE})),
    ]);
    let calls = &batch.planned.execution_plan.calls;
    assert_eq!(calls.len(), 3, "preflight: {:?}", batch.planned.not_executed);
    assert!(calls[0].dependency_tool_call_ids.is_empty());
    assert!(calls[1].dependency_tool_call_ids.is_empty());
    assert_eq!(calls[2].dependency_tool_call_ids, vec![calls[1].tool_call_id]);
    let execution = f.service().agent_execution_required();
    let recovered = execution.resume_batch(batch.batch.tool_batch_id).expect("resume");
    assert_eq!(recovered.planned.execution_plan, batch.planned.execution_plan);
    let open = &recovered.calls[&calls[2].tool_call_id];
    assert!(execution.verify_source(open).is_err(), "must exist at dispatch");
    std::fs::write(f.root.join(PAGE), "<p>ready</p>").expect("page");
    execution.verify_source(open).expect("freshly resolved file matches the planned target");
    std::fs::remove_file(f.root.join(PAGE)).expect("remove");
    std::fs::create_dir(f.root.join(PAGE)).expect("replace by directory");
    assert!(execution.verify_source(open).is_err());
}

#[tokio::test]
async fn missing_pages_are_not_authorized_by_a_later_or_unrelated_write() {
    let f = fixture().await;
    let batch = f.admit(&[
        ("fs.write", create("other.html")),
        ("browser.open", json!({"path":PAGE})),
        ("fs.write", create(PAGE)),
        ("browser.open", json!({"path":"../play.html"})),
    ]);
    assert_eq!(batch.planned.not_executed.len(), 2);
    assert_eq!(batch.planned.execution_plan.calls.len(), 2);
    for call in batch.calls.values() {
        assert_eq!(call.operation.content.action_kind, "fs.write");
    }
}

#[tokio::test]
async fn a_failed_write_must_not_open_a_stale_page() {
    let f = fixture().await;
    std::fs::write(f.root.join(PAGE), "old").expect("stale file");
    let batch = f.admit(&[("fs.write", create(PAGE)), ("browser.open", json!({"path":PAGE}))]);
    let id = batch.batch.calls[1].tool_call_id;
    assert_eq!(batch.planned.execution_plan.calls.len(), 2);
    assert_eq!(
        batch.planned.execution_plan.calls[1].dependency_tool_call_ids,
        vec![batch.batch.calls[0].tool_call_id]
    );
    f.execute(batch).await;
    let store = f.service().broker.lock().expect("store");
    let call =
        aura_persistence_v2::tool::execution::call(store.database.connection(), id).expect("open");
    let result = call.result.expect("terminal refusal");
    assert!(result.attempts.is_empty());
    assert!(matches!(
        result.outcome,
        ToolResultOutcomeV1::NotExecuted {
            reason: ToolNotExecutedReasonV1::DependencyNotExecuted,
            ..
        }
    ));
    assert_eq!(std::fs::read_to_string(f.root.join(PAGE)).expect("original content"), "old");
}

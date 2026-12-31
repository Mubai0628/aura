use super::*;
use aura_domain_common::IpcChannelId;
use aura_memory::{
    GraphCounter, GraphFilter, GraphOpenRequest, GraphPullRequest, MemoryService, VaultRoots,
};

#[test]
fn expired_automatic_tag_is_a_validation_error_with_its_exact_filter_id() {
    let temp = tempfile::tempdir().expect("isolated graph");
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let id = "automatic:previous-epoch:folio";
    let owner = IpcChannelId::new();
    let session = memory
        .canvas_open(
            owner,
            GraphOpenRequest {
                filter: GraphFilter { tag_id: Some(id.into()), ..Default::default() },
                ..Default::default()
            },
            &[],
        )
        .expect("open filtered stream");
    memory.canvas_view(None, &[]).expect("initialize graph");
    for _ in 0..20 {
        if !memory.advance_canvas().expect("publish graph") {
            break;
        }
    }
    let cause = memory
        .canvas_pull(
            owner,
            GraphPullRequest {
                interacting: None,
                session,
                acknowledge_through: GraphCounter::new(0),
                base_graph_revision: None,
            },
            &[],
        )
        .expect_err("retired automatic tag");
    let error = classify(CorrelationId::new(), &cause.into());
    assert_eq!(
        serde_json::to_value(&error.code).expect("serialize the error code"),
        "memory.canvas_tag_expired"
    );
    assert_eq!(error.category, ErrorCategory::Validation);
    assert_eq!(error.details.get("tag_id"), Some(&json!(id)));
    assert!(
        error.message.contains("过期")
            && error.message.contains("清除")
            && error.message.contains("当前")
    );
    assert!(!error.retryable);
}

#[test]
fn canvas_errors_explain_the_failed_operation_and_only_busy_is_retryable() {
    for (cause, code, category, retryable) in [
        (MemoryError::CanvasViewChanged, "memory.canvas_stale", ErrorCategory::Conflict, false),
        (MemoryError::CanvasNodeGone, "memory.canvas_node_gone", ErrorCategory::Validation, false),
        (MemoryError::CanvasBusy, "memory.canvas_busy", ErrorCategory::Unavailable, true),
    ] {
        let reply = classify(CorrelationId::new(), &cause.into());
        assert_eq!(serde_json::to_value(&reply.code).expect("code"), code);
        assert_eq!(reply.category, category);
        assert_eq!(reply.retryable, retryable);
        assert!(reply.message.contains("未保存") || reply.message.contains("没有保存"));
    }
}

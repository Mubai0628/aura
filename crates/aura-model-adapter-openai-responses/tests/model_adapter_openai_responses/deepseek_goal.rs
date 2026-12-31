//! All Responses routes keep the single latest task state at the conversation tail instead of
//! duplicating task-state replay items inside conversation history.
use super::protocol::{logical_request, snapshot, wire_body};
use aura_domain_common::{ContentHash, EventId};
use aura_model_domain::{
    CHECKPOINT_INSTRUCTION_SERIALIZER_VERSION, CompiledInstructionEnvelope,
    LogicalConversationItem, LogicalModelRequest, ModelExecutionSnapshot,
};
use aura_model_transport::supports_task_state_replay;
use aura_tool_contract::{ToolInputSchemaV1, ToolSchemaSetSnapshotV1, ToolSchemaSnapshotV1};

fn route() -> ModelExecutionSnapshot {
    let mut target = snapshot();
    target.model_name = "deepseek-flash".into();
    target.resolved_request_url = "https://api.deepseek.com/responses".into();
    target.base_url = "https://api.deepseek.com".into();
    target
}

fn checkpoint(request: &mut LogicalModelRequest, state: &str) {
    let mut blocks = request.instruction_envelope.ordered_blocks.clone();
    let tail = blocks.last_mut().expect("control state");
    tail.content = state.into();
    tail.content_hash = ContentHash::sha256(state.as_bytes());
    let canonical =
        blocks.iter().map(|block| block.content.as_str()).collect::<Vec<_>>().join("\n");
    request.instruction_envelope = CompiledInstructionEnvelope::new(
        CHECKPOINT_INSTRUCTION_SERIALIZER_VERSION,
        blocks,
        canonical,
    )
    .expect("checkpoint");
}

fn goal(snapshot: &ModelExecutionSnapshot) -> LogicalModelRequest {
    with_tool(snapshot, "goal.complete")
}

fn with_tool(snapshot: &ModelExecutionSnapshot, name: &str) -> LogicalModelRequest {
    let mut request = logical_request(snapshot);
    let base = &request.tool_schema_set.tools[0];
    let tool = ToolSchemaSnapshotV1::new(
        base.tool_id,
        base.tool_version.clone(),
        name.parse().expect("name"),
        name.into(),
        ToolInputSchemaV1::new(base.input_schema.clone()).expect("schema"),
        true,
    )
    .expect("tool");
    request.tool_schema_set = ToolSchemaSetSnapshotV1::new(
        request.tool_schema_set.registry_snapshot_ref.clone(),
        vec![tool],
    )
    .expect("tool set");
    request
}

#[test]
fn task_state_replay_is_disabled_in_favor_of_the_single_tail_state() {
    let target = route();
    for name in ["goal.complete", "peers.dispatch", "peers.result", "fs.read"] {
        let mut request = with_tool(&target, name);
        checkpoint(&mut request, "Current state");
        assert!(
            !supports_task_state_replay(
                &target,
                &request.instruction_envelope,
                &request.tool_schema_set,
            ),
            "{name} should use the unified tail task state without mid-history replay"
        );
    }
}

#[test]
fn changing_goal_state_keeps_instructions_and_prior_history_identical_with_single_tail_state() {
    let target = route();
    let mut request = goal(&target);
    let earlier = "Budget remaining 50000";
    let later = "Budget remaining 40000";
    checkpoint(&mut request, earlier);
    let first = wire_body(&request, &target);
    assert!(!first["instructions"].as_str().expect("instructions").contains(earlier));
    let previous = first["input"].as_array().expect("history");
    assert_eq!(previous.last().expect("tail state")["role"], "user");
    assert_eq!(previous.last().expect("tail state")["content"][0]["text"], earlier);

    let closed = EventId::new();
    request.conversation_items.push(LogicalConversationItem::Assistant {
        source_event_id: closed,
        content: Some("closed reply".into()),
        content_hash: Some(ContentHash::sha256(b"closed reply")),
        provider_history: None,
        tool_calls: vec![],
    });
    checkpoint(&mut request, later);
    let next = wire_body(&request, &target);
    assert_eq!(first["instructions"], next["instructions"]);
    let current = next["input"].as_array().expect("history");
    assert_eq!(&current[..previous.len() - 1], &previous[..previous.len() - 1]);
    assert_eq!(current.last().expect("tail state")["role"], "user");
    assert_eq!(current.last().expect("tail state")["content"][0]["text"], later);
    assert!(!next.to_string().contains(earlier));
    assert_eq!(next.to_string().matches(later).count(), 1);
    assert_eq!(next.to_string().matches("closed reply").count(), 1);
}

#[test]
fn ordinary_deepseek_checkpoint_places_state_at_tail_outside_instructions() {
    let target = route();
    let mut ordinary = logical_request(&target);
    checkpoint(&mut ordinary, "Regular state");
    let body = wire_body(&ordinary, &target);
    assert!(!body["instructions"].as_str().expect("instructions").contains("Regular state"));
    let input = body["input"].as_array().expect("input");
    assert_eq!(input.last().expect("tail state")["role"], "user");
    assert_eq!(input.last().expect("tail state")["content"][0]["text"], "Regular state");
    assert_eq!(body.to_string().matches("Regular state").count(), 1);
}

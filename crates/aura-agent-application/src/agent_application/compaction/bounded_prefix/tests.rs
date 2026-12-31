use super::*;
use aura_context_fixtures::p06_prepared_context_fixture;
use aura_model_adapter_openai_responses::OpenAiResponsesAdapter;
use aura_model_transport::{ModelProtocolCompiler, ModelRequestCompilationInput};

const CURRENT_STATE: &str = "Current todo state unique to the truncated tail.";

fn source(content: &str) -> LogicalConversationItem {
    LogicalConversationItem::User {
        source_event_id: EventId::new(),
        content: content.to_owned(),
        content_hash: ContentHash::sha256(content.as_bytes()),
    }
}

fn fixture() -> (RequestPrefix, CompactionAnchorManifest, ModelExecutionSnapshot) {
    let fixture = p06_prepared_context_fixture().expect("context");
    let mut snapshot = fixture.execution_snapshot;
    snapshot.resolved_request_url = "https://api.openai.com/v1/responses".to_owned();
    let mut original = RequestPrefix::of_prepared(&fixture.prepared.context);
    let mut blocks = original.instruction_envelope.ordered_blocks.clone();
    let state = blocks.last_mut().expect("task state block");
    CURRENT_STATE.clone_into(&mut state.content);
    state.content_hash = ContentHash::sha256(CURRENT_STATE.as_bytes());
    let canonical =
        blocks.iter().map(|block| block.content.as_str()).collect::<Vec<_>>().join("\n");
    original.instruction_envelope = CompiledInstructionEnvelope::new(
        CHECKPOINT_INSTRUCTION_SERIALIZER_VERSION,
        blocks,
        canonical,
    )
    .expect("instruction envelope");
    let first = source("Read the earlier source.");
    let end = source("Keep this detail.");
    let tail_event = EventId::new();
    let call = ToolCallId::new();
    let wide = "new tool result ".repeat(8_192);
    original.instruction_envelope.task_state_replay = Some(TaskStateReplay {
        authority: ContentHash::sha256(b"fixture session"),
        active_sources: vec![],
        leading: "Initial todo state.".to_owned(),
        updates: vec![
            TaskStateUpdate { after: event_id(&first), content: "Earlier todo state.".to_owned() },
            TaskStateUpdate { after: tail_event, content: CURRENT_STATE.to_owned() },
        ],
    });
    let manifest = build_anchor_manifest(vec![CompactionSourceDraft {
        kind: CompactionAnchorKind::Event,
        source_ref: ContextSourceRef::Event { event_id: event_id(&end) },
        source_hash: ContentHash::sha256(b"Keep this detail."),
        preview: "Keep this detail.".to_owned(),
    }])
    .expect("covered source");
    original.estimated_input_tokens = wide.len() as u64;
    original.conversation_items = vec![
        first,
        end,
        LogicalConversationItem::Assistant {
            source_event_id: EventId::new(),
            content: None,
            content_hash: None,
            tool_calls: vec![LogicalHistoricalToolCall {
                tool_call_id: call,
                tool_id: None,
                canonical_name: "fs.read".to_owned(),
                arguments_json: "{}".to_owned(),
                arguments_hash: ContentHash::sha256(b"{}"),
            }],
            provider_history: None,
        },
        LogicalConversationItem::ToolResult {
            source_event_id: tail_event,
            tool_call_id: call,
            tool_name: "fs.read".to_owned(),
            content_hash: ContentHash::sha256(wide.as_bytes()),
            content: wide,
            is_error: false,
        },
    ];
    assert!(
        original
            .instruction_envelope
            .task_state_replay
            .as_ref()
            .is_some_and(|replay| replay.fits(&original.conversation_items))
    );
    (original, manifest, snapshot)
}

#[test]
fn compaction_bounded_prefix_keeps_single_tail_state_once_on_the_wire() {
    let (original, manifest, mut snapshot) = fixture();
    let ask = "Compaction request: write the summary.";
    let compaction_id = ContextProjectionSnapshotId::new();
    assert!(
        prefix::attempt(&original, ask, compaction_id, &snapshot, &[], Arc::from([]))
            .expect("evaluate full prefix")
            .is_none()
    );
    let bounded = through_coverage(&original, &manifest, &snapshot).expect("bounded prefix");
    assert!(bounded.instruction_envelope.task_state_replay.is_none());
    let selected = prefix::attempt(&bounded, ask, compaction_id, &snapshot, &[], Arc::from([]))
        .expect("evaluate bounded prefix")
        .expect("room for a summary");
    snapshot.request_options.effective_max_output_tokens = selected.max_output;
    let request = LogicalModelRequest {
        model_step_id: snapshot.model_step_id,
        execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        instruction_envelope: selected.envelope,
        conversation_items: selected.conversation_items,
        tool_schema_set: selected.tool_schema_set,
        fixed_tool_ids: selected.fixed_tool_ids,
        attachments: selected.attachments,
        provider_continuation: selected.continuation,
        output_request: ModelOutputRequest {
            format: ModelOutputFormat::Text,
            effective_max_output_tokens: selected.max_output,
        },
        closing_question: Some(selected.ask),
        closing_exchange: vec![],
    };
    request.validate_contract_shape().expect("truncated request passes shape admission");
    let wire = OpenAiResponsesAdapter
        .compile_request(ModelRequestCompilationInput {
            request: &request,
            snapshot: &snapshot,
            resolved_attachments: &[],
            operation_context: &TransportOperationContext::AgentModelAttempt {
                model_step_id: snapshot.model_step_id,
                model_execution_snapshot_id: snapshot.id,
                context_snapshot_id: snapshot.context_snapshot_id,
                prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
            },
            compatibility_removals: &BTreeSet::new(),
            applied_output_token_field_alias: None,
            session_id: None,
        })
        .expect("encode without issuing a model request");
    let body: serde_json::Value = serde_json::from_slice(&wire.body).expect("request body");
    assert!(!body["instructions"].as_str().expect("instructions").contains(CURRENT_STATE));
    let input = body["input"].as_array().expect("Responses input");
    assert_eq!(input.iter().filter(|item| item["content"][0]["text"] == CURRENT_STATE).count(), 1);
    assert_eq!(input[input.len() - 2]["role"], "user");
    assert_eq!(input[input.len() - 2]["content"][0]["text"], CURRENT_STATE);
    assert_eq!(input.last().expect("closing question")["content"][0]["text"], ask);
}

#[test]
fn compaction_bounded_prefix_drops_legacy_replay_and_keeps_instruction_blocks() {
    let (original, manifest, snapshot) = fixture();
    let bounded = through_coverage(&original, &manifest, &snapshot).expect("bounded prefix");
    assert!(bounded.instruction_envelope.task_state_replay.is_none());
    assert_eq!(
        bounded.instruction_envelope.ordered_blocks,
        original.instruction_envelope.ordered_blocks,
    );
}

#[test]
fn compaction_bounded_prefix_preserves_envelope_without_replay() {
    let (mut original, manifest, snapshot) = fixture();
    original.instruction_envelope.task_state_replay = None;
    let bounded = through_coverage(&original, &manifest, &snapshot).expect("bounded prefix");
    assert_eq!(bounded.instruction_envelope, original.instruction_envelope);
}

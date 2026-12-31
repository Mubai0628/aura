//! Local degradation under sustained tool pressure and the resulting provider prefix.
use super::*;
use aura_context_fixtures::{p06_performance_preparation_input, p06_prepared_context_fixture};
use aura_model_adapter_openai_responses::OpenAiResponsesAdapter;
use aura_model_transport::{ModelProtocolCompiler, ModelRequestCompilationInput};

fn input_with_history(steps: usize) -> (ContextPreparationInput, ContextBudgetSnapshot) {
    let mut input = p06_performance_preparation_input(540_000, 64).expect("input");
    for kind in [ContextSectionKind::CurrentTaskState, ContextSectionKind::RecentHistory] {
        input.section_inputs.push(ContextSectionInput {
            kind,
            fragments: vec![],
            compressibility: if kind == ContextSectionKind::CurrentTaskState {
                ContextCompressibility::NeverCompress
            } else {
                ContextCompressibility::CompressibleHistory
            },
            privacy_class: ContextPrivacyClass::ModelVisible,
        });
    }
    let mut budget = ContextBudgetSnapshot {
        policy: "fixture".into(),
        runtime_effective_window_tokens: 540_000,
        estimated_input_tokens: 483_852,
        effective_max_output_tokens: 64_000,
        output_reserve_tokens: 32_000,
        safety_reserve_tokens: 27_000,
        request_input_budget_tokens: 481_000,
        item_estimates: Vec::new(),
    };
    let items = &mut input.recent_history_items;
    let user = "Keep this request even if summary generation fails.";
    items.push(LogicalConversationItem::User {
        source_event_id: EventId::new(),
        content: user.to_owned(),
        content_hash: ContentHash::sha256(user.as_bytes()),
    });
    let read = ToolId::new();
    for index in 0..steps {
        let id = ToolCallId::new();
        let arguments = format!(r#"{{"path":"{index}.txt"}}"#);
        let body = format!("section {index} {}", "log text 1234 test! ".repeat(385));
        let hash = ContentHash::sha256(body.as_bytes());
        items.push(LogicalConversationItem::Assistant {
            source_event_id: EventId::new(),
            content: None,
            content_hash: None,
            tool_calls: vec![LogicalHistoricalToolCall {
                tool_call_id: id,
                tool_id: Some(read),
                canonical_name: "fs.read".to_owned(),
                arguments_hash: ContentHash::sha256(arguments.as_bytes()),
                arguments_json: arguments,
            }],
            provider_history: None,
        });
        budget.item_estimates.push(ContextItemEstimate {
            ordinal: index as u32 + 1,
            content_hash: hash.clone(),
            byte_length: body.len() as u64,
            estimated_tokens: 2_200,
            estimator: TokenEstimatorIdentity {
                estimator_id: "test".to_owned(),
                estimator_version: 1,
                exactness: TokenEstimateExactness::Approximate,
            },
        });
        items.push(LogicalConversationItem::ToolResult {
            source_event_id: EventId::new(),
            tool_call_id: id,
            tool_name: "fs.read".to_owned(),
            content_hash: hash,
            content: body,
            is_error: index == steps.saturating_sub(8),
        });
    }
    (input, budget)
}

fn bind_calls(snapshot: &mut ModelExecutionSnapshot, items: &[LogicalConversationItem]) {
    snapshot.historical_tool_call_wire_bindings.clear();
    for item in items {
        if let LogicalConversationItem::Assistant { tool_calls, .. } = item {
            for call in tool_calls {
                let tool_call_id = call.tool_call_id;
                snapshot.historical_tool_call_wire_bindings.push(ProviderToolCallWireBinding {
                    tool_call_id,
                    tool_id: call.tool_id,
                    provider_wire_tool_name: "fixture_read".to_owned(),
                    wire_identity: ProviderToolCallWireIdentity::AuraGenerated {
                        provider_wire_tool_call_id: ProviderWireToolCallId::from_tool_call_id(
                            tool_call_id,
                        ),
                    },
                });
            }
        }
    }
    snapshot.historical_tool_call_wire_bindings.sort_by_key(|row| row.tool_call_id);
    snapshot.resolved_request_url = "https://api.openai.com/v1/responses".to_owned();
}

fn responses_input(
    fixture: &aura_context_fixtures::P06PreparedFixture,
    items: &[LogicalConversationItem],
) -> Vec<serde_json::Value> {
    let mut snapshot = fixture.execution_snapshot.clone();
    bind_calls(&mut snapshot, items);
    let prefix = RequestPrefix::of_prepared(&fixture.prepared.context);
    let request = LogicalModelRequest {
        model_step_id: snapshot.model_step_id,
        execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        instruction_envelope: prefix.instruction_envelope,
        conversation_items: items.to_vec(),
        tool_schema_set: prefix.tool_schema_set,
        fixed_tool_ids: vec![],
        attachments: vec![],
        provider_continuation: None,
        output_request: ModelOutputRequest {
            format: ModelOutputFormat::Text,
            effective_max_output_tokens: snapshot.request_options.effective_max_output_tokens,
        },
        closing_question: None,
        closing_exchange: vec![],
    };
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
        .expect("Responses serialization without sending");
    let body: serde_json::Value = serde_json::from_slice(&wire.body).expect("request");
    body["input"].as_array().expect("Responses input").clone()
}

#[test]
fn context_pressure_preserves_cacheable_wire_prefix_and_working_evidence() {
    let (mut input, budget) = input_with_history(90);
    let original = input.recent_history_items.clone();
    let mut retry = input.clone();
    assert!(fit(&mut input, &budget, &mut BTreeSet::new()).expect("local capacity recovery"));
    let after = &input.recent_history_items;
    let fixture = p06_prepared_context_fixture().expect("fixture");
    let before_wire = responses_input(&fixture, &original);
    let after_wire = responses_input(&fixture, after);
    let kept =
        before_wire.iter().zip(&after_wire).take_while(|(left, right)| left == right).count();
    let prefix_bytes = serde_json::to_vec(&before_wire[..kept]).expect("prefix").len();
    let before_bytes = serde_json::to_vec(&before_wire).expect("before").len();
    let after_bytes = serde_json::to_vec(&after_wire).expect("after").len();
    let replaced = cleared_tool_results(after);
    println!(
        "Responses input: matching items={kept}/{}, reusable bytes={prefix_bytes}, bytes before={before_bytes}, after={after_bytes}, referenced={}",
        before_wire.len(),
        replaced.len()
    );
    assert_eq!(before_wire.len(), after_wire.len(), "the group structure stays paired");
    assert!(prefix_bytes > before_bytes / 3, "do not invalidate the entire history");
    assert!(before_bytes - after_bytes > before_bytes / 5, "leave room for multiple steps");
    assert_eq!(&original[original.len() - 12..], &after[after.len() - 12..]);
    assert_eq!(original[166], after[166], "keep the failure evidence");
    assert_eq!(original[0], after[0]);
    assert!(has_gap(&input));
    let mut adjusted = budget;
    adjusted.estimated_input_tokens = 486_645;
    assert!(fit(&mut retry, &adjusted, &mut BTreeSet::new()).expect("retry"));
    assert_eq!(after, &retry.recent_history_items, "small drift does not move the boundary");
}

fn compile_step(
    route: &aura_context_fixtures::P06PreparedFixture,
    mut input: ContextPreparationInput,
    permission: &str,
    step: u64,
) -> aura_context_fixtures::P06PreparedFixture {
    let mut fixture = route.clone();
    let snapshot = &mut fixture.execution_snapshot;
    bind_calls(snapshot, &input.recent_history_items);
    snapshot.runtime_effective_window_tokens = input.request.runtime_effective_window_tokens;
    snapshot.model_profile_id = input.request.model_profile_id;
    snapshot.model_step_id = input.request.model_step_id;
    snapshot.request_options.effective_max_output_tokens =
        input.request.output_request.effective_max_output_tokens;
    input
        .section_inputs
        .iter_mut()
        .find(|s| s.kind == ContextSectionKind::CurrentTaskState)
        .expect("state")
        .fragments
        .push(ContextFragment {
            source_ref: ContextSourceRef::RuntimeState {
                state_kind: CONTROL_STATE.to_owned(),
                state_revision: Revision::INITIAL,
            },
            source_kind: ModelEgressSourceKind::AuraCore,
            data_class: NetworkDataClass::PublicContent,
            authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
            content: serde_json::json!({"permission_mode":permission,"step":step}).to_string(),
        });
    super::super::clearing::rebuild(&mut input).expect("history");
    let estimators = ContextEstimatorRegistry::default();
    let origins = std::collections::BTreeMap::new();
    let compiler =
        ContextPreparationCompiler::new(&estimators).for_request(snapshot, None, &[], &origins);
    let ContextPreparationCompilationOutcome::Prepared(draft) =
        compiler.compile(input).expect("compile")
    else {
        panic!("ordinary projection must fit")
    };
    snapshot.context_snapshot_id = draft.context.snapshot.id;
    fixture.prepared = *draft;
    fixture
}

fn next_input(
    template: &ContextPreparationInput,
    previous: &aura_context_fixtures::P06PreparedFixture,
) -> ContextPreparationInput {
    let mut input = template.clone();
    input.request.model_step_id = ModelStepId::new();
    let user_event_id = EventId::new();
    input.trigger = ContextPreparationTriggerV1::UserSubmission { user_event_id };
    input
        .section_inputs
        .iter_mut()
        .find(|s| s.kind == ContextSectionKind::CurrentTurnWorkingSet)
        .expect("working set")
        .fragments[0]
        .source_ref = ContextSourceRef::Event { event_id: user_event_id };
    input.recent_history_items = previous.prepared.context.conversation_items.clone();
    input.previous_snapshot = Some(previous.prepared.context.snapshot.clone());
    input
}

#[test]
fn context_pressure_real_checkpoint_keeps_the_wire_prefix_and_respects_revocation() {
    let (base, budget) = input_with_history(90);
    let route = p06_prepared_context_fixture().expect("route");
    let before = compile_step(&route, base.clone(), "read_write", 1);
    let mut input = next_input(&base, &before);
    assert!(fit(&mut input, &budget, &mut BTreeSet::new()).expect("recover"));
    let after = compile_step(&route, input.clone(), "read_write", 2);
    let next = compile_step(&route, next_input(&base, &after), "read_write", 3);
    let wire = |f: &aura_context_fixtures::P06PreparedFixture| {
        responses_input(f, &f.prepared.context.conversation_items)
    };
    let original = wire(&before);
    let recovered = wire(&after);
    let next_wire = wire(&next);
    let shared = |left: &[serde_json::Value], right: &[serde_json::Value]| {
        left.iter().zip(right).take_while(|(a, b)| a == b).count()
    };
    let common = shared(&original, &recovered);
    let following = shared(&recovered, &next_wire);
    println!(
        "Compiled checkpoint, Responses input: matching items before/after={common}/{}, next={following}/{}",
        original.len(),
        recovered.len()
    );
    assert!(
        common > original.len() / 3,
        "the task-state message must not invalidate earlier exchanges"
    );
    assert_eq!(
        following,
        recovered.len() - 1,
        "everything before the single tail task state must stay byte-identical on the next step"
    );
    assert!(after.prepared.context.snapshot.task_state_replay.is_none());
    assert_eq!(recovered.last().expect("tail state")["role"], "user");
    assert!(
        recovered.last().expect("tail state")["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("<Current-Task-State>"))
    );
    let changed = compile_step(&route, input.clone(), "read_only", 3);
    let changed_wire = wire(&changed);
    assert_eq!(
        shared(&recovered, &changed_wire),
        recovered.len() - 1,
        "scope changes update only the single tail task state without busting earlier history"
    );
    let changed_tail =
        changed_wire.last().expect("changed tail")["content"][0]["text"].as_str().expect("text");
    assert!(changed_tail.contains("\"permission_mode\":\"read_only\""));
    assert!(!changed_wire[..changed_wire.len() - 1].iter().any(|item| {
        item["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("<Current-Task-State>"))
    }));
}

#[test]
fn context_pressure_replaces_tail_state_without_duplicating_earlier_states() {
    let (base, budget) = input_with_history(18);
    let route = p06_prepared_context_fixture().expect("route");
    let first = compile_step(&route, base.clone(), "read_write", 1);
    let second = compile_step(&route, next_input(&base, &first), "read_write", 2);
    assert!(second.prepared.context.snapshot.task_state_replay.is_none());
    let mut input = next_input(&base, &second);
    assert!(fit(&mut input, &budget, &mut BTreeSet::new()).expect("local recovery"));
    let after = compile_step(&route, input, "read_write", 3);
    assert!(after.prepared.context.snapshot.task_state_replay.is_none());
    let wire = responses_input(&after, &after.prepared.context.conversation_items);
    let state_items = wire
        .iter()
        .filter(|item| {
            item["content"][0]["text"]
                .as_str()
                .is_some_and(|text| text.contains("<Current-Task-State>"))
        })
        .count();
    assert_eq!(state_items, 1, "exactly one tail task-state item must appear on the wire");
    assert_eq!(wire.last().expect("tail state")["role"], "user");
    assert!(
        wire.last().expect("tail state")["content"][0]["text"]
            .as_str()
            .is_some_and(|text| text.contains("\"step\":3"))
    );
}

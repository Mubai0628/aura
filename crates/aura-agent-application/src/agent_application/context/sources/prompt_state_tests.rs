use super::{CONTROL_STATE, prompt_state, write_control_state};
use aura_agent_domain::{TodoItem, TodoState, TodoStatus};
use aura_context_domain::{
    ContextCompressibility, ContextPrivacyClass, ContextSectionKind, ContextSourceRef,
    ModelEgressAuthorizationBasis, ModelEgressSourceKind,
};
use aura_context_runtime::{ContextFragment, ContextSectionInput};
use aura_domain_common::{ContentHash, EventId, Revision, TodoItemId, ToolCallId, TurnTaskId};
use aura_model_domain::LogicalConversationItem;
use aura_security_contract::NetworkDataClass;
use aura_tool_contract::{ModelVisibleToolResultOutcomeV1, ModelVisibleToolSuccessPayloadV1};

fn todo(turn: TurnTaskId, revision: u64, titles: &[&str]) -> TodoState {
    TodoState {
        turn_task_id: turn,
        revision: Revision::new(revision),
        items: titles
            .iter()
            .map(|title| TodoItem {
                id: TodoItemId::new(),
                title: (*title).to_owned(),
                status: TodoStatus::Pending,
            })
            .collect(),
    }
}

fn state(todo: &TodoState) -> serde_json::Value {
    serde_json::json!({"turn": {"revision": "3"}, "todo": todo, "permission_mode": "read_only"})
}

fn result(tool: &str, content: String, is_error: bool) -> LogicalConversationItem {
    LogicalConversationItem::ToolResult {
        source_event_id: EventId::new(),
        tool_call_id: ToolCallId::new(),
        tool_name: tool.to_owned(),
        content_hash: ContentHash::sha256(content.as_bytes()),
        content,
        is_error,
    }
}

/// A to-do tool's result as the model reads it.
fn shows(tool: &str, todo: &TodoState) -> LogicalConversationItem {
    let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
        payload: ModelVisibleToolSuccessPayloadV1::StructuredJson {
            value: serde_json::to_value(todo).expect("a to-do"),
        },
    };
    let view = serde_json::json!({"outcome": outcome, "side_effect_state": "committed"});
    result(tool, view.to_string(), false)
}

fn carries_todo(state: &serde_json::Value, conversation: &[LogicalConversationItem]) -> bool {
    prompt_state(state, conversation).get("todo").is_some()
}

#[test]
fn the_model_reads_no_per_step_bookkeeping_and_core_keeps_it() {
    let state = serde_json::json!({
        "turn": {"revision": "3"}, "run": {"revision": "9"}, "state_revision": "12",
        "state_hash": "h", "registry_snapshot_ref": {}, "continuation": {"trigger": "tool_batch"},
        "todo": null, "permission_mode": "read_only"
    });
    assert_eq!(
        prompt_state(&state, &[]),
        serde_json::json!({"turn": {"revision": "3"}, "todo": null, "permission_mode": "read_only"})
    );
    assert_eq!(state["state_hash"], "h", "the commit check still has what it verifies");
}

#[test]
fn delivering_guard_feedback_keeps_the_same_prompt_until_the_actual_constraint_changes() {
    let mut state = serde_json::json!({"guard": {
        "turn_task_id":"turn",
        "revision":"4",
        "completion_reminder_sent":false,
        "stopped":null,
        "corrections":[{
            "target_key":"key",
            "rule_id":"arguments",
            "rule_version":1,
            "field":"path",
            "feedback_delivered_to_step":null,
            "remaining_attempts":2
        }]
    }});
    let before = prompt_state(&state, &[]);
    state["guard"]["revision"] = "5".into();
    state["guard"]["corrections"][0]["feedback_delivered_to_step"] = "new_step".into();
    assert_eq!(before, prompt_state(&state, &[]));
    assert_eq!(state["guard"]["corrections"][0]["feedback_delivered_to_step"], "new_step");

    state["guard"]["corrections"][0]["remaining_attempts"] = 1.into();
    let projected = prompt_state(&state, &[]);
    assert_ne!(before, projected);
    assert_eq!(projected["guard"]["corrections"][0]["remaining_attempts"], 1);
    state["guard"]["stopped"] = "deterministic_correction_exhausted".into();
    assert_ne!(projected, prompt_state(&state, &[]));
}

#[test]
fn a_todo_no_update_has_written_is_left_out() {
    let turn = TurnTaskId::new();
    let state = state(&todo(turn, 1, &[]));
    assert_eq!(
        prompt_state(&state, &[]),
        serde_json::json!({"turn": {"revision": "3"}, "permission_mode": "read_only"})
    );
}

#[test]
fn the_todo_the_newest_result_shows_is_left_out_until_it_changes() {
    let turn = TurnTaskId::new();
    let current = todo(turn, 2, &["first", "second"]);
    let conversation = [shows("todo.replace", &current)];
    assert!(!carries_todo(&state(&current), &conversation));
    // The same items at a later revision: an update the conversation does not show.
    let later = TodoState { revision: Revision::new(3), ..current.clone() };
    assert!(carries_todo(&state(&later), &conversation));
    // A newer result shows the later one; the older result no longer decides.
    let conversation = [shows("todo.replace", &current), shows("todo.update", &later)];
    assert!(!carries_todo(&state(&later), &conversation));
    assert!(carries_todo(&state(&current), &conversation));
}

#[test]
fn a_cleared_result_shows_nothing_and_a_failed_one_is_passed_over() {
    let turn = TurnTaskId::new();
    let earlier = todo(turn, 2, &["first"]);
    let current = todo(turn, 3, &["first", "second"]);
    let cleared = result("todo.update", "[cleared: todo.update result]".to_owned(), false);
    let conversation = [shows("todo.replace", &earlier), cleared];
    assert!(carries_todo(&state(&current), &conversation), "the result that showed it is gone");
    let failed = result("todo.update", r#"{"outcome":{"type":"failed"}}"#.to_owned(), true);
    let conversation = [shows("todo.replace", &current), failed];
    assert!(!carries_todo(&state(&current), &conversation), "the conflict changed nothing");
}

/// The control fragment, and only it, is written from the history the request now carries: once a
/// clearing or a compaction took the result that showed the to-do, the state carries it again.
#[test]
fn the_control_state_follows_the_history_the_request_carries() {
    let mut input = aura_context_fixtures::p06_performance_preparation_input(128_000, 20)
        .expect("a preparation input");
    let current = todo(input.request.turn_task_id, 2, &["first"]);
    let fragment = |state_kind: &str| ContextFragment {
        source_ref: ContextSourceRef::RuntimeState {
            state_kind: state_kind.to_owned(),
            state_revision: Revision::INITIAL,
        },
        source_kind: ModelEgressSourceKind::AuraCore,
        data_class: NetworkDataClass::PublicContent,
        authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
        content: "as assembled".to_owned(),
    };
    input.section_inputs.push(ContextSectionInput {
        kind: ContextSectionKind::CurrentTaskState,
        fragments: vec![fragment(CONTROL_STATE), fragment("agent.activity.v1")],
        compressibility: ContextCompressibility::NeverCompress,
        privacy_class: ContextPrivacyClass::ModelVisible,
    });
    let written = |input: &aura_context_runtime::ContextPreparationInput| {
        let section = input.section_inputs.last().expect("the task state section");
        (section.fragments[0].content.clone(), section.fragments[1].content.clone())
    };
    input.recent_history_items = vec![shows("todo.replace", &current)];
    write_control_state(&mut input, &state(&current), &[]).expect("written");
    let (control, other) = written(&input);
    assert!(!control.contains("todo") && control.contains("read_only"), "{control}");
    assert_eq!(other, "as assembled", "another fragment of the section is left as it was");
    input.recent_history_items = vec![result("todo.replace", "[cleared]".to_owned(), false)];
    write_control_state(&mut input, &state(&current), &[]).expect("written");
    let (control, _) = written(&input);
    assert!(control.contains(r#""todo":{"#) && control.contains("first"), "{control}");
    assert!(!control.contains("pictures_not_sent"), "{control}");
    write_control_state(&mut input, &state(&current), &["plan.png".to_owned()]).expect("written");
    let (control, _) = written(&input);
    let control: serde_json::Value = serde_json::from_str(&control).expect("the control state");
    let note = control["pictures_not_sent"].as_str().expect("the unread pictures are named");
    assert!(note.contains("plan.png") && note.contains("not seen"), "{note}");
}

#[test]
fn another_turns_todo_or_an_emptied_one_out_of_sight_is_carried() {
    let earlier_turn = TurnTaskId::new();
    let turn = TurnTaskId::new();
    let conversation = [shows("todo.replace", &todo(earlier_turn, 2, &["first"]))];
    assert!(carries_todo(&state(&todo(turn, 2, &["first"])), &conversation));
    // Emptied by an update the conversation no longer shows: its revision is still needed.
    assert!(carries_todo(&state(&todo(turn, 4, &[])), &[]));
    // A tool that is not a to-do tool shows no to-do, whatever it returns.
    let current = todo(turn, 2, &["first"]);
    assert!(carries_todo(&state(&current), &[shows("memory.read", &current)]));
}

fn scan(items: &mut Vec<LogicalConversationItem>, path: &str, revision: u64, purpose: &str) {
    let args = serde_json::json!({"path":path,"limit":100,"aura_purpose":purpose}).to_string();
    let view = serde_json::json!({
        "artifacts":[{"artifact_id":EventId::new()}],
        "outcome":{"type":"succeeded","payload":{"type":"structured_json","value":{
            "entries":[{"name":"report.md"}],"catalog_revision":revision.to_string()
        }}}
    });
    lookup(items, "fs.list", args, view);
}

fn lookup(
    items: &mut Vec<LogicalConversationItem>,
    name: &str,
    args: String,
    view: serde_json::Value,
) {
    let reply = result(name, view.to_string(), false);
    let LogicalConversationItem::ToolResult { tool_call_id, .. } = &reply else { unreachable!() };
    items.push(LogicalConversationItem::Assistant {
        source_event_id: EventId::new(),
        content: None,
        content_hash: None,
        tool_calls: vec![aura_model_domain::LogicalHistoricalToolCall {
            tool_call_id: *tool_call_id,
            tool_id: Some(aura_domain_common::ToolId::new()),
            canonical_name: name.into(),
            arguments_hash: ContentHash::sha256(args.as_bytes()),
            arguments_json: args,
        }],
        provider_history: None,
    });
    items.push(reply);
}

fn read_advice(items: &[LogicalConversationItem]) -> bool {
    let projected = prompt_state(
        &serde_json::json!({
            "permission_mode":"read_only","continuation":{"trigger":"tool_batch"}
        }),
        items,
    );
    assert_eq!(projected["permission_mode"], "read_only");
    projected["repeated_read_observation"].is_string()
}

#[test]
fn repeated_unchanged_scans_prompt_progress_without_losing_receipts() {
    let mut items = vec![];
    scan(&mut items, ".", 1, "locate");
    scan(&mut items, ".", 1, "verify");
    assert!(!read_advice(&items), "one verification is common");
    scan(&mut items, ".", 1, "find the same report again");
    let original = items.clone();
    assert!(read_advice(&items), "several scans found the very same entries");
    assert_eq!(original, items);
    // The latest user event may still be in the working set, outside history.
    for trigger in ["initial", "query_answered", "compacted", "recovered"] {
        let new = prompt_state(&serde_json::json!({"continuation":{"trigger":trigger}}), &items);
        assert!(new["repeated_read_observation"].is_null(), "stale advice on {trigger}");
    }
    scan(&mut items, ".", 2, "a file appeared");
    assert!(!read_advice(&items));
    let mut items = original;
    items.push(LogicalConversationItem::User {
        source_event_id: EventId::new(),
        content: "check again".to_owned(),
        content_hash: ContentHash::sha256(b"check again"),
    });
    scan(&mut items, ".", 1, "after correction");
    assert!(!read_advice(&items), "new user requirement");
}

#[test]
fn similar_directories_and_changes_are_not_read_loops() {
    let mut items = vec![];
    for (p, rev) in [("a", 1), ("b", 1), ("c", 1), ("a", 2), ("a", 3)] {
        scan(&mut items, p, rev, "review");
    }
    assert!(!read_advice(&items));
    items.push(result("fs.patch", "{}".into(), false));
    scan(&mut items, "a", 3, "verify");
    scan(&mut items, "a", 3, "control");
    assert!(!read_advice(&items));
    scan(&mut items, "a", 3, "failure");
    if let Some(LogicalConversationItem::ToolResult { is_error, .. }) = items.last_mut() {
        *is_error = true;
    }
    assert!(!read_advice(&items));
}

#[test]
fn repeated_file_reads_use_the_result_and_never_count_a_cleared_body_or_one_parallel_batch() {
    let mut items = vec![];
    for purpose in ["locate", "verify", "once more"] {
        scan(&mut items, "report.md", 1, purpose);
    }
    for item in &mut items {
        match item {
            LogicalConversationItem::Assistant { tool_calls, .. } => {
                tool_calls[0].canonical_name = "fs.read".into();
            }
            LogicalConversationItem::ToolResult { tool_name, content, content_hash, .. } => {
                *tool_name = "fs.read".into();
                *content = "a verified read".into();
                *content_hash = ContentHash::sha256(content.as_bytes());
            }
            _ => unreachable!(),
        }
    }
    assert!(read_advice(&items));
    let mut parallel = items.clone();
    let mut batch = Vec::new();
    parallel.retain(|item| {
        if let LogicalConversationItem::Assistant { tool_calls, .. } = item {
            batch.extend(tool_calls.iter().cloned());
            false
        } else {
            true
        }
    });
    parallel.insert(
        0,
        LogicalConversationItem::Assistant {
            source_event_id: EventId::new(),
            content: None,
            content_hash: None,
            tool_calls: batch,
            provider_history: None,
        },
    );
    assert!(!read_advice(&parallel));
    if let Some(LogicalConversationItem::ToolResult {
        tool_call_id, content, content_hash, ..
    }) = items.last_mut()
    {
        *content =
            aura_context_runtime::cleared_tool_result("fs.read", content.len(), *tool_call_id);
        *content_hash = ContentHash::sha256(content.as_bytes());
    }
    assert!(!read_advice(&items));
}

fn memory_check(items: &mut Vec<LogicalConversationItem>, search: Option<&str>, version: u8) {
    let note = serde_json::json!({
        "reference":"n2","path":"rules/note.md","hash":format!("{version:064x}")
    });
    let (name, args, value) = if let Some(term) = search {
        (
            "memory.search",
            serde_json::json!({"queries":[{"fields":["body"],"query":term}],"scope":"project"}),
            serde_json::json!({"results":[{"hits":[note],"incomplete":false,"more":false}]}),
        )
    } else {
        ("memory.read", serde_json::json!({"target":{"reference":"n2"}}), note)
    };
    let view = serde_json::json!({
        "outcome":{"type":"succeeded","payload":{"type":"structured_json","value":value}}
    });
    lookup(items, name, args.to_string(), view);
}

#[test]
fn repeated_searches_rediscover_an_already_read_memory_revision() {
    let mut items = vec![];
    memory_check(&mut items, None, 4);
    memory_check(&mut items, Some("first query"), 4);
    assert!(!read_advice(&items));
    memory_check(&mut items, Some("second wording"), 4);
    let original = items.clone();
    assert!(read_advice(&items), "a known note was returned again on two later steps");
    let view = prompt_state(&serde_json::json!({"continuation":{"trigger":"tool_batch"}}), &items);
    let advice = view["repeated_read_observation"].as_str().expect("repeat observation");
    assert!(advice.contains("memory") && !advice.contains("rules/note.md"));
    assert_eq!(items, original);
    items.push(result("memory.update", "{}".into(), false));
    memory_check(&mut items, Some("new information"), 4);
    assert!(!read_advice(&items));
}

#[test]
fn repeated_searches_require_a_read_and_separate_successful_steps_on_the_same_revision() {
    let mut items = vec![];
    for term in ["first", "second", "third"] {
        memory_check(&mut items, Some(term), 4);
    }
    assert!(!read_advice(&items), "discovery alone is not a verified read");
    let mut items = vec![];
    memory_check(&mut items, None, 4);
    memory_check(&mut items, Some("first"), 4);
    let mut changed = items.clone();
    memory_check(&mut changed, Some("revision change"), 5);
    assert!(!read_advice(&changed));
    memory_check(&mut items, Some("second"), 4);
    let mut failed = items.clone();
    if let Some(LogicalConversationItem::ToolResult { is_error, .. }) = failed.last_mut() {
        *is_error = true;
    }
    assert!(!read_advice(&failed));
    let LogicalConversationItem::Assistant { tool_calls: second, .. } = items.remove(4) else {
        unreachable!()
    };
    let LogicalConversationItem::Assistant { tool_calls, .. } = &mut items[2] else {
        unreachable!()
    };
    tool_calls.extend(second);
    assert!(!read_advice(&items), "parallel checks in one step are not repeated steps");
}

#[test]
fn multi_query_or_truncated_results_do_not_trigger_repeated_note_advice() {
    for mode in ["batch", "partial", "more"] {
        let mut items = Vec::new();
        memory_check(&mut items, None, 4);
        for term in ["probe", "second check"] {
            memory_check(&mut items, Some(term), 4);
            let Some(LogicalConversationItem::ToolResult { content, content_hash, .. }) =
                items.last_mut()
            else {
                unreachable!()
            };
            let mut view: serde_json::Value =
                serde_json::from_str(content).expect("parse model-visible tool result");
            let groups = &mut view["outcome"]["payload"]["value"]["results"];
            match mode {
                "batch" => groups
                    .as_array_mut()
                    .expect("search result groups")
                    .push(serde_json::json!({"hits":[],"more":false,"incomplete":false})),
                "partial" => groups[0]["incomplete"] = true.into(),
                _ => groups[0]["more"] = true.into(),
            }
            *content = view.to_string();
            *content_hash = ContentHash::sha256(content.as_bytes());
        }
        assert!(!read_advice(&items), "{mode}");
    }
}

fn lineage_fixture(
    index: usize,
    state: &str,
    updated_at: &str,
    preview: &str,
) -> serde_json::Value {
    let root_id = format!("evt_root_{index:02}");
    serde_json::json!({
        "lineage_id": format!("lin_{index:02}"),
        "session_id": "ses_test",
        "state": state,
        "revision": (index + 1).to_string(),
        "root_user_event_id": root_id,
        "created_at": "2026-12-20T00:00:00Z",
        "updated_at": updated_at,
        "completed_at": null,
        "created_by_turn_task_id": format!("trn_{index:02}"),
        "last_active_turn_task_id": format!("trn_{index:02}"),
        "derived_from_lineage_id": null,
        "completion_gate": {"gate": "unreviewed"},
        "completion_policy": {"policy": "best_effort_balanced"},
        "source_recheck": {
            "compacted": false,
            "crossed_turn": false,
            "resumed": false,
            "source_not_in_context": false,
            "used_child_agent": false,
            "used_query": false,
            "used_steer": false
        },
        "relations": [{
            "relation_id": format!("lrl_{index:02}"),
            "kind": "root",
            "earlier_user_event_id": null,
            "later_user_event_id": root_id,
            "earlier_excerpt": null,
            "later_excerpt": null,
            "created_by_turn_task_id": format!("trn_{index:02}"),
            "created_at": updated_at
        }],
        "sources": [{
            "user_event_id": root_id,
            "source_sequence": 1,
            "content_hash": {"algorithm": "blake3", "hex": "00"},
            "immutable_preview": preview,
            "related_ranges": [],
            "membership": {"membership": "active"},
            "attached_by_turn_task_id": format!("trn_{index:02}"),
            "attached_at": updated_at
        }]
    })
}

#[test]
fn active_task_chain_stays_complete_while_unrelated_background_uses_metadata_handles() {
    let long_preview =
        "制作第十九期英文闲聊影子跟读视频，包含中文与 Emoji 🚀 及换行。\n".repeat(45);
    assert!(long_preview.len() > 2_300);
    let mut lineages = Vec::new();
    let mut open_lineages = Vec::new();
    for i in 0..10 {
        let updated = format!("2026-12-21T00:{i:02}:00Z");
        lineages.push(lineage_fixture(i, "interrupted_resumable", &updated, &long_preview));
        open_lineages.push(format!("lin_{i:02}"));
    }
    let mut parent =
        lineage_fixture(10, "interrupted_resumable", "2026-12-22T01:00:00Z", "前序父任务原文。");
    parent["lineage_id"] = serde_json::json!("lin_parent");
    open_lineages.push("lin_parent".to_owned());
    lineages.push(parent);

    let mut active =
        lineage_fixture(11, "active", "2026-12-28T02:22:20Z", "当前活跃任务完整原文保留，不截断。");
    active["lineage_id"] = serde_json::json!("lin_active");
    active["derived_from_lineage_id"] = serde_json::json!("lin_parent");
    open_lineages.push("lin_active".to_owned());
    lineages.push(active);

    let state = serde_json::json!({
        "turn": {"turn_task_id": "trn_11", "lineage_id": "lin_active", "revision": "1"},
        "session": {"active_lineage": "lin_active", "open_lineages": open_lineages},
        "lineages": lineages,
        "permission_mode": "full_access"
    });
    let before_bytes = serde_json::to_string(&state).expect("original").len();
    assert!(before_bytes > 25_000, "fixture should mirror multi-KB bloat: {before_bytes}");

    let projected = prompt_state(&state, &[]);
    assert!(projected["session"].get("open_lineages").is_none());
    assert_eq!(projected["session"]["active_lineage"], "lin_active");
    assert_eq!(projected["omitted_background_lineages"], 2);

    let active_chain = projected["lineages"].as_array().expect("lineages array");
    assert_eq!(active_chain.len(), 2);
    assert_eq!(active_chain[0], state["lineages"][10], "linked parent must stay verbatim");
    assert_eq!(active_chain[1], state["lineages"][11], "active lineage must stay verbatim");

    let bg = projected["background_lineages"].as_array().expect("background handles");
    assert_eq!(bg.len(), 8);
    assert_eq!(
        bg.iter().map(|l| l["lineage_id"].as_str().expect("lineage_id")).collect::<Vec<_>>(),
        vec!["lin_02", "lin_03", "lin_04", "lin_05", "lin_06", "lin_07", "lin_08", "lin_09"]
    );
    for handle in bg {
        assert_eq!(handle["state"], "interrupted_resumable");
        assert_eq!(handle["source_count"], 1);
        assert!(handle.get("root_user_event_id").is_some());
        assert!(handle.get("revision").is_some());
        assert!(handle.get("updated_at").is_some());
        assert!(handle.get("root_preview").is_none());
        assert!(handle.get("sources").is_none());
        assert!(handle.get("relations").is_none());
        assert!(handle.get("immutable_preview").is_none());
    }
    assert_eq!(
        state["session"]["open_lineages"].as_array().expect("original").len(),
        12,
        "original state must remain unmodified"
    );
}

#[test]
fn no_unrelated_background_lineages_omits_background_fields() {
    let state = serde_json::json!({
        "turn": {"turn_task_id": "trn_00", "lineage_id": "lin_00", "revision": "1"},
        "session": {"active_lineage": "lin_00", "open_lineages": ["lin_00"]},
        "lineages": [
            lineage_fixture(0, "active", "2026-12-28T01:00:00Z", "single active task")
        ]
    });
    let projected = prompt_state(&state, &[]);
    assert_eq!(projected["lineages"].as_array().expect("lineages").len(), 1);
    assert!(projected.get("background_lineages").is_none());
    assert!(projected.get("omitted_background_lineages").is_none());
}

#[test]
fn few_background_lineages_keep_all_handles_deterministically_without_omitted_count() {
    let state = serde_json::json!({
        "turn": {"turn_task_id": "trn_02", "lineage_id": "lin_02", "revision": "1"},
        "session": {"active_lineage": "lin_02", "open_lineages": ["lin_00", "lin_01", "lin_02"]},
        "lineages": [
            lineage_fixture(0, "interrupted_resumable", "2026-12-27T01:00:00Z", "short one"),
            lineage_fixture(1, "suspended_by_topic_switch", "2026-12-27T02:00:00Z", "short two"),
            lineage_fixture(2, "active", "2026-12-27T03:00:00Z", "active task")
        ]
    });
    let first = prompt_state(&state, &[]);
    let second = prompt_state(&state, &[]);
    assert_eq!(first, second);
    assert!(first.get("omitted_background_lineages").is_none());
    let active = first["lineages"].as_array().expect("lineages");
    assert_eq!(active.len(), 1);
    assert_eq!(active[0], state["lineages"][2]);
    let bg = first["background_lineages"].as_array().expect("background");
    assert_eq!(bg.len(), 2);
    assert_eq!(bg[0]["lineage_id"], "lin_00");
    assert_eq!(bg[1]["lineage_id"], "lin_01");
    assert!(bg[0].get("root_preview").is_none());
    assert!(bg[1].get("root_preview").is_none());
}

#[test]
fn task_brief_fields_pass_through_verbatim_and_stay_absent_when_unset() {
    let empty_state = serde_json::json!({
        "turn": {"turn_task_id": "trn_00", "lineage_id": "lin_00", "revision": "1"},
        "session": {"active_lineage": "lin_00", "open_lineages": ["lin_00"]},
        "lineages": [lineage_fixture(0, "active", "2026-12-28T01:00:00Z", "simple q")]
    });
    let projected_empty = prompt_state(&empty_state, &[]);
    assert!(projected_empty.get("active_task_brief").is_none());
    assert!(projected_empty.get("last_archived_task_brief").is_none());

    let active_brief = serde_json::json!({
        "brief_id": "tbr_01ARZ3NDEKTSV4RRFFQ69G5FAV",
        "revision": "2",
        "title": "EP19",
        "goal": "Complete phases 1 through 4 without regression",
        "constraints": ["UTF-8", "Zero regression"],
        "milestones": [{"id": "m1", "title": "Phase 1", "status": "completed"}],
        "linked_user_event_ids": ["evt_01"]
    });
    let archived_ptr = serde_json::json!({
        "brief_id": "tbr_01ARZ3NDEKTSV4RRFFQ69G5FAW",
        "title": "EP18",
        "archived_at": "2026-12-27T12:00:00Z"
    });
    let mut with_brief = empty_state.clone();
    with_brief["active_task_brief"] = active_brief.clone();
    with_brief["last_archived_task_brief"] = archived_ptr.clone();
    let projected = prompt_state(&with_brief, &[]);
    assert_eq!(projected["active_task_brief"], active_brief);
    assert_eq!(projected["last_archived_task_brief"], archived_ptr);
}

#[test]
fn result_todo_accepts_sync_note_so_prompt_state_does_not_duplicate_todo() {
    let turn = TurnTaskId::new();
    let current = todo(turn, 2, &["first", "second"]);
    let mutation = aura_agent_domain::TodoMutationResult::from_state(current.clone());
    assert!(mutation.sync_note.is_some());
    let outcome = ModelVisibleToolResultOutcomeV1::Succeeded {
        payload: ModelVisibleToolSuccessPayloadV1::StructuredJson {
            value: serde_json::to_value(mutation).expect("mutation json"),
        },
    };
    let view = serde_json::json!({"outcome": outcome, "side_effect_state": "committed"});
    let conversation = [result("todo.replace", view.to_string(), false)];
    assert!(!carries_todo(&state(&current), &conversation));
}

#[test]
fn todo_progress_observation_flags_stuck_pending_list_and_stale_updates() {
    let turn = TurnTaskId::new();
    let mut stuck = todo(turn, 2, &["first", "second"]);
    stuck.items[0].status = TodoStatus::Completed;
    let stuck_state = serde_json::json!({
        "turn": {"revision": "3"},
        "todo": stuck,
        "continuation": {"trigger": "tool_batch"},
        "permission_mode": "workspace_read_write"
    });
    let mut items = vec![];
    scan(&mut items, "a", 1, "work step 1");
    let projected = prompt_state(&stuck_state, &items);
    let obs = projected["todo_progress_observation"].as_str().expect("todo observation");
    assert!(obs.contains("current todo revision is \"2\""), "{obs}");

    for trigger in ["initial", "query_answered", "compacted", "recovered"] {
        let non_batch = serde_json::json!({
            "todo": stuck,
            "continuation": {"trigger": trigger},
        });
        assert!(prompt_state(&non_batch, &items).get("todo_progress_observation").is_none());
    }

    let mut active = stuck.clone();
    active.items[1].status = TodoStatus::InProgress;
    let active_state = serde_json::json!({
        "todo": active,
        "continuation": {"trigger": "tool_batch"},
    });
    assert!(prompt_state(&active_state, &items).get("todo_progress_observation").is_none());

    // After 5 work steps without touching todo, flag stale TODO even when one item is in_progress.
    let mut many = vec![];
    for i in 0..5 {
        scan(&mut many, &format!("f{i}"), i + 1, "work");
    }
    let stale_obs = prompt_state(&active_state, &many)["todo_progress_observation"]
        .as_str()
        .expect("stale todo observation")
        .to_owned();
    assert!(stale_obs.contains("current todo revision is \"2\""), "{stale_obs}");

    // A successful todo.update resets the step counter.
    let sync_reply = shows("todo.update", &active);
    let LogicalConversationItem::ToolResult { tool_call_id, .. } = &sync_reply else {
        unreachable!()
    };
    many.push(LogicalConversationItem::Assistant {
        source_event_id: EventId::new(),
        content: None,
        content_hash: None,
        tool_calls: vec![aura_model_domain::LogicalHistoricalToolCall {
            tool_call_id: *tool_call_id,
            tool_id: Some(aura_domain_common::ToolId::new()),
            canonical_name: "todo.update".into(),
            arguments_hash: ContentHash::sha256(b"{}"),
            arguments_json: "{}".into(),
        }],
        provider_history: None,
    });
    many.push(sync_reply);
    assert!(prompt_state(&active_state, &many).get("todo_progress_observation").is_none());
}

#[test]
fn related_source_strips_stale_interrupted_todo_revision_on_resume() {
    let input = serde_json::json!({
        "turn": {"revision": "2"},
        "related_source": {
            "request": {"kind": "recover"},
            "turn": {"revision": "3"},
            "todo": {"revision": "3", "items": []}
        }
    });
    let projected = prompt_state(&input, &[]);
    assert!(projected["related_source"].get("todo").is_none());
    assert_eq!(projected["related_source"]["request"]["kind"], "recover");
    assert_eq!(projected["related_source"]["turn"]["revision"], "3");
}

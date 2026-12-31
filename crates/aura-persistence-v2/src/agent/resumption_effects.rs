//! A continuation does not mint fresh authority to repeat a non-repeatable operation.
use super::{resumption, turns};
use aura_agent_domain::TurnTask;
use aura_execution_contract::SideEffectStateV1;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use aura_tool_contract::{
    NormalizedToolCallInputStateV1 as Input, NormalizedToolCallV1, ToolResultOutcomeV1,
};
use rusqlite::Connection;

fn one_shot(name: &str, args: &serde_json::Value) -> bool {
    match name {
        "peers.dispatch" | "peers.ask" | "agents.spawn" | "agents.send" | "git.push"
        | "git.sync" | "git.commit" | "git.branch" | "browser.click" | "browser.press"
        | "browser.type" => true,
        "http.request" => !args.get("method").and_then(|v| v.as_str()).is_none_or(|s| {
            s.eq_ignore_ascii_case("get")
                || s.eq_ignore_ascii_case("head")
                || s.eq_ignore_ascii_case("options")
        }),
        "tools.call" => args
            .get("tool")
            .or_else(|| args.get("name"))
            .or_else(|| args.get("tool_name"))
            .and_then(|v| v.as_str())
            .is_some_and(|n| n != "tools.call" && one_shot(n, &args["arguments"])),
        _ => false,
    }
}

// Only fold transport defaults. Values inside user JSON, document contents,
// target references and credential choices must remain distinct.
fn canonical_arguments(name: &str, args: &serde_json::Value) -> serde_json::Value {
    let mut value = args.clone();
    let Some(fields) = value.as_object_mut() else { return value };
    fields.retain(|_, v| !v.is_null());
    let mut omit = |key: &str, default: serde_json::Value| {
        if fields.get(key) == Some(&default) {
            fields.remove(key);
        }
    };
    match name {
        "browser.click" => {
            omit("double", false.into());
            omit("button", "left".into());
        }
        "browser.type" => {
            omit("clear", false.into());
            omit("submit", false.into());
        }
        "browser.press" => {
            omit("repeat", 1.into());
            omit("hold_ms", 0.into());
        }
        "agents.spawn" => {
            omit("worktree", false.into());
            omit("read_paths", serde_json::json!([]));
        }
        "git.push" => omit("set_upstream", false.into()),
        "git.commit" => {
            omit("staged_only", false.into());
            omit("paths", serde_json::json!([]));
        }
        "http.request" => omit("headers", serde_json::json!([])),
        _ => {}
    }
    if name == "http.request" {
        if let Some(serde_json::Value::String(method)) = fields.get_mut("method") {
            method.make_ascii_uppercase();
        }
        if let Some(headers) = fields.get_mut("headers").and_then(|v| v.as_array_mut()) {
            for header in headers {
                if let Some(serde_json::Value::String(key)) = header.get_mut("name") {
                    key.make_ascii_lowercase();
                }
            }
        }
        if let Some(body) = fields.get_mut("body").and_then(|v| v.as_object_mut())
            && body.get("kind").and_then(|v| v.as_str()) == Some("text")
            && body.get("content_type").is_some_and(serde_json::Value::is_null)
        {
            body.remove("content_type");
        }
    }
    value
}

fn same_effect(name: &str, args: &serde_json::Value, prior: &serde_json::Value) -> bool {
    if args == prior {
        return true;
    }
    // A changed graph revision alone does not turn an accepted task into new work.
    // Avoid issuing even part of a multi-recipient call a second time.
    match name {
        "peers.dispatch" => {
            args["graph_id"] == prior["graph_id"]
                && args["task"] == prior["task"]
                && args["targets"].as_array().zip(prior["targets"].as_array()).is_some_and(
                    |(targets, dispatched)| {
                        targets.iter().any(|target| dispatched.contains(target))
                    },
                )
        }
        "peers.ask" => {
            args["graph_id"] == prior["graph_id"]
                && args["target"] == prior["target"]
                && args["question"] == prior["question"]
        }
        _ => canonical_arguments(name, args) == canonical_arguments(name, prior),
    }
}

/// Decide before any resolution or approvals, so a refused repeat still gets a
/// normal paired tool result. The dispatch boundary checks the same receipts again.
pub fn repeated_calls<'a>(
    db: &Connection,
    turn_id: aura_domain_common::TurnTaskId,
    calls: impl IntoIterator<Item = (&'a NormalizedToolCallV1, &'a str)>,
) -> StoreResult<std::collections::BTreeSet<aura_domain_common::ToolCallId>> {
    let mut denied = std::collections::BTreeSet::new();
    if resumption::previous(db, turn_id)?.is_none() {
        return Ok(denied);
    }
    let turn = turns::load(db, turn_id)?;
    for (call, name) in calls {
        if repeated(db, &turn, call, name)? {
            denied.insert(call.tool_call_id);
        }
    }
    Ok(denied)
}

pub(super) fn check(
    db: &Connection,
    turn: &TurnTask,
    call: &NormalizedToolCallV1,
    name: &str,
) -> StoreResult<()> {
    if repeated(db, turn, call, name)? {
        return Err(Error::Invalid("agent.already_attempted_effect"));
    }
    Ok(())
}

fn repeated(
    db: &Connection,
    turn: &TurnTask,
    call: &NormalizedToolCallV1,
    name: &str,
) -> StoreResult<bool> {
    let Input::Ready { arguments, .. } = &call.input else { return Ok(false) };
    if matches!(name, "shell.powershell" | "shell.cmd") {
        return resumption::blocks_command(db, turn.turn_task_id, arguments);
    }
    if !one_shot(name, arguments) {
        return Ok(false);
    }
    let tool = call.definition_ref.as_ref().ok_or(Error::Conflict)?.tool_id;
    let mut next = resumption::previous(db, turn.turn_task_id)?;
    if next.is_none() {
        return Ok(false);
    }
    // A locally coordinated delivery may have a success receipt without a backend operation.
    // A refusal without an attempt does not prevent a later authorized call.
    let mut query = db.prepare(
        "SELECT c.id FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
          WHERE b.session_id=?1 AND json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?2
          AND json_extract(c.payload,'$.call.definition_ref.tool_id')=?3
          AND (c.operation_id IS NOT NULL OR json_extract(c.payload,'$.result.outcome.type')='succeeded')",
    )?;
    let mut seen = std::collections::BTreeSet::new();
    while let Some(point) = next {
        if !seen.insert(point.turn_task_id) || seen.len() > 256 {
            return Err(Error::Conflict);
        }
        let source = turns::load(db, point.turn_task_id)?;
        if source.root_user_event_id != turn.root_user_event_id
            || source.session_id != turn.session_id
        {
            return Err(Error::Conflict);
        }
        let scope =
            [turn.session_id.to_string(), source.agent_run_id.to_string(), tool.to_string()];
        for id in query.query_map(scope, |row| row.get::<_, String>(0))? {
            let old = crate::tool::execution::call(db, id?.parse().map_err(|_| Error::Conflict)?)?;
            let Input::Ready { arguments: prior, .. } = &old.call.input else { continue };
            if !same_effect(name, arguments, prior) {
                continue;
            }
            if old.result.is_none_or(|receipt| {
                matches!(
                    receipt.side_effect_state,
                    SideEffectStateV1::FullyApplied
                        | SideEffectStateV1::PartiallyApplied
                        | SideEffectStateV1::Unknown
                        | SideEffectStateV1::Unassessed
                ) || matches!(
                    receipt.outcome,
                    ToolResultOutcomeV1::Succeeded | ToolResultOutcomeV1::Indeterminate { .. }
                )
            }) {
                return Ok(true);
            }
        }
        next = resumption::previous(db, source.turn_task_id)?;
    }
    Ok(false)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn an_implicit_http_get_can_be_used_to_reconcile_a_prior_submission() {
        assert!(!one_shot(
            "http.request",
            &serde_json::json!({"url":"https://review.test/receipt"})
        ));
    }

    #[test]
    fn a_fresh_graph_revision_or_target_order_does_not_send_a_peer_the_same_job_again() {
        let dispatch = |rev: u64, targets: &[&str], task: &str| serde_json::json!({"graph_id":"graph","graph_revision":rev,"targets":targets,"task":task});
        let old = dispatch(1, &["one", "two"], "review");
        let again = |targets: &[&str], task: &str| {
            same_effect("peers.dispatch", &dispatch(2, targets, task), &old)
        };
        assert!(again(&["two", "one"], "review"));
        assert!(again(&["two", "three"], "review"));
        assert!(!again(&["three"], "review"));
        assert!(!again(&["one"], "different"));
        let question = serde_json::json!({"graph_id":"graph","graph_revision":1,"target":"one","question":"ready?"});
        let mut fresh = question.clone();
        fresh["graph_revision"] = 2.into();
        assert!(same_effect("peers.ask", &fresh, &question));
        fresh["target"] = "two".into();
        assert!(!same_effect("peers.ask", &fresh, &question));
    }

    #[test]
    fn explicit_defaults_do_not_repeat_a_push_click_or_post() {
        use serde_json::json;
        let url = "https://review.test/entry";
        let write = json!({"url":url,"method":"POST","body":{"kind":"text","text":"one"}});
        let mut later = json!({"url":url,"method":"POST","headers":[],"credential":null,
            "body":{"kind":"text","text":"one","content_type":null}});
        assert!(same_effect("http.request", &later, &write));
        later["body"]["text"] = "another".into();
        assert!(!same_effect("http.request", &later, &write));
        let first = json!({"ref":"e5"});
        let click = json!({"ref":"e5","page":null,"double":false,"button":"left"});
        assert!(same_effect("browser.click", &click, &first));
        assert!(!same_effect("browser.click", &json!({"ref":"e5","page":"p1"}), &first));
        assert!(!same_effect("browser.click", &json!({"ref":"e6"}), &first));
        assert!(same_effect(
            "git.push",
            &json!({"remote":"origin","set_upstream":false}),
            &json!({"remote":"origin"})
        ));
    }

    #[test]
    fn team_work_and_messages_are_effects_but_querying_the_same_result_remains_safe() {
        let spawn = serde_json::json!({"name":"advice", "task":{"objective":"review"}});
        let mut expanded = spawn.clone();
        expanded["read_paths"] = serde_json::json!([]);
        expanded["worktree"] = false.into();
        assert!(one_shot("agents.spawn", &spawn));
        assert!(one_shot("agents.send", &serde_json::json!({"agent":"a1","text":"ok"})));
        assert!(same_effect("agents.spawn", &spawn, &expanded));
        assert!(!one_shot("agents.result", &serde_json::json!({"agent":"a1"})));
        assert!(!one_shot("peers.status", &serde_json::json!({})));
    }
    #[test]
    fn read_only_queries_remain_available_while_dispatch_and_submissions_are_guarded() {
        let args = serde_json::json!({"method":"get"});
        assert!(!one_shot("http.request", &args));
        assert!(!one_shot("browser.snapshot", &args));
        assert!(one_shot("peers.dispatch", &args));
        assert!(one_shot("http.request", &serde_json::json!({"method":"POST"})));
        assert!(one_shot("tools.call", &serde_json::json!({"name":"git.push","arguments":{}})));
        assert!(one_shot(
            "tools.call",
            &serde_json::json!({"tool":"peers.dispatch","arguments":{}})
        ));
    }
}

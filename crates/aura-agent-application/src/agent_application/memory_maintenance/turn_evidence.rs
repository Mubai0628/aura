//! Full-turn high-signal evidence extraction for background memory maintenance.
//! Captures mid-turn user interventions (additions and query answers) and
//! failure-to-recovery pairs without flooding the prompt with routine reads.
use aura_agent_domain::TurnTask;
use aura_domain_common::AgentRunId;
use aura_persistence_core::{Connection, StoreResult};
use aura_tool_contract::ToolCallStatusV1;
use aura_tool_projection::{
    AgentToolActivityEntry, AgentToolActivityRequest, ToolResultOutcomeSummaryView,
};
use serde_json::{Value, json};
use std::collections::BTreeSet;

const MAX_INTERVENTIONS: usize = 16;
const MAX_INTERVENTION_CHARS: usize = 4_000;
const MAX_TOOL_SCAN: usize = 300;
const MAX_FAILURES: usize = 12;
const MAX_KEY_ACTIONS: usize = 15;
const FALLBACK_RECENT_CALLS: usize = 8;

pub(super) struct TurnEvidence {
    pub user_interventions: Vec<Value>,
    pub intervention_texts: Vec<String>,
    pub failures_and_recoveries: Vec<Value>,
    pub failure_texts: Vec<String>,
    pub key_actions: Vec<Value>,
    pub action_texts: Vec<String>,
    pub registry: Option<aura_tool_contract::ToolRegistrySnapshotRef>,
}

pub(super) fn collect_user_interventions(
    db: &Connection,
    turn: &TurnTask,
) -> StoreResult<(Vec<Value>, Vec<String>)> {
    use aura_persistence_v2::agent::{inbox, query, session};
    let addition_ids: BTreeSet<_> = inbox::consumed(db, turn.turn_task_id)?
        .into_iter()
        .flat_map(|group| group.user_event_ids)
        .filter(|id| *id != turn.root_user_event_id)
        .collect();
    let query_ids: BTreeSet<_> = query::events(db, turn.turn_task_id)?.into_iter().collect();
    let mut all_ids = Vec::with_capacity(addition_ids.len() + query_ids.len());
    for id in &addition_ids {
        all_ids.push(*id);
    }
    for id in &query_ids {
        if !addition_ids.contains(id) {
            all_ids.push(*id);
        }
    }
    if all_ids.is_empty() {
        return Ok((Vec::new(), Vec::new()));
    }
    let messages = session::ordered_messages(db, turn.session_id, all_ids)?;
    let mut items = Vec::new();
    let mut texts = Vec::new();
    let mut remaining = MAX_INTERVENTION_CHARS;
    for msg in messages.into_iter().take(MAX_INTERVENTIONS) {
        if remaining == 0 {
            break;
        }
        let is_addition = addition_ids.contains(&msg.event_id);
        let raw = if is_addition {
            msg.text.trim().to_owned()
        } else {
            aura_agent_domain::query_reply_words(msg.text.trim()).unwrap_or_default()
        };
        let cleaned = raw.trim();
        if cleaned.is_empty() {
            continue;
        }
        let take = remaining.min(1_000);
        let clipped: String = cleaned.chars().take(take).collect();
        remaining = remaining.saturating_sub(clipped.chars().count());
        let kind = if is_addition { "addition" } else { "query_answer" };
        texts.push(clipped.clone());
        items.push(json!({ "kind": kind, "text": clipped }));
    }
    Ok((items, texts))
}

pub(super) fn collect_turn_evidence(
    db: &Connection,
    turn: &TurnTask,
    run: AgentRunId,
) -> StoreResult<TurnEvidence> {
    let (user_interventions, intervention_texts) = collect_user_interventions(db, turn)?;
    let ids = aura_persistence_v2::tool::execution::run_call_ids(
        db,
        turn.session_id,
        run,
        MAX_TOOL_SCAN,
    )?;

    if ids.is_empty() {
        return Ok(TurnEvidence {
            user_interventions,
            intervention_texts,
            failures_and_recoveries: Vec::new(),
            failure_texts: Vec::new(),
            key_actions: Vec::new(),
            action_texts: Vec::new(),
            registry: None,
        });
    }

    let mut calls: Vec<AgentToolActivityEntry> = Vec::with_capacity(ids.len());
    for chunk in ids.chunks(100) {
        let page = aura_persistence_v2::tool::activity::page(
            db,
            &AgentToolActivityRequest {
                session_id: turn.session_id,
                before_call_id: None,
                limit: 100,
                call_ids: Some(chunk.to_vec()),
            },
        )?;
        calls.extend(page.calls);
    }

    let registry = calls.first().and_then(|first| {
        aura_persistence_v2::tool::execution::batch(db, first.summary.tool_batch_id)
            .ok()
            .map(|b| b.batch.registry_snapshot_ref)
    });

    let mut failures_and_recoveries = Vec::new();
    let mut failure_texts = Vec::new();
    let mut seen_failure_keys = BTreeSet::new();
    for (idx, entry) in calls.iter().enumerate() {
        if !is_notable_failure(entry) {
            continue;
        }
        let tool_name = entry.summary.display_name.clone();
        let title = bounded(&entry.display.title, 200);
        let summary = bounded(&entry.display.summary, 400);
        let error_code = entry.summary.error_code.as_ref().map(|c| c.to_string());
        let error_class = entry.summary.error_class.map(|c| format!("{c:?}").to_ascii_lowercase());
        let outcome_label = format_outcome(entry);
        let dedup_key = format!(
            "{}:{}:{}",
            tool_name.to_ascii_lowercase(),
            error_code.as_deref().unwrap_or(""),
            bounded(&summary, 100).to_ascii_lowercase()
        );
        if !seen_failure_keys.insert(dedup_key) {
            continue;
        }
        if failures_and_recoveries.len() >= MAX_FAILURES {
            break;
        }
        let recovery = find_recovery(db, run, &calls[idx + 1..], &tool_name);
        let mut obj = json!({
            "tool": tool_name,
            "title": title,
            "status": outcome_label,
            "summary": summary,
        });
        if let Some(code) = &error_code {
            obj["error_code"] = json!(code);
        }
        if let Some(class) = &error_class {
            obj["error_class"] = json!(class);
        }
        if let Some(target) = entry.display.target.as_deref().filter(|s| !s.is_empty()) {
            obj["target"] = json!(bounded(target, 160));
        }
        let mut text = format!("{tool_name} {title} {summary}");
        if let Some(detail) = aura_persistence_v2::tool::execution::call_command_detail(
            db,
            entry.summary.tool_call_id,
            run,
        )
        .ok()
        .flatten()
        {
            if let Some(cmd) = detail.command {
                text.push(' ');
                text.push_str(&cmd);
                obj["command"] = json!(cmd);
            }
            if let Some(err) = detail.error_snippet {
                text.push(' ');
                text.push_str(&err);
                obj["error_output"] = json!(err);
            }
        }
        if let Some(rec) = recovery {
            text.push(' ');
            text.push_str(&rec.1);
            obj["recovery"] = rec.0;
        }
        failure_texts.push(text);
        failures_and_recoveries.push(obj);
    }

    let mut key_actions = Vec::new();
    let mut action_texts = Vec::new();
    let high_signal: Vec<&AgentToolActivityEntry> =
        calls.iter().filter(|entry| !is_routine_read(entry)).collect();
    let chosen: Vec<&AgentToolActivityEntry> = if !high_signal.is_empty() {
        let start = high_signal.len().saturating_sub(MAX_KEY_ACTIONS);
        high_signal[start..].to_vec()
    } else {
        let start = calls.len().saturating_sub(FALLBACK_RECENT_CALLS);
        calls[start..].iter().collect()
    };
    for entry in chosen {
        let title = bounded(&entry.display.title, 200);
        let summary = bounded(&entry.display.summary, 320);
        action_texts.push(format!("{title} {summary}"));
        key_actions.push(json!({
            "tool": entry.summary.display_name,
            "title": title,
            "status": format_outcome(entry),
            "summary": summary,
            "side_effect": entry.summary.side_effect_state,
        }));
    }

    Ok(TurnEvidence {
        user_interventions,
        intervention_texts,
        failures_and_recoveries,
        failure_texts,
        key_actions,
        action_texts,
        registry,
    })
}

fn is_notable_failure(entry: &AgentToolActivityEntry) -> bool {
    if entry.summary.status == ToolCallStatusV1::RecoveryRequired
        || entry.summary.error_class.is_some()
        || entry.summary.error_code.is_some()
    {
        return true;
    }
    if let Some(outcome) = entry.summary.outcome {
        match outcome {
            ToolResultOutcomeSummaryView::Succeeded => {}
            ToolResultOutcomeSummaryView::Failed
            | ToolResultOutcomeSummaryView::OperationRejected
            | ToolResultOutcomeSummaryView::Indeterminate { .. }
            | ToolResultOutcomeSummaryView::NotExecuted { .. }
            | ToolResultOutcomeSummaryView::Cancelled { .. } => return true,
        }
    }
    summary_shows_nonzero_exit(&entry.display.summary)
}

fn summary_shows_nonzero_exit(summary: &str) -> bool {
    let lower = summary.to_ascii_lowercase();
    for marker in ["退出码 ", "退出码=", "exit code ", "exit_code=", "exit code: "] {
        if let Some(pos) = lower.find(marker) {
            let rest = lower[pos + marker.len()..].trim_start();
            let digits: String =
                rest.chars().take_while(|c| c.is_ascii_digit() || *c == '-').collect();
            if let Ok(code) = digits.parse::<i64>()
                && code != 0
            {
                return true;
            }
        }
    }
    false
}

fn find_recovery(
    db: &Connection,
    run: AgentRunId,
    later: &[AgentToolActivityEntry],
    failed_tool: &str,
) -> Option<(Value, String)> {
    let window = &later[..later.len().min(4)];
    let family = failed_tool.split('.').next().unwrap_or(failed_tool);
    let best = window
        .iter()
        .find(|entry| {
            !is_notable_failure(entry)
                && matches!(entry.summary.outcome, Some(ToolResultOutcomeSummaryView::Succeeded))
                && entry.summary.display_name == failed_tool
        })
        .or_else(|| {
            window.iter().find(|entry| {
                !is_notable_failure(entry)
                    && matches!(
                        entry.summary.outcome,
                        Some(ToolResultOutcomeSummaryView::Succeeded)
                    )
                    && (entry.summary.display_name.starts_with(family) || !is_routine_read(entry))
            })
        })?;
    let title = bounded(&best.display.title, 180);
    let summary = bounded(&best.display.summary, 300);
    let mut text = format!("{title} {summary}");
    let mut obj = json!({
        "tool": best.summary.display_name,
        "title": title,
        "summary": summary,
    });
    if let Some(cmd) = aura_persistence_v2::tool::execution::call_command_detail(
        db,
        best.summary.tool_call_id,
        run,
    )
    .ok()
    .flatten()
    .and_then(|d| d.command)
    {
        text.push(' ');
        text.push_str(&cmd);
        obj["command"] = json!(cmd);
    }
    Some((obj, text))
}

fn is_routine_read(entry: &AgentToolActivityEntry) -> bool {
    if is_notable_failure(entry) {
        return false;
    }
    let name = entry.summary.display_name.to_ascii_lowercase();
    matches!(
        name.as_str(),
        "fs.read"
            | "fs.list"
            | "fs.find"
            | "fs.search"
            | "fs.stat"
            | "memory.search"
            | "memory.read"
            | "git.status"
            | "git.diff"
            | "git.log"
    )
}

fn format_outcome(entry: &AgentToolActivityEntry) -> &'static str {
    match entry.summary.outcome {
        Some(ToolResultOutcomeSummaryView::Succeeded)
            if !summary_shows_nonzero_exit(&entry.display.summary) =>
        {
            "succeeded"
        }
        Some(ToolResultOutcomeSummaryView::Succeeded) => "nonzero_exit",
        Some(ToolResultOutcomeSummaryView::OperationRejected) => "rejected",
        Some(ToolResultOutcomeSummaryView::Failed) => "failed",
        Some(ToolResultOutcomeSummaryView::Cancelled { .. }) => "cancelled",
        Some(ToolResultOutcomeSummaryView::NotExecuted { .. }) => "not_executed",
        Some(ToolResultOutcomeSummaryView::Indeterminate { .. }) => "indeterminate",
        None if entry.summary.status == ToolCallStatusV1::RecoveryRequired => "recovery_required",
        None => "unknown",
    }
}

fn bounded(text: &str, limit: usize) -> String {
    text.chars().take(limit).collect()
}

//! A continuation has its own run and immutable receipts, but no second user event.
mod attempts;
mod checkpoint_activity;
mod file_scope;
pub mod interruption;
mod operations;
mod restore;
use super::{application, facts, lineage, mode, session, turns, work};
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, record};
pub use checkpoint_activity::checkpoint_activity;
pub use file_scope::{ChangeScope, change_scope, change_scope_with_runtime};
pub(super) use interruption::blocks_command;
pub use interruption::{Interruption, ObservedCommand, ReviewedInterruption};
pub use operations::LiveOperation;
pub use restore::FileRestoreClaim;
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, PartialEq, Eq)]
pub struct ResumePoint {
    pub session_id: SessionId,
    pub turn_task_id: TurnTaskId,
    pub root_user_event_id: EventId,
    pub revision: Revision,
}

impl From<&TurnTask> for ResumePoint {
    fn from(turn: &TurnTask) -> Self {
        Self {
            session_id: turn.session_id,
            turn_task_id: turn.turn_task_id,
            root_user_event_id: turn.root_user_event_id,
            revision: turn.revision,
        }
    }
}

pub fn previous(db: &Connection, id: TurnTaskId) -> StoreResult<Option<ResumePoint>> {
    facts::latest(db, &id.to_string(), "agent.resume_point")
}

pub fn successor(db: &Connection, point: ResumePoint) -> StoreResult<Option<AgentRunId>> {
    let id: Option<TurnTaskId> =
        facts::latest(db, &point.turn_task_id.to_string(), "agent.successor")?;
    id.map(|id| {
        if previous(db, id)? != Some(point) {
            return Err(Error::Conflict);
        }
        Ok(turns::load(db, id)?.agent_run_id)
    })
    .transpose()
}

pub fn verify(
    db: &Connection,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
) -> StoreResult<TurnTask> {
    let (source, pending) = inspect(db, point, confirmed)?;
    if pending.is_some() {
        return Err(Error::Invalid("agent.continue_review_required"));
    }
    Ok(source)
}

/// Manual continuation proceeds directly over settled unknown operations and prior-process
/// leftovers so the model can inspect current workspace state; it blocks only while an unexpired
/// operation lease, a current-process active attempt, or a live/unverified OS process exists.
pub fn verify_manual(
    db: &Connection,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
    core_started_at: Option<UtcTimestamp>,
    observe: impl Fn(u32, UtcTimestamp) -> InterruptedProcessState,
) -> StoreResult<TurnTask> {
    let source = verify_source(db, point, confirmed)?;
    let status = operations::status(db, &source, core_started_at)?;
    if !status.live.is_empty() {
        return Err(Error::Invalid("agent.continue_live_operation"));
    }
    let commands = interruption::observed_commands(db, &source, &status)?;
    if commands.iter().any(|cmd| observe(cmd.pid, cmd.started) != InterruptedProcessState::Ended) {
        return Err(Error::Invalid("agent.continue_review_required"));
    }
    Ok(source)
}

/// Check the same source and operation bindings before refreshing the files.
pub fn require_interruption(
    db: &Connection,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
) -> StoreResult<()> {
    inspect(db, point, confirmed)?.1.ok_or(Error::Invalid("agent.continue_review_changed"))?;
    Ok(())
}

fn inspect(
    db: &Connection,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
) -> StoreResult<(TurnTask, Option<Interruption>)> {
    let source = verify_source(db, point, confirmed)?;
    let status = operations::status(db, &source, None)?;
    let pending = interruption::candidate(db, &source, &status)?;
    if !status.uncertain.is_empty() && pending.is_none() {
        return Err(Error::Invalid("agent.continue_unsettled"));
    }
    Ok((source, pending))
}

fn verify_source(
    db: &Connection,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
) -> StoreResult<TurnTask> {
    let source = turns::load(db, point.turn_task_id)?;
    let state = session::load(db, point.session_id)?;
    let latest: Option<String> = db
        .query_row(
            "SELECT id FROM turn_tasks WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1",
            [point.session_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    if point != ResumePoint::from(&source)
        || !source.state.terminal()
        || matches!(source.state, TurnTaskState::Completed { .. })
        || state.active_turn.is_some()
        || !state.pending_user_event_ids.is_empty()
        || latest.as_deref() != Some(confirmed.unwrap_or(point.turn_task_id).to_string().as_str())
        || (confirmed.is_some() && source.mode != AgentTaskMode::Normal)
        || successor(db, point)?.is_some()
        || crate::workspace::session(db, point.session_id)?
            .is_none_or(|s| s.workspace_id != source.workspace_id)
    {
        return Err(Error::Invalid("agent.continue_stale"));
    }
    match (
        application::purpose(db, source.agent_run_id)?,
        super::peer_input::delivery(db, &source)?,
    ) {
        (AgentTaskPurpose::Conversation, None) => {}
        (AgentTaskPurpose::PeerDispatch, Some(delivery)) => {
            super::peer_input::verify_continuation(db, &source, &delivery)?
        }
        _ => return Err(Error::Invalid("agent.continue_stale")),
    }
    if let Some((reason, _)) =
        facts::latest::<(String, bool)>(db, &source.agent_run_id.to_string(), "agent.stopped")?
        && matches!(reason.as_str(), "agent.mode_paused" | "agent.mode_terminated")
    {
        return Err(Error::Invalid("agent.continue_mode_changed"));
    }
    // These immutable bytes must still be owned by this conversation. Check them before
    // starting another run rather than silently constructing an input with missing parts.
    if let Some((_, attachments)) = super::attachments::of_message(db, point.root_user_event_id)? {
        for attachment in attachments {
            if let AgentMessageAttachment::Image { artifact_id, byte_length, .. }
            | AgentMessageAttachment::Text { artifact_id, byte_length, .. } = attachment
                && super::attachments::sent_by_user(db, point.session_id, artifact_id)?
                    .is_none_or(|(_, size)| size != byte_length)
            {
                return Err(Error::Invalid("agent.attachment_missing"));
            }
        }
    }
    Ok(source)
}

/// Recheck the point and reserve the unique successor in the transaction that publishes its run.
pub fn start(
    tx: &Transaction<'_>,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
    reviewed: Option<&ReviewedInterruption>,
    bundle: PromptBundleSnapshotId,
    at: UtcTimestamp,
) -> StoreResult<TurnTask> {
    let (source, pending) = inspect(tx, point, confirmed)?;
    let decision = interruption::validate(
        pending.as_ref(),
        reviewed,
        confirmed.unwrap_or(point.turn_task_id),
    )?;
    finish_start(tx, &source, point, decision, bundle, at)
}

/// Manual continuation variant that permits settled unknown operations and prior-process
/// leftovers, rejecting only truly live operations or unstopped shell processes.
pub fn start_manual(
    tx: &Transaction<'_>,
    point: ResumePoint,
    confirmed: Option<TurnTaskId>,
    core_started_at: Option<UtcTimestamp>,
    observe: impl Fn(u32, UtcTimestamp) -> InterruptedProcessState,
    bundle: PromptBundleSnapshotId,
    at: UtcTimestamp,
) -> StoreResult<TurnTask> {
    let source = verify_manual(tx, point, confirmed, core_started_at, observe)?;
    finish_start(tx, &source, point, None, bundle, at)
}

fn finish_start(
    tx: &Transaction<'_>,
    source: &TurnTask,
    point: ResumePoint,
    decision: Option<interruption::Decision>,
    bundle: PromptBundleSnapshotId,
    at: UtcTimestamp,
) -> StoreResult<TurnTask> {
    let turn = if let Some(delivery) = super::peer_input::delivery(tx, source)? {
        super::peer_input::create_run(tx, &delivery, bundle, at, Some(source))?
    } else {
        let mut user = session::user_message(tx, point.session_id, point.root_user_event_id)?;
        user.at = at;
        super::lifecycle::start_bound(
            tx,
            &user,
            source.mode,
            None,
            bundle,
            AgentTaskPurpose::Conversation,
            Some(source),
        )?
    };
    let related = AgentRelatedTurnRequest {
        session_id: source.session_id,
        source_turn_task_id: source.turn_task_id,
        expected_revision: source.revision,
        kind: AgentRelatedTurnKind::Recover,
        goal_budget: None,
    };
    facts::append(
        tx,
        EventId::new(),
        &turn.turn_task_id.to_string(),
        "agent.resume_point",
        &point,
        at,
    )?;
    facts::append(
        tx,
        EventId::new(),
        &turn.turn_task_id.to_string(),
        "agent.related_turn",
        &related,
        at,
    )?;
    facts::append(
        tx,
        EventId::new(),
        &point.turn_task_id.to_string(),
        "agent.successor",
        &turn.turn_task_id,
        at,
    )?;
    if let Some(decision) = decision {
        facts::append(
            tx,
            EventId::new(),
            &turn.turn_task_id.to_string(),
            "agent.interruption_reviewed",
            &decision,
            at,
        )?;
    }
    let todo = work::todo(tx, source.turn_task_id)?;
    if !todo.items.is_empty() {
        let empty = work::todo(tx, turn.turn_task_id)?;
        let next = TodoState {
            revision: Revision::new(empty.revision.value() + 1),
            turn_task_id: turn.turn_task_id,
            items: todo.items,
        };
        work::save_todo(tx, &empty, &next, at)?;
    }
    Ok(turn)
}

pub(super) fn bind_mode(
    tx: &Transaction<'_>,
    source: &TurnTask,
    id: TurnTaskId,
    at: UtcTimestamp,
) -> StoreResult<(AgentTaskMode, Option<GoalBudget>, Option<GoalState>)> {
    let episode = mode::load(tx, source.session_id)?.filter(|e| e.is_active_special());
    if let Some(current) = episode {
        if current.paused
            || current.mode != source.mode
            || current.started_turn_task_id != Some(source.turn_task_id)
        {
            return Err(Error::Invalid("agent.continue_mode_changed"));
        }
        let mut next = current.clone();
        next.started_turn_task_id = Some(id);
        next.revision =
            Revision::new(current.revision.value().checked_add(1).ok_or(Error::Conflict)?);
        next.updated_at = at;
        next.disposition_required = false;
        if current.mode == AgentTaskMode::Goal {
            let goal = work::goal(tx, source.turn_task_id)?;
            let budget = current.goal_budget.as_ref().unwrap_or(&goal.budget);
            if goal.completed
                || budget.max_turns.is_some_and(|n| goal.consumed_turns >= n)
                || budget.max_tokens.is_some_and(|n| goal.consumed_tokens >= n)
            {
                return Err(Error::Invalid("agent.continue_budget_exhausted"));
            }
            next.inherited_goal = Some(goal);
        }
        mode::save(tx, Some(&current), &next, at)?;
        return Ok((next.mode, next.goal_budget, next.inherited_goal));
    }
    if source.mode != AgentTaskMode::Normal {
        return Err(Error::Invalid("agent.continue_mode_changed"));
    }
    Ok((source.mode, None, None))
}

pub(super) fn derive(
    tx: &Transaction<'_>,
    source: &TurnTask,
    next: &mut TaskLineage,
) -> StoreResult<()> {
    let old = lineage::load(tx, source.lineage_id)?;
    if old.session_id != source.session_id
        || old.state.is_closed()
        || old.root_user_event_id != source.root_user_event_id
        || old.sources.first().is_none_or(|s| s.membership != SourceMembership::Active)
    {
        return Err(Error::Invalid("agent.continuation_invalid"));
    }
    next.sources = old.sources;
    next.relations = old.relations;
    next.completion_policy = old.completion_policy;
    next.derived_from_lineage_id = Some(old.lineage_id);
    next.source_recheck = old.source_recheck;
    next.source_recheck.resumed = true;
    next.source_recheck.crossed_turn = true;
    lineage::insert_checked(tx, next)
}

/// Bounded proof references for the new model, even when the raw tool history was compacted.
/// The ids point at the original journal. They grant no authority to run the calls again.
pub(super) fn progress(
    db: &Connection,
    source: &TurnTask,
    current: TurnTaskId,
) -> StoreResult<serde_json::Value> {
    let mut statement=db.prepare(
        "SELECT c.id,o.id,o.kind,o.state,r.side_effect,r.outcome,json_extract(c.payload,'$.call.input.arguments.page')
         FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
         LEFT JOIN operations o ON o.id=c.operation_id
         LEFT JOIN execution_results r ON r.operation_id=o.id AND r.ordinal=(
           SELECT max(ordinal) FROM execution_results WHERE operation_id=o.id)
         WHERE b.session_id=?1 AND json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?2
         ORDER BY b.rowid DESC,c.ordinal DESC LIMIT 49")?;
    let mut operations=statement.query_map([source.session_id.to_string(),source.agent_run_id.to_string()],|row|{
        let read=|i|row.get::<_,Option<String>>(i);
        let page=row.get::<_,rusqlite::types::Value>(6)?;
        let handoff=match page{rusqlite::types::Value::Text(id) if id.strip_prefix('p').is_some_and(|s|!s.is_empty()&&s.len()<=4&&s.bytes().all(|c|c.is_ascii_digit()))=>Some(id),_=>None};
        Ok(serde_json::json!({"call":read(0)?,"operation":read(1)?,"kind":read(2)?,"handed_page":handoff,
            "state":read(3)?,"effect":read(4)?,"outcome":read(5)?.map(|v|v.chars().take(100).collect::<String>())}))
    })?.collect::<Result<Vec<_>,_>>()?;
    let earlier = operations.len() > 48;
    operations.truncate(48);
    operations.reverse();
    let stopped_event: Option<String> = db
        .query_row(
            "SELECT payload FROM events WHERE owner=?1 AND kind='agent.stopped' ORDER BY sequence LIMIT 1",
            [source.agent_run_id.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    let cause = if let Some(payload) = stopped_event {
        let (reason, cancelled): (String, bool) = record::decode(&payload)?;
        Some(crate::agent::model_context::stop_cause(db, source.agent_run_id, &reason, cancelled)?)
    } else {
        None
    };
    let automatic = crate::agent::restart_continuation::view(db, current)?.is_some();
    let unknown = record::encode(&aura_execution_contract::SideEffectStateV1::Unknown)?;
    let mut interrupted_stmt = db.prepare(
        "SELECT c.id, o.id, o.kind, o.state, r.side_effect
         FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
         JOIN operations o ON o.id=c.operation_id
         LEFT JOIN execution_results r ON r.operation_id=o.id AND r.ordinal=(
           SELECT max(ordinal) FROM execution_results WHERE operation_id=o.id)
         WHERE b.session_id=?1 AND json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?2
           AND (o.state NOT IN ('succeeded','failed','cancelled') OR r.side_effect IS ?3)
         ORDER BY b.rowid, c.ordinal LIMIT 48",
    )?;
    let interrupted_operations = interrupted_stmt
        .query_map(
            [source.session_id.to_string(), source.agent_run_id.to_string(), unknown],
            |row| {
                let call_raw: String = row.get(0)?;
                let op_raw: String = row.get(1)?;
                let kind: String = row.get(2)?;
                let state: String = row.get(3)?;
                let effect: Option<String> = row.get(4)?;
                Ok((call_raw, op_raw, kind, state, effect))
            },
        )?
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .map(|(call_raw, op_raw, kind, state, effect)| {
            let summary = call_raw
                .parse::<ToolCallId>()
                .ok()
                .and_then(|id| operations::call_summary(db, id).ok().flatten());
            serde_json::json!({
                "call": call_raw,
                "operation": op_raw,
                "kind": kind,
                "state": state,
                "effect": effect,
                "summary": summary,
            })
        })
        .collect::<Vec<_>>();
    let mut not_executed_ids = Vec::new();
    let mut seen_not_executed = std::collections::BTreeSet::new();
    for episode in crate::agent::recovery::episodes(db, source.agent_run_id)? {
        for call_id in episode.not_executed_tool_call_ids {
            if seen_not_executed.insert(call_id) && not_executed_ids.len() < 48 {
                not_executed_ids.push(call_id);
            }
        }
    }
    let mut not_executed_calls = Vec::with_capacity(not_executed_ids.len());
    for call_id in not_executed_ids {
        let tool_name: Option<String> = db
            .query_row(
                "SELECT json_extract(payload,'$.call.tool_name') FROM tool_calls WHERE id=?1",
                [call_id.to_string()],
                |r| r.get::<_, Option<String>>(0),
            )
            .optional()?
            .flatten();
        let summary = operations::call_summary(db, call_id)?;
        not_executed_calls.push(serde_json::json!({
            "call": call_id,
            "tool": tool_name,
            "summary": summary,
        }));
    }
    let cause_zh = cause
        .as_ref()
        .map(crate::agent::model_context::StopCause::chinese)
        .unwrap_or_else(|| "任务在执行中中断".into());
    let cause_en = cause
        .as_ref()
        .map(crate::agent::model_context::StopCause::english)
        .unwrap_or_else(|| "the run was interrupted".into());
    let continuation_prompt = if automatic {
        format!(
            "刚才任务在执行过程中发生中断（原因：{cause_zh}），Aura 重启后已自动发起继续。请先结合上方历史进度与中断说明核对当前工作区真实状态，确认哪些操作已生效、哪些未完成，再直接从未完成处继续推进，不要重复已完成的工作。"
        )
    } else if !interrupted_operations.is_empty() {
        format!(
            "刚才任务在执行过程中发生中断（原因：{cause_zh}），用户点击了「继续」请求接着完成未竟任务。中断瞬间有 {} 项操作处于未确认或未结束状态（含旧进程退出时仍停留在 running/prepared/unknown 的操作，见 interrupted_operations 与上方中断记录）。这些操作可能已在中断前部分或全部生效，也可能尚未执行。请先使用只读工具检查并对齐工作区与文件的当前真实状态（确认哪些已完成、哪些未完成），不要在不清楚现状的情况下盲目假设或重复执行副作用操作；对齐状态后直接从未完成处继续推进。",
            interrupted_operations.len()
        )
    } else if !not_executed_calls.is_empty() {
        format!(
            "刚才任务在执行过程中发生中断（原因：{cause_zh}），用户点击了「继续」请求接着完成未竟任务。中断前有 {} 项工具调用尚未开始执行（见 not_executed_calls）。请先核对并对齐工作区当前状态，确认哪些步骤已生效，再直接从未完成处继续推进。",
            not_executed_calls.len()
        )
    } else {
        format!(
            "刚才任务在执行过程中发生中断（原因：{cause_zh}），用户点击了「继续」请求接着完成未竟任务。请先检查并对齐工作区当前状态与上方历史进度，再直接从未完成处继续推进，不要重复已完成的工作。"
        )
    };
    let mut progress = serde_json::json!({
        "action":"resume_from_confirmed_progress",
        "previous_run":source.agent_run_id,
        "input":source.root_user_event_id,
        "more_operations":earlier,
        "recent_operations":operations,
        "continuation_trigger": if automatic { "automatic_restart" } else { "manual_continue" },
        "interruption_reason": cause_en,
        "continuation_prompt": continuation_prompt,
        "instruction":"This is the same task, not a new submission. Use the original request with all later user corrections. Resume the first unfinished dependency from verified results. Recheck changed files and partial work. Todo and incomplete output alone are not proof. Never duplicate a completed or uncertain effect, external request, dispatch or report. Observe existing processes and deliveries by their original ids. For browser work obtain a fresh browser.snapshot on the same page first. Discard old element references. If login or handoff is missing, request user help. Check the receipt before any action. If evidence is missing, inspect history or ask before acting."
    });
    if !interrupted_operations.is_empty() {
        progress["interrupted_operations"] = serde_json::Value::Array(interrupted_operations);
    }
    if !not_executed_calls.is_empty() {
        progress["not_executed_calls"] = serde_json::Value::Array(not_executed_calls);
    }
    interruption::describe(db, current, &mut progress)?;
    Ok(progress)
}

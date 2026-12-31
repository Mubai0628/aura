//! Protocol completion reminder and bounded deterministic correction counters.
use super::{facts, turns};
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_model_domain::NormalizedStopReason;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, Transaction};

const KIND: &str = "agent.turn_guard";

pub const MAX_CONSECUTIVE_EMPTY_OUTPUT_LIMIT_STEPS: usize = 3;
pub const MAX_CONSECUTIVE_TRUNCATED_OUTPUT_STEPS: usize = 6;
pub const MAX_CONSECUTIVE_EMPTY_NON_END_TURN_STEPS: usize = 3;

/// Bounds consecutive completion reminders when a run keeps hitting the output limit or returning
/// empty non-`EndTurn` responses without any tool call.
pub fn empty_continuation_stop(
    db: &Connection,
    run: AgentRunId,
) -> StoreResult<Option<&'static str>> {
    let steps = super::model_context::steps(db, run)?;
    let mut empty_max_output = 0_usize;
    let mut truncated_max_output = 0_usize;
    let mut empty_non_end_turn = 0_usize;
    let mut count_empty_max = true;
    let mut count_truncated_max = true;
    let mut count_empty_non_end = true;

    for step in steps.iter().rev() {
        if !matches!(step.state, ModelStepState::Completed { tool_batch_id: None, .. }) {
            break;
        }
        let output = super::history::output(db, step.model_step_id)?;
        if !output.tool_calls.is_empty() {
            break;
        }
        let empty_visible = super::history::visible_text(&output).trim().is_empty();
        let is_max_output = output.stop_reason == NormalizedStopReason::MaxOutputTokens;
        let is_non_end_turn = output.stop_reason != NormalizedStopReason::EndTurn;

        if count_empty_max {
            if is_max_output && empty_visible {
                empty_max_output += 1;
            } else {
                count_empty_max = false;
            }
        }
        if count_truncated_max {
            if is_max_output {
                truncated_max_output += 1;
            } else {
                count_truncated_max = false;
            }
        }
        if count_empty_non_end {
            if is_non_end_turn && empty_visible {
                empty_non_end_turn += 1;
            } else {
                count_empty_non_end = false;
            }
        }
        if !count_empty_max && !count_truncated_max && !count_empty_non_end {
            break;
        }
        if !matches!(step.continuation, AgentContinuation::CompletionReminder { .. }) {
            break;
        }
    }

    if empty_max_output >= MAX_CONSECUTIVE_EMPTY_OUTPUT_LIMIT_STEPS
        || truncated_max_output >= MAX_CONSECUTIVE_TRUNCATED_OUTPUT_STEPS
    {
        Ok(Some("agent.output_limit_exhausted"))
    } else if empty_non_end_turn >= MAX_CONSECUTIVE_EMPTY_NON_END_TURN_STEPS {
        Ok(Some("agent.protocol_not_completed"))
    } else {
        Ok(None)
    }
}

pub fn load(db: &Connection, turn: TurnTaskId) -> StoreResult<TurnGuardState> {
    Ok(facts::latest(db, &turn.to_string(), KIND)?.unwrap_or_else(|| TurnGuardState::fresh(turn)))
}

fn save(
    tx: &Transaction<'_>,
    previous: &TurnGuardState,
    next: &TurnGuardState,
    at: UtcTimestamp,
) -> StoreResult<()> {
    if load(tx, previous.turn_task_id)? != *previous
        || previous.turn_task_id != next.turn_task_id
        || next.revision.value()
            != previous.revision.value().checked_add(1).ok_or(Error::Conflict)?
    {
        return Err(Error::Conflict);
    }
    facts::append(tx, EventId::new(), &next.turn_task_id.to_string(), KIND, next, at)
}

pub fn blocked(db: &Connection, turn: TurnTaskId) -> StoreResult<Option<TurnGuardStopReason>> {
    Ok(load(db, turn)?.stopped)
}

/// C1: a complete EndTurn with no tools is reminded once, then stopped.
pub fn note_end_turn(
    tx: &Transaction<'_>,
    run: AgentRunId,
    stop: NormalizedStopReason,
    has_tools: bool,
    at: UtcTimestamp,
) -> StoreResult<Option<TurnGuardStopReason>> {
    let agent = turns::load_run(tx, run)?;
    let turn = turns::load(tx, agent.turn_task_id)?;
    if has_tools
        || stop != NormalizedStopReason::EndTurn
        || turn.state.terminal()
        || super::inbox::pending_additions(tx, &turn)?
        || matches!(
            turn.state,
            TurnTaskState::AwaitingQuery { .. } | TurnTaskState::AwaitingApproval
        )
        || matches!(
            agent.state,
            AgentRunState::AwaitingQuery { .. }
                | AgentRunState::AwaitingApproval { .. }
                | AgentRunState::AwaitingContextRemediation { .. }
        )
    {
        reset_protocol(tx, turn.turn_task_id, at)?;
        return Ok(None);
    }
    let previous = load(tx, turn.turn_task_id)?;
    if previous.stopped.is_some() {
        return Ok(previous.stopped);
    }
    let mut next = previous.clone();
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    if previous.completion_reminder_sent {
        next.stopped = Some(TurnGuardStopReason::ProtocolNotCompleted);
    } else {
        next.completion_reminder_sent = true;
    }
    save(tx, &previous, &next, at)?;
    Ok(next.stopped)
}

pub fn record_failure(
    tx: &Transaction<'_>,
    turn: TurnTaskId,
    failure: &DeterministicFailure,
    at: UtcTimestamp,
) -> StoreResult<Option<TurnGuardStopReason>> {
    let previous = load(tx, turn)?;
    if previous.stopped.is_some() {
        return Ok(previous.stopped);
    }
    let key = failure.target_key();
    let mut next = previous.clone();
    match next.corrections.iter().position(|s| s.target_key == key) {
        Some(index) if next.corrections[index].feedback_delivered_to_step.is_none() => {
            return Ok(None);
        }
        Some(index) => {
            next.corrections[index].remaining_attempts =
                next.corrections[index].remaining_attempts.saturating_sub(1);
            next.corrections[index].feedback_delivered_to_step = None;
            if next.corrections[index].remaining_attempts == 0 {
                next.stopped = Some(TurnGuardStopReason::DeterministicCorrectionExhausted);
            }
        }
        None => next.corrections.push(CorrectionSequence {
            target_key: key,
            rule_id: failure.rule_id.clone(),
            rule_version: failure.rule_version,
            field: failure.field.clone(),
            feedback_delivered_to_step: None,
            remaining_attempts: 2,
        }),
    }
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    save(tx, &previous, &next, at)?;
    Ok(next.stopped)
}

pub fn mark_feedback_delivered(
    tx: &Transaction<'_>,
    turn: TurnTaskId,
    step: ModelStepId,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let previous = load(tx, turn)?;
    if previous.stopped.is_some()
        || !previous.corrections.iter().any(|s| s.feedback_delivered_to_step.is_none())
    {
        return Ok(());
    }
    let mut next = previous.clone();
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    for sequence in &mut next.corrections {
        if sequence.feedback_delivered_to_step.is_none() {
            sequence.feedback_delivered_to_step = Some(step);
        }
    }
    save(tx, &previous, &next, at)
}

pub fn reset_protocol(tx: &Transaction<'_>, turn: TurnTaskId, at: UtcTimestamp) -> StoreResult<()> {
    let previous = load(tx, turn)?;
    if previous.stopped.is_some() || !previous.completion_reminder_sent {
        return Ok(());
    }
    let mut next = previous.clone();
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    next.completion_reminder_sent = false;
    save(tx, &previous, &next, at)
}

pub fn clear_matching(
    tx: &Transaction<'_>,
    turn: TurnTaskId,
    prefix: &str,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let previous = load(tx, turn)?;
    if previous.stopped.is_some()
        || !previous.corrections.iter().any(|s| s.target_key.contains(prefix))
    {
        return Ok(());
    }
    let mut next = previous.clone();
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    next.corrections.retain(|s| !s.target_key.contains(prefix));
    save(tx, &previous, &next, at)
}

//! The timeline proof for an explicit continuation. Reference only recorded input
//! and assistant event IDs. Retries with no provider usage never turn into zero-cost calls.
use super::{operations, session, turns};
use aura_agent_domain::{AgentAttemptMeter, AgentResumeReview, TurnTask};
use aura_domain_common::{SessionId, TurnTaskId};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::Connection;

fn count(value: i64) -> StoreResult<u64> {
    u64::try_from(value).map_err(|_| Error::Conflict)
}

pub(super) fn usage(
    db: &Connection,
    source: &TurnTask,
    status: operations::Status,
) -> StoreResult<AgentAttemptMeter> {
    let run = source.agent_run_id;
    let sent=db.query_row(
        "SELECT count(DISTINCT a.id) FROM model_steps s JOIN transport_attempts a ON a.snapshot_id=s.snapshot_id WHERE s.agent_run_id=?1",
        [run.to_string()],|r|r.get(0))?;
    // Two transport attempts can consume one final answer. Do not join them to the same usage.
    let (metered, input_tokens, output_tokens, cached_input_tokens) = db.query_row(
        "WITH confirmed AS (
            SELECT DISTINCT e.event_id, json_extract(e.payload,'$.usage') AS usage
            FROM model_steps m JOIN events e
            ON e.event_id=json_extract(m.payload,'$.state.assistant_event_id')
            WHERE m.agent_run_id=?1 AND json_extract(e.payload,'$.usage.input_tokens') IS NOT NULL
         ) SELECT count(*),coalesce(sum(json_extract(usage,'$.input_tokens')),0),
            coalesce(sum(json_extract(usage,'$.output_tokens')),0),
            coalesce(sum(json_extract(usage,'$.cached_input_tokens')),0) FROM confirmed",
        [run.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?, r.get(3)?)),
    )?;
    Ok(AgentAttemptMeter {
        agent_run_id: run,
        turn_task_id: source.turn_task_id,
        sent: count(sent)?,
        metered: count(metered)?,
        input_tokens: count(input_tokens)?,
        output_tokens: count(output_tokens)?,
        cached_input_tokens: count(cached_input_tokens)?,
        completed_operations: status.completed,
        uncertain_operations: u64::try_from(status.uncertain.len()).map_err(|_| Error::Conflict)?,
    })
}

pub(super) fn review(
    db: &Connection,
    session: SessionId,
    source: TurnTaskId,
    attempts: Vec<AgentAttemptMeter>,
) -> StoreResult<AgentResumeReview> {
    let (confirmed,later_turns):(String,i64)=db.query_row(
        "SELECT (SELECT id FROM turn_tasks WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1),
          (SELECT count(*) FROM turn_tasks WHERE session_id=?1 AND rowid>(SELECT rowid FROM turn_tasks WHERE id=?2))",
        [session.to_string(),source.to_string()],|r|Ok((r.get(0)?,r.get(1)?)))?;
    let mut later_inputs = Vec::new();
    if later_turns > 0 {
        let mut statements=db.prepare("SELECT id FROM turn_tasks WHERE session_id=?1 AND rowid>(SELECT rowid FROM turn_tasks WHERE id=?2) ORDER BY rowid DESC LIMIT 6")?;
        for row in statements
            .query_map([session.to_string(), source.to_string()], |r| r.get::<_, String>(0))?
        {
            let turn = turns::load(db, row?.parse().map_err(|_| Error::Conflict)?)?;
            if crate::agent::peer_input::delivery(db, &turn)?.is_some() {
                later_inputs.push("会话 Agent 的后续任务".into());
            } else {
                let text = session::user_message_prefix(db, session, turn.root_user_event_id, 161)?;
                let mut preview: String = text.chars().take(160).collect();
                if text.chars().count() > 160 {
                    preview.push('…');
                }
                later_inputs.push(preview);
            }
        }
        later_inputs.reverse();
    }
    Ok(AgentResumeReview {
        confirmed_through: confirmed.parse().map_err(|_| Error::Conflict)?,
        later_turns: count(later_turns)?,
        later_inputs,
        attempts,
        interruption: None,
    })
}

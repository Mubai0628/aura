//! Keep unknown effects distinct from completed ones, including after a
//! manual decision to skip a stopped command.
use aura_agent_domain::{TurnTask, TurnTaskState};
use aura_domain_common::{AgentRunId, SecurityOperationId, ToolCallId, UtcTimestamp};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, record};
use rusqlite::{Connection, OptionalExtension};
use serde_json::Value;

const SUMMARY_CHARS: usize = 200;

pub(super) fn checkpointed(kind: &str) -> bool {
    matches!(kind, "fs.write" | "fs.patch" | "fs.delete" | "fs.move" | "fs.copy" | "workspace.init")
}

#[derive(Clone, Debug)]
pub struct LiveOperation {
    pub operation: SecurityOperationId,
    pub call: ToolCallId,
    pub kind: String,
    pub state: String,
    pub summary: Option<String>,
    pub started_at: Option<UtcTimestamp>,
}

#[derive(Default)]
pub(super) struct Status {
    pub completed: u64,
    pub uncertain: Vec<(SecurityOperationId, ToolCallId)>,
    pub live: Vec<LiveOperation>,
    pub blocks_restore: bool,
    pub writes: Vec<SecurityOperationId>,
    pub has_commands: bool,
    pub has_external_actions: bool,
}

pub(super) fn status(
    db: &Connection,
    source: &TurnTask,
    core_started_at: Option<UtcTimestamp>,
) -> StoreResult<Status> {
    let unknown = record::encode(&aura_execution_contract::SideEffectStateV1::Unknown)?;
    let now_sql = record::sql_time(UtcTimestamp::now());
    let restarted_away = matches!(
        &source.state,
        TurnTaskState::RecoveryRequired { reason } if reason == "agent.core_restarted"
    ) || stopped_by_core_restart(db, source.agent_run_id)?;
    let from_prior_core = core_started_at.is_some_and(|started| source.updated_at < started);
    let in_process_possibly_alive = !restarted_away && !from_prior_core;
    let mut query = db.prepare(
        "SELECT o.id, o.kind, o.state, r.side_effect IS ?3, r.ordinal, c.id, o.created_at
         FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id
         JOIN operations o ON o.id=c.operation_id
         LEFT JOIN execution_results r ON r.operation_id=o.id AND r.ordinal=(
             SELECT max(ordinal) FROM execution_results WHERE operation_id=o.id)
         WHERE b.session_id=?1 AND json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?2
         ORDER BY b.rowid,c.ordinal",
    )?;
    let mut rows =
        query.query([source.session_id.to_string(), source.agent_run_id.to_string(), unknown])?;
    let mut status = Status::default();
    while let Some(row) = rows.next()? {
        let op_raw: String = row.get(0)?;
        let kind: String = row.get(1)?;
        let call_raw: String = row.get(5)?;
        let operation: SecurityOperationId = op_raw.parse().map_err(|_| Error::Conflict)?;
        let call: ToolCallId = call_raw.parse().map_err(|_| Error::Conflict)?;
        let file = checkpointed(&kind);
        if file {
            status.writes.push(operation);
        }
        if let Some((domain, _)) = kind.split_once('.') {
            status.has_commands |= matches!(
                domain,
                "command"
                    | "commands"
                    | "plugin"
                    | "shell"
                    | "git"
                    | "process"
                    | "terminal"
                    | "mcp"
            );
            status.has_external_actions |= matches!(domain, "peers" | "browser" | "http");
        }
        let state: String = row.get(2)?;
        let terminal = matches!(state.as_str(), "succeeded" | "failed" | "cancelled" | "unknown");
        let has_active_lease: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM operation_leases WHERE operation_id=?1 AND expires_at>?2)",
            rusqlite::params![&op_raw, &now_sql],
            |r| r.get(0),
        )?;
        let has_open_attempt: bool = db.query_row(
            "SELECT EXISTS(SELECT 1 FROM execution_attempts WHERE operation_id=?1 AND state<>'terminal')",
            [&op_raw],
            |r| r.get(0),
        )?;
        if has_active_lease || (in_process_possibly_alive && (!terminal || has_open_attempt)) {
            let started_at = row
                .get::<_, String>(6)
                .ok()
                .and_then(|raw| serde_json::from_value::<UtcTimestamp>(Value::String(raw)).ok());
            status.live.push(LiveOperation {
                operation,
                call,
                kind: kind.clone(),
                state: state.clone(),
                summary: call_summary(db, call)?,
                started_at,
            });
        }
        if terminal && state != "unknown" && !row.get::<_, bool>(3)? {
            status.completed += u64::from(state == "succeeded");
            continue;
        }
        status.uncertain.push((operation, call));
        // Do not infer termination from the turn stopping, a lost connection,
        // or a missing receipt. Never bypass a disputed file operation.
        status.blocks_restore |= !terminal || file || !closed_attempt(db, &op_raw, row.get(4)?)?;
    }
    Ok(status)
}

fn truncate_summary(raw: &str) -> String {
    let trimmed = raw.trim();
    match trimmed.char_indices().nth(SUMMARY_CHARS) {
        Some((end, _)) => format!("{}…", &trimmed[..end]),
        None => trimmed.to_owned(),
    }
}

pub(super) fn call_summary(db: &Connection, call: ToolCallId) -> StoreResult<Option<String>> {
    let payload: Option<String> = db
        .query_row(
            "SELECT json_extract(payload,'$.call.input.arguments') FROM tool_calls WHERE id=?1",
            [call.to_string()],
            |r| r.get::<_, Option<String>>(0),
        )
        .optional()?
        .flatten();
    let Some(raw) = payload else { return Ok(None) };
    let Ok(args) = serde_json::from_str::<Value>(&raw) else { return Ok(None) };
    let text = |key: &str| args.get(key).and_then(Value::as_str).filter(|s| !s.trim().is_empty());
    if let (Some(from), Some(to)) =
        (text("from").or_else(|| text("source")), text("to").or_else(|| text("destination")))
    {
        return Ok(Some(truncate_summary(&format!("{from} -> {to}"))));
    }
    for key in ["path", "file_path", "target_path", "directory"] {
        if let Some(value) = text(key) {
            return Ok(Some(truncate_summary(value)));
        }
    }
    for key in ["script", "command"] {
        if let Some(value) = text(key)
            && let Some(first_line) = value.lines().find(|line| !line.trim().is_empty())
        {
            return Ok(Some(truncate_summary(first_line)));
        }
    }
    if let Some(url) = text("url") {
        return Ok(Some(truncate_summary(url)));
    }
    Ok(None)
}

fn stopped_by_core_restart(db: &Connection, run_id: AgentRunId) -> StoreResult<bool> {
    let payload: Option<String> = db
        .query_row(
            "SELECT payload FROM events WHERE owner=?1 AND kind='agent.stopped' ORDER BY sequence DESC LIMIT 1",
            [run_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = payload else { return Ok(false) };
    let Ok((reason, _)) = record::decode::<(String, bool)>(&raw) else { return Ok(false) };
    Ok(reason == "agent.core_restarted")
}

fn closed_attempt(
    db: &Connection,
    operation: &str,
    last_receipt: Option<i64>,
) -> StoreResult<bool> {
    let Some(ordinal) = last_receipt else { return Ok(false) };
    Ok(db.query_row(
        "SELECT EXISTS(SELECT 1 FROM execution_attempts WHERE operation_id=?1 AND ordinal=?2 AND state='terminal')
            AND NOT EXISTS(SELECT 1 FROM execution_attempts WHERE operation_id=?1 AND (ordinal>?2 OR state<>'terminal'))
            AND NOT EXISTS(SELECT 1 FROM operation_leases WHERE operation_id=?1)",
        rusqlite::params![operation, ordinal],
        |r| r.get(0),
    )?)
}

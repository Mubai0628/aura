//! Bind a file selection to the stored timeline, independently of eligibility to run a model.
use super::*;
use crate::agent::{branch, desktop};

pub struct ChangeScope {
    pub workspace: WorkspaceId,
    pub chain: Vec<TurnTaskId>,
    pub gaps: Vec<String>,
    pub writes: Vec<SecurityOperationId>,
    pub review: AgentResumeReview,
    pub interruption: Option<Interruption>,
    pub observed_commands: Vec<interruption::ObservedCommand>,
    pub live_operations: Vec<operations::LiveOperation>,
    pub restore_blocked: bool,
}

/// A normal review follows only the original request's attempts. The range of
/// an edit comes from the journal, never from the visible page or a list of IDs
/// supplied by the renderer.
pub fn change_scope(
    db: &Connection,
    input: &AgentChangeRequest,
    write: bool,
    confirmed: Option<TurnTaskId>,
) -> StoreResult<ChangeScope> {
    change_scope_with_runtime(db, input, write, confirmed, None)
}

pub fn change_scope_with_runtime(
    db: &Connection,
    input: &AgentChangeRequest,
    write: bool,
    confirmed: Option<TurnTaskId>,
    core_started_at: Option<UtcTimestamp>,
) -> StoreResult<ChangeScope> {
    let source = turns::load(db, input.turn_task_id)?;
    if source.session_id != input.session_id {
        return Err(Error::Conflict);
    }
    let workspace = source.workspace_id;
    let state = session::load(db, input.session_id)?;
    let mut restore_blocked =
        state.active_turn.is_some() || !state.pending_user_event_ids.is_empty();
    if write
        && (restore_blocked
            || !source.state.terminal()
            || crate::workspace::session(db, input.session_id)?
                .is_none_or(|s| s.workspace_id != workspace))
    {
        return Err(Error::Invalid("agent.continue_stale"));
    }
    let chain = if let Some(event) = input.since_user_event_id {
        branch::ensure_editable(&desktop::full_turn_view(db, source.turn_task_id)?, event)?;
        suffix(db, input)?
    } else {
        if write && !matches!(source.state, TurnTaskState::Completed { .. }) {
            verify_source(db, ResumePoint::from(&source), confirmed)?;
        }
        predecessors(db, &source)?
    };
    let mut attempts = Vec::with_capacity(chain.len());
    let mut writes = Vec::new();
    let mut interruption = None;
    let mut observed_commands = Vec::new();
    let mut live_operations = Vec::new();
    let (mut commands, mut external) = (false, false);
    for &id in &chain {
        let turn = turns::load(db, id)?;
        if turn.session_id != input.session_id || turn.workspace_id != workspace {
            return Err(Error::Conflict);
        }
        let mut status = operations::status(db, &turn, core_started_at)?;
        restore_blocked |= !turn.state.terminal() || status.blocks_restore;
        if write && restore_blocked {
            return Err(Error::Invalid("agent.continue_unsettled"));
        }
        if input.since_user_event_id.is_none() && id == source.turn_task_id {
            observed_commands = interruption::observed_commands(db, &source, &status)?;
            live_operations = status.live.clone();
            if !restore_blocked {
                interruption = interruption::candidate(db, &source, &status)?;
            }
        }
        commands |= status.has_commands;
        external |= status.has_external_actions;
        writes.append(&mut status.writes);
        attempts.push(attempts::usage(db, &turn, status)?);
    }
    let review = attempts::review(db, input.session_id, input.turn_task_id, attempts)?;
    if write
        && (confirmed.unwrap_or(input.turn_task_id) != review.confirmed_through
            || input.since_user_event_id.is_some() && confirmed.is_none())
    {
        return Err(Error::Invalid("agent.continue_stale"));
    }
    let mut gaps = Vec::new();
    if commands {
        gaps.push("脚本、Git 命令和外部工具的改动须按原回执单独核对。".into());
    }
    if external {
        gaps.push("文件回退不会撤销协作派发、网页操作和外部请求。".into());
    }
    Ok(ChangeScope {
        workspace,
        chain,
        gaps,
        writes,
        review,
        interruption,
        observed_commands,
        live_operations,
        restore_blocked,
    })
}

fn suffix(db: &Connection, input: &AgentChangeRequest) -> StoreResult<Vec<TurnTaskId>> {
    let mut q = db.prepare(
        "SELECT id FROM turn_tasks WHERE session_id=?1
         AND rowid >= (SELECT rowid FROM turn_tasks WHERE session_id=?1 AND id=?2)
         ORDER BY rowid",
    )?;
    let ids = q
        .query_map([input.session_id.to_string(), input.turn_task_id.to_string()], |row| {
            row.get::<_, String>(0)
        })?
        .map(|v| v?.parse().map_err(|_| Error::Conflict))
        .collect::<StoreResult<Vec<_>>>()?;
    if ids.first() != Some(&input.turn_task_id) {
        return Err(Error::Conflict);
    }
    Ok(ids)
}

fn predecessors(db: &Connection, source: &TurnTask) -> StoreResult<Vec<TurnTaskId>> {
    let mut id = source.turn_task_id;
    let mut ids = vec![id];
    while let Some(point) = previous(db, id)? {
        if ids.len() >= 256 || ids.contains(&point.turn_task_id) {
            return Err(Error::Conflict);
        }
        let next = turns::load(db, point.turn_task_id)?;
        if point != ResumePoint::from(&next)
            || next.root_user_event_id != source.root_user_event_id
            || next.session_id != source.session_id
            || next.workspace_id != source.workspace_id
        {
            return Err(Error::Conflict);
        }
        id = next.turn_task_id;
        ids.push(id);
    }
    ids.reverse();
    Ok(ids)
}

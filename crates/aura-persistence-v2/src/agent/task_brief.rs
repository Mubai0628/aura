//! Session-scoped Working Task Brief persistence in the immutable session event log.
use super::{facts, lineage, session, turns};
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, OptionalExtension, Transaction};
use std::collections::{BTreeMap, BTreeSet};

const EVENT_TASK_BRIEF: &str = "agent.task_brief";
const EVENT_TASK_BOUNDARY: &str = "agent.task_boundary";

fn session_owner(session_id: SessionId) -> String {
    format!("agent-session:{session_id}")
}

fn next_revision(revision: Revision) -> StoreResult<Revision> {
    Ok(Revision::new(revision.value().checked_add(1).ok_or(Error::Conflict)?))
}

fn append_unique<T: Copy + Eq>(target: &mut Vec<T>, item: T) {
    if !target.contains(&item) {
        target.push(item);
    }
}

fn is_real_user_message(
    db: &Connection,
    session_id: SessionId,
    event_id: EventId,
) -> StoreResult<bool> {
    let found: Option<i64> = db
        .query_row(
            "SELECT 1 FROM events WHERE event_id=?1 AND owner=?2 AND kind='agent.user_message'",
            [event_id.to_string(), format!("agent-user:{session_id}")],
            |r| r.get(0),
        )
        .optional()?;
    Ok(found.is_some())
}

fn require_user_message(
    db: &Connection,
    session_id: SessionId,
    event_id: EventId,
    code: &'static str,
) -> StoreResult<()> {
    if !is_real_user_message(db, session_id, event_id)? {
        return Err(Error::Invalid(code));
    }
    Ok(())
}

fn ensure_session_idle(db: &Connection, session_id: SessionId) -> StoreResult<()> {
    let state = session::load(db, session_id)?;
    if let Some(active_turn_id) = state.active_turn {
        let turn = turns::load(db, active_turn_id)?;
        if !turn.state.terminal() {
            return Err(Error::Conflict);
        }
    }
    Ok(())
}

fn latest_turn_id(db: &Connection, session_id: SessionId) -> StoreResult<Option<TurnTaskId>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT id FROM turn_tasks WHERE session_id=?1 ORDER BY rowid DESC LIMIT 1",
            [session_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    raw.map(|s| s.parse().map_err(|_| Error::Conflict)).transpose()
}

/// Returns `(active_brief, archived_briefs)` where `archived_briefs` are ordered newest-first.
pub fn load_all(
    db: &Connection,
    session_id: SessionId,
) -> StoreResult<(Option<TaskBrief>, Vec<TaskBrief>)> {
    let owner = session_owner(session_id);
    let mut query = db.prepare(
        "SELECT sequence, payload FROM events WHERE owner=?1 AND kind=?2 ORDER BY sequence ASC",
    )?;
    let rows = query.query_map([owner, EVENT_TASK_BRIEF.to_owned()], |r| {
        Ok((r.get::<_, i64>(0)?, r.get::<_, String>(1)?))
    })?;
    let mut latest = BTreeMap::<TaskBriefId, (i64, TaskBrief)>::new();
    for row in rows {
        let (seq, raw) = row?;
        let brief: TaskBrief = serde_json::from_str(&raw)?;
        latest.insert(brief.brief_id, (seq, brief));
    }
    let mut active: Option<(i64, TaskBrief)> = None;
    let mut archived = Vec::new();
    for (seq, brief) in latest.into_values() {
        match brief.status {
            TaskBriefStatus::Active => {
                if active.as_ref().is_none_or(|(prev_seq, _)| seq > *prev_seq) {
                    if let Some((_, prev)) = active.replace((seq, brief)) {
                        archived.push((seq, prev));
                    }
                } else {
                    archived.push((seq, brief));
                }
            }
            TaskBriefStatus::Archived => archived.push((seq, brief)),
        }
    }
    archived.sort_by(|(seq_a, a), (seq_b, b)| {
        b.archived_at
            .cmp(&a.archived_at)
            .then_with(|| b.updated_at.cmp(&a.updated_at))
            .then_with(|| seq_b.cmp(seq_a))
    });
    Ok((active.map(|(_, b)| b), archived.into_iter().map(|(_, b)| b).collect()))
}

pub fn load_by_id(
    db: &Connection,
    session_id: SessionId,
    brief_id: TaskBriefId,
) -> StoreResult<Option<TaskBrief>> {
    let (active, archived) = load_all(db, session_id)?;
    if let Some(a) = active
        && a.brief_id == brief_id
    {
        return Ok(Some(a));
    }
    Ok(archived.into_iter().find(|b| b.brief_id == brief_id))
}

/// Returns `(active_brief, most_recent_archived_summary)` for `<Current-Task-State>`.
pub fn load_prompt_view(
    db: &Connection,
    session_id: SessionId,
) -> StoreResult<(Option<TaskBrief>, Option<TaskBriefSummary>)> {
    let (active, archived) = load_all(db, session_id)?;
    Ok((active, archived.first().map(TaskBrief::summary)))
}

pub fn boundaries(
    db: &Connection,
    session_id: SessionId,
) -> StoreResult<Vec<AgentTaskBoundaryView>> {
    let owner = session_owner(session_id);
    let mut query =
        db.prepare("SELECT payload FROM events WHERE owner=?1 AND kind=?2 ORDER BY sequence ASC")?;
    let rows =
        query.query_map([owner, EVENT_TASK_BOUNDARY.to_owned()], |r| r.get::<_, String>(0))?;
    rows.map(|row| Ok(serde_json::from_str::<AgentTaskBoundaryView>(&row?)?)).collect()
}

pub fn session_view(
    db: &Connection,
    session_id: SessionId,
) -> StoreResult<AgentTaskBriefSessionView> {
    let (active, archived) = load_all(db, session_id)?;
    let state = session::load(db, session_id)?;
    let mut excluded = BTreeSet::new();
    if let Some(active_turn_id) = state.active_turn
        && let Ok(turn) = turns::load(db, active_turn_id)
    {
        excluded.insert(turn.lineage_id);
    }
    if let Some(brief) = &active {
        excluded.extend(brief.linked_lineage_ids.iter().copied());
    }
    let mut unrelated_open_lineages = Vec::new();
    for lin_id in &state.open_lineages {
        if excluded.contains(lin_id) {
            continue;
        }
        let lin = lineage::load(db, *lin_id)?;
        if matches!(
            lin.state,
            TaskLineageState::InterruptedResumable | TaskLineageState::SuspendedByTopicSwitch
        ) {
            let preview =
                lin.sources.first().map(|s| s.immutable_preview.clone()).unwrap_or_default();
            unrelated_open_lineages.push(OpenTaskLineageSummary {
                lineage_id: lin.lineage_id,
                state: lin.state,
                root_user_event_id: lin.root_user_event_id,
                root_preview: preview,
                source_count: lin.sources.len() as u32,
                revision: lin.revision,
                last_active_at: lin.updated_at,
            });
        }
    }
    let rev_val: i64 = db.query_row(
        "SELECT COALESCE(MAX(sequence), 0) FROM events WHERE owner=?1 AND kind IN (?2, ?3)",
        [session_owner(session_id), EVENT_TASK_BRIEF.to_owned(), EVENT_TASK_BOUNDARY.to_owned()],
        |r| r.get(0),
    )?;
    let revision = Revision::new(u64::try_from(rev_val).unwrap_or(0).max(1));
    Ok(AgentTaskBriefSessionView {
        session_id,
        active,
        archived,
        unrelated_open_lineages,
        revision,
    })
}

fn save_brief(tx: &Transaction<'_>, brief: &TaskBrief, at: UtcTimestamp) -> StoreResult<()> {
    brief.validate().map_err(Error::Invalid)?;
    facts::append(tx, EventId::new(), &session_owner(brief.session_id), EVENT_TASK_BRIEF, brief, at)
}

fn append_boundary(
    tx: &Transaction<'_>,
    session_id: SessionId,
    boundary: &AgentTaskBoundaryView,
) -> StoreResult<()> {
    facts::append(
        tx,
        boundary.boundary_id,
        &session_owner(session_id),
        EVENT_TASK_BOUNDARY,
        boundary,
        boundary.at,
    )
}

fn expire_lineages(
    tx: &Transaction<'_>,
    session_id: SessionId,
    candidates: &[TaskLineageId],
    skip: Option<TaskLineageId>,
    at: UtcTimestamp,
) -> StoreResult<Vec<TaskLineageId>> {
    let previous_session = session::load(tx, session_id)?;
    let mut next_session = previous_session.clone();
    let mut expired = Vec::new();
    let mut session_changed = false;
    for &lin_id in candidates {
        if skip == Some(lin_id) || !next_session.open_lineages.contains(&lin_id) {
            continue;
        }
        let lin = lineage::load(tx, lin_id)?;
        if lin.session_id != session_id {
            continue;
        }
        if !matches!(
            lin.state,
            TaskLineageState::InterruptedResumable | TaskLineageState::SuspendedByTopicSwitch
        ) {
            continue;
        }
        let mut next = lin.clone();
        next.state = TaskLineageState::Expired;
        next.revision = next_revision(lin.revision)?;
        next.updated_at = at.max(lin.updated_at);
        lineage::save(tx, &lin, &next)?;
        next_session.open_lineages.retain(|id| *id != lin_id);
        session_changed = true;
        expired.push(lin_id);
    }
    if session_changed {
        next_session.revision = next_revision(previous_session.revision)?;
        session::save(tx, &previous_session, &next_session, at)?;
    }
    Ok(expired)
}

pub fn upsert_from_tool(
    tx: &Transaction<'_>,
    session_id: SessionId,
    turn: &TurnTask,
    input: TaskBriefUpsertInput,
    at: UtcTimestamp,
) -> StoreResult<TaskBrief> {
    for &eid in &input.link_user_event_ids {
        require_user_message(tx, session_id, eid, "task_brief.invalid_user_event_id")?;
    }
    let (existing_active, _) = load_all(tx, session_id)?;
    let next = match existing_active {
        Some(active) => {
            if input.expected_revision != Some(active.revision) {
                return Err(Error::Invalid("task_brief.expected_revision"));
            }
            let mut linked_users = active.linked_user_event_ids.clone();
            if is_real_user_message(tx, session_id, turn.root_user_event_id)? {
                append_unique(&mut linked_users, turn.root_user_event_id);
            }
            for eid in input.link_user_event_ids {
                append_unique(&mut linked_users, eid);
            }
            let mut linked_lineages = active.linked_lineage_ids.clone();
            append_unique(&mut linked_lineages, turn.lineage_id);
            TaskBrief {
                brief_id: active.brief_id,
                session_id,
                revision: next_revision(active.revision)?,
                status: TaskBriefStatus::Active,
                title: input.title.trim().to_owned(),
                goal: input.goal.trim().to_owned(),
                constraints: input.constraints.into_iter().map(|s| s.trim().to_owned()).collect(),
                milestones: input
                    .milestones
                    .into_iter()
                    .map(|mut m| {
                        m.id = m.id.trim().to_owned();
                        m.title = m.title.trim().to_owned();
                        m.note = m.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
                        m
                    })
                    .collect(),
                decisions_and_handoff: input
                    .decisions_and_handoff
                    .into_iter()
                    .map(|s| s.trim().to_owned())
                    .collect(),
                linked_user_event_ids: linked_users,
                linked_lineage_ids: linked_lineages,
                created_at: active.created_at,
                updated_at: at.max(active.updated_at),
                archived_at: None,
                archive_reason: None,
                archived_by: None,
                archive_note: None,
            }
        }
        None => {
            if input.expected_revision.is_some() {
                return Err(Error::Invalid("task_brief.no_active_brief"));
            }
            let mut linked_users = Vec::new();
            if is_real_user_message(tx, session_id, turn.root_user_event_id)? {
                append_unique(&mut linked_users, turn.root_user_event_id);
            }
            for eid in input.link_user_event_ids {
                append_unique(&mut linked_users, eid);
            }
            let linked_lineages = vec![turn.lineage_id];
            TaskBrief {
                brief_id: TaskBriefId::new(),
                session_id,
                revision: Revision::INITIAL,
                status: TaskBriefStatus::Active,
                title: input.title.trim().to_owned(),
                goal: input.goal.trim().to_owned(),
                constraints: input.constraints.into_iter().map(|s| s.trim().to_owned()).collect(),
                milestones: input
                    .milestones
                    .into_iter()
                    .map(|mut m| {
                        m.id = m.id.trim().to_owned();
                        m.title = m.title.trim().to_owned();
                        m.note = m.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
                        m
                    })
                    .collect(),
                decisions_and_handoff: input
                    .decisions_and_handoff
                    .into_iter()
                    .map(|s| s.trim().to_owned())
                    .collect(),
                linked_user_event_ids: linked_users,
                linked_lineage_ids: linked_lineages,
                created_at: at,
                updated_at: at,
                archived_at: None,
                archive_reason: None,
                archived_by: None,
                archive_note: None,
            }
        }
    };
    save_brief(tx, &next, at)?;
    Ok(next)
}

pub fn close_from_tool(
    tx: &Transaction<'_>,
    session_id: SessionId,
    turn: &TurnTask,
    input: TaskBriefCloseInput,
    at: UtcTimestamp,
) -> StoreResult<TaskBriefCloseResult> {
    let (Some(mut brief), _) = load_all(tx, session_id)? else {
        return Err(Error::Invalid("task_brief.no_active_brief"));
    };
    if brief.revision != input.expected_revision {
        return Err(Error::Invalid("task_brief.expected_revision"));
    }
    if matches!(input.reason, TaskBriefCloseReason::Superseded | TaskBriefCloseReason::Cancelled) {
        let Some(authority_id) = input.authority_event_id else {
            return Err(Error::Invalid("task_brief.authority_required"));
        };
        require_user_message(tx, session_id, authority_id, "task_brief.invalid_user_event_id")?;
        append_unique(&mut brief.linked_user_event_ids, authority_id);
    } else if let Some(authority_id) = input.authority_event_id {
        require_user_message(tx, session_id, authority_id, "task_brief.invalid_user_event_id")?;
        append_unique(&mut brief.linked_user_event_ids, authority_id);
    }
    for disp in input.milestone_dispositions {
        if disp.status.is_open() || disp.reason.trim().is_empty() {
            return Err(Error::Invalid("task_brief.invalid_disposition"));
        }
        let target_id = disp.milestone_id.trim();
        let Some(milestone) = brief.milestones.iter_mut().find(|m| m.id == target_id) else {
            return Err(Error::Invalid("task_brief.invalid_disposition"));
        };
        milestone.status = disp.status;
        milestone.note = Some(disp.reason.trim().to_owned());
    }
    if input.reason == TaskBriefCloseReason::Completed
        && brief.milestones.iter().any(|m| m.status.is_open())
    {
        return Err(Error::Invalid("task_brief.open_milestones_remaining"));
    }
    let linked_lineages = brief.linked_lineage_ids.clone();
    brief.revision = next_revision(brief.revision)?;
    brief.status = TaskBriefStatus::Archived;
    let stamp = at.max(brief.updated_at);
    brief.updated_at = stamp;
    brief.archived_at = Some(stamp);
    brief.archive_reason = Some(input.reason.into());
    brief.archived_by = Some(TaskBriefActor::Model);
    brief.archive_note = input.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    save_brief(tx, &brief, stamp)?;
    let expired_lineage_ids = if input.expire_linked_lineages {
        expire_lineages(tx, session_id, &linked_lineages, Some(turn.lineage_id), stamp)?
    } else {
        Vec::new()
    };
    append_boundary(
        tx,
        session_id,
        &AgentTaskBoundaryView {
            boundary_id: EventId::new(),
            after_turn_task_id: Some(turn.turn_task_id),
            action: TaskBoundaryAction::Archived,
            brief_id: Some(brief.brief_id),
            title: Some(brief.title.clone()),
            by: TaskBriefActor::Model,
            note: brief.archive_note.clone(),
            at: stamp,
        },
    )?;
    Ok(TaskBriefCloseResult { archived: brief, expired_lineage_ids })
}

pub fn history_from_tool(
    db: &Connection,
    session_id: SessionId,
    input: TaskBriefHistoryInput,
) -> StoreResult<TaskBriefHistoryResult> {
    let (active, archived) = load_all(db, session_id)?;
    let limit = input.limit.unwrap_or(20).clamp(1, 100) as usize;
    let detail = match input.brief_id {
        Some(id) => {
            if let Some(a) = &active
                && a.brief_id == id
            {
                Some(a.clone())
            } else {
                Some(
                    archived
                        .iter()
                        .find(|b| b.brief_id == id)
                        .cloned()
                        .ok_or(Error::Invalid("task_brief.not_found"))?,
                )
            }
        }
        None => None,
    };
    Ok(TaskBriefHistoryResult {
        active: active.as_ref().map(TaskBrief::summary),
        archived: archived.iter().take(limit).map(TaskBrief::summary).collect(),
        detail,
    })
}

pub fn reopen_from_tool(
    tx: &Transaction<'_>,
    session_id: SessionId,
    turn: &TurnTask,
    input: TaskBriefReopenInput,
    at: UtcTimestamp,
) -> StoreResult<TaskBriefReopenResult> {
    let (active, archived) = load_all(tx, session_id)?;
    if active.as_ref().is_some_and(|a| a.brief_id == input.brief_id) {
        return Err(Error::Invalid("task_brief.already_active"));
    }
    let Some(mut target) = archived.into_iter().find(|b| b.brief_id == input.brief_id) else {
        return Err(Error::Invalid("task_brief.not_found"));
    };
    let paused_active = if let Some(mut current) = active {
        let stamp = at.max(current.updated_at);
        current.revision = next_revision(current.revision)?;
        current.status = TaskBriefStatus::Archived;
        current.updated_at = stamp;
        current.archived_at = Some(stamp);
        current.archive_reason = Some(TaskBriefArchiveReason::Superseded);
        current.archived_by = Some(TaskBriefActor::Model);
        current.archive_note = Some(format!("Switched to task {}", target.title));
        save_brief(tx, &current, stamp)?;
        Some(current.summary())
    } else {
        None
    };
    let stamp = at.max(target.updated_at);
    target.revision = next_revision(target.revision)?;
    target.status = TaskBriefStatus::Active;
    target.updated_at = stamp;
    target.archived_at = None;
    target.archive_reason = None;
    target.archived_by = None;
    target.archive_note = None;
    if input.link_current_turn {
        if is_real_user_message(tx, session_id, turn.root_user_event_id)? {
            append_unique(&mut target.linked_user_event_ids, turn.root_user_event_id);
        }
        append_unique(&mut target.linked_lineage_ids, turn.lineage_id);
    }
    save_brief(tx, &target, stamp)?;
    append_boundary(
        tx,
        session_id,
        &AgentTaskBoundaryView {
            boundary_id: EventId::new(),
            after_turn_task_id: Some(turn.turn_task_id),
            action: TaskBoundaryAction::Reopened,
            brief_id: Some(target.brief_id),
            title: Some(target.title.clone()),
            by: TaskBriefActor::Model,
            note: input.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty()),
            at: stamp,
        },
    )?;
    Ok(TaskBriefReopenResult { reopened: target, paused_active })
}

pub fn user_start_new_boundary(
    tx: &Transaction<'_>,
    session_id: SessionId,
    input: AgentTaskBriefBoundaryRequest,
    at: UtcTimestamp,
) -> StoreResult<AgentTaskBriefSessionView> {
    ensure_session_idle(tx, session_id)?;
    let (active, _) = load_all(tx, session_id)?;
    let note = input.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    let mut brief_id = None;
    let mut title = None;
    let mut to_expire = Vec::new();
    if let Some(mut brief) = active {
        brief_id = Some(brief.brief_id);
        title = Some(brief.title.clone());
        if input.expire_linked_lineages {
            to_expire.extend(brief.linked_lineage_ids.iter().copied());
        }
        let stamp = at.max(brief.updated_at);
        brief.revision = next_revision(brief.revision)?;
        brief.status = TaskBriefStatus::Archived;
        brief.updated_at = stamp;
        brief.archived_at = Some(stamp);
        brief.archive_reason = Some(TaskBriefArchiveReason::UserBoundary);
        brief.archived_by = Some(TaskBriefActor::User);
        brief.archive_note.clone_from(&note);
        save_brief(tx, &brief, stamp)?;
    }
    for lin_id in input.expire_unrelated_lineage_ids {
        append_unique(&mut to_expire, lin_id);
    }
    if !to_expire.is_empty() {
        expire_lineages(tx, session_id, &to_expire, None, at)?;
    }
    let after_turn_task_id = latest_turn_id(tx, session_id)?;
    append_boundary(
        tx,
        session_id,
        &AgentTaskBoundaryView {
            boundary_id: EventId::new(),
            after_turn_task_id,
            action: TaskBoundaryAction::Archived,
            brief_id,
            title,
            by: TaskBriefActor::User,
            note,
            at,
        },
    )?;
    session_view(tx, session_id)
}

pub fn user_reopen(
    tx: &Transaction<'_>,
    session_id: SessionId,
    input: AgentTaskBriefReopenRequest,
    at: UtcTimestamp,
) -> StoreResult<AgentTaskBriefSessionView> {
    ensure_session_idle(tx, session_id)?;
    let (active, archived) = load_all(tx, session_id)?;
    if active.as_ref().is_some_and(|a| a.brief_id == input.brief_id) {
        return session_view(tx, session_id);
    }
    let Some(mut target) = archived.into_iter().find(|b| b.brief_id == input.brief_id) else {
        return Err(Error::Invalid("task_brief.not_found"));
    };
    if let Some(mut current) = active {
        let stamp = at.max(current.updated_at);
        current.revision = next_revision(current.revision)?;
        current.status = TaskBriefStatus::Archived;
        current.updated_at = stamp;
        current.archived_at = Some(stamp);
        current.archive_reason = Some(TaskBriefArchiveReason::UserBoundary);
        current.archived_by = Some(TaskBriefActor::User);
        current.archive_note = Some(format!("Switched to task {}", target.title));
        save_brief(tx, &current, stamp)?;
    }
    let stamp = at.max(target.updated_at);
    target.revision = next_revision(target.revision)?;
    target.status = TaskBriefStatus::Active;
    target.updated_at = stamp;
    target.archived_at = None;
    target.archive_reason = None;
    target.archived_by = None;
    target.archive_note = None;
    save_brief(tx, &target, stamp)?;
    let after_turn_task_id = latest_turn_id(tx, session_id)?;
    let note = input.note.map(|n| n.trim().to_owned()).filter(|n| !n.is_empty());
    append_boundary(
        tx,
        session_id,
        &AgentTaskBoundaryView {
            boundary_id: EventId::new(),
            after_turn_task_id,
            action: TaskBoundaryAction::Reopened,
            brief_id: Some(target.brief_id),
            title: Some(target.title.clone()),
            by: TaskBriefActor::User,
            note,
            at: stamp,
        },
    )?;
    session_view(tx, session_id)
}

/// Formats open milestone IDs and titles for actionable refusal messages.
pub(crate) fn open_milestones_detail(db: &Connection, session_id: SessionId) -> String {
    let Ok((Some(active), _)) = load_all(db, session_id) else {
        return String::new();
    };
    let open = active
        .milestones
        .iter()
        .filter(|m| m.status.is_open())
        .map(|m| format!("{}: {}", m.id, m.title))
        .collect::<Vec<_>>();
    if open.is_empty() { String::new() } else { format!("Open milestones: {}", open.join("; ")) }
}

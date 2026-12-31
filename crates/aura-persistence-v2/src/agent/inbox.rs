//! Revisioned input queue, using the existing immutable Event/Outbox store.
//! Pending text is not model history until the owning consumption transaction.
use super::{facts, session, turns};
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, Transaction};

pub fn load(db: &Connection, id: SessionId) -> StoreResult<AgentInboxProjection> {
    if crate::workspace::session(db, id)?.is_none() {
        return Err(Error::Conflict);
    }
    let value: AgentInboxProjection =
        facts::latest(db, &owner(id), "agent.inbox")?.unwrap_or(AgentInboxProjection {
            session_id: id,
            revision: Revision::INITIAL,
            paused: false,
            pause_reason: None,
            messages: vec![],
        });
    if value.session_id != id || value.revision.value() == 0 {
        return Err(Error::Conflict);
    }
    Ok(value)
}

fn owner(id: SessionId) -> String {
    format!("agent-inbox:{id}")
}

fn save(
    tx: &Transaction<'_>,
    previous: &AgentInboxProjection,
    mut next: AgentInboxProjection,
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    if load(tx, previous.session_id)? != *previous || next.session_id != previous.session_id {
        return Err(Error::Conflict);
    }
    next.revision = Revision::new(previous.revision.value().checked_add(1).ok_or(Error::Conflict)?);
    if serde_json::to_vec(&next)?.len() > 4 * 1024 * 1024 {
        return Err(Error::Invalid("agent.inbox_full"));
    }
    facts::append(tx, EventId::new(), &owner(next.session_id), "agent.inbox", &next, at)?;
    Ok(next)
}

fn addition_is_active(
    db: &Connection,
    session_id: SessionId,
    turn: TurnTaskId,
) -> StoreResult<bool> {
    let active = session::load(db, session_id)?.active_turn;
    if active != Some(turn) {
        return Ok(false);
    }
    let value = turns::load(db, turn)?;
    Ok(value.session_id == session_id
        && !value.state.terminal()
        && super::peer_input::delivery(db, &value)?.is_none())
}

/// Both a consumed queue message and a direct mode start leave their admission fact behind.
pub fn submission_receipt(
    db: &Connection,
    probe: &AgentSubmissionProbe,
) -> StoreResult<AgentSubmissionReceipt> {
    let owner = probe.command_invocation_id.to_string();
    let queued: Option<serde_json::Value> = facts::latest(db, &owner, "agent.inbox_command")?;
    let direct: Option<(AgentStartRequest, AgentRunId)> =
        facts::latest(db, &owner, "agent.submission")?;
    let accepted = match (queued, direct) {
        (None, None) => false,
        (Some(value), None) => {
            serde_json::from_value::<AgentSubmitRequest>(value)?.session_id == probe.session_id
        }
        (None, Some((request, _))) => request.session_id == probe.session_id,
        _ => return Err(Error::Conflict),
    };
    Ok(AgentSubmissionReceipt { accepted })
}

fn replay<T: serde::Serialize>(
    db: &Connection,
    command: CommandInvocationId,
    input: &T,
) -> StoreResult<bool> {
    let previous: Option<serde_json::Value> =
        facts::latest(db, &command.to_string(), "agent.inbox_command")?;
    match previous {
        Some(old) if old == serde_json::to_value(input)? => Ok(true),
        Some(_) => Err(Error::Conflict),
        None => Ok(false),
    }
}

fn receipt(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &impl serde::Serialize,
    at: UtcTimestamp,
) -> StoreResult<()> {
    facts::append(tx, EventId::new(), &command.to_string(), "agent.inbox_command", input, at)
}

/// Whether this exact authenticated submit command already committed, checked before Core
/// reads selected files or issues their authority. A different payload is a conflict.
pub fn submitted(
    db: &Connection,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
) -> StoreResult<bool> {
    replay(db, command, &input.receipt())
}

/// Queues one message with no chosen Skills.
pub fn submit(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    submit_with_skills(tx, command, input, &[], at)
}

/// Queues one message. `skills` are the Skills chosen with it, already checked by Core; only a
/// message that starts a new turn may carry them.
pub fn submit_with_skills(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
    skills: &[LoadedSkillEntry],
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    submit_message(tx, command, input, skills, &[], at)
}

/// Queues one message with its Skills and the pictures and files Core read and checked
/// for it. A repeated command is compared by its receipt, which holds their digests.
pub fn submit_message(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
    skills: &[LoadedSkillEntry],
    prepared: &[super::attachments::PreparedAttachment],
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    submit_chosen(tx, command, input, skills, &[], prepared, at)
}

/// Queues one message as [`submit_message`] does, with each chosen Skill written out as it
/// will follow what the user typed when the message becomes part of the conversation.
pub fn submit_chosen(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
    skills: &[LoadedSkillEntry],
    skill_texts: &[String],
    prepared: &[super::attachments::PreparedAttachment],
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    submit_prepared(
        tx,
        command,
        input,
        &PreparedMessage { skills, skill_texts, attachments: prepared, ..Default::default() },
        at,
    )
}

/// What Core checked and prepared for a message as it was sent.
#[derive(Clone, Copy, Debug, Default)]
pub struct PreparedMessage<'a> {
    /// The Skills chosen with it, and each written out as it follows the message.
    pub skills: &'a [LoadedSkillEntry],
    pub skill_texts: &'a [String],
    /// Its pictures and files, read and checked.
    pub attachments: &'a [super::attachments::PreparedAttachment],
    /// What it refers to, resolved.
    pub references: &'a [ResolvedMessageReference],
    /// Who sent it, when the user did not type it.
    pub sender: Option<&'a MessageSender>,
}

/// Queues one message with what Core prepared for it: its chosen Skills written out, its
/// attachments and what it refers to.
pub fn submit_prepared(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentSubmitRequest,
    message: &PreparedMessage<'_>,
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    let PreparedMessage { skills, skill_texts, attachments: prepared, references, sender } =
        *message;
    let input = &input.receipt();
    if replay(tx, command, input)? {
        return load(tx, input.session_id);
    }
    super::resumption::FileRestoreClaim::ensure_idle(input.session_id)?;
    if prepared.len() != input.attachments.len() {
        return Err(Error::Invalid("agent.attachments_unprepared"));
    }
    validate_agent_message(&input.text, !prepared.is_empty() || !references.is_empty())
        .map_err(|_| Error::Invalid("agent.input_invalid"))?;
    let previous = load(tx, input.session_id)?;
    // A bounded queue is explicit failure, never implicit loss or consumption.
    if previous.messages.len() >= 256
        || previous.messages.iter().map(|m| m.text.len()).sum::<usize>() + input.text.len()
            > 4 * 1024 * 1024
    {
        return Err(Error::Invalid("agent.inbox_full"));
    }
    let destination = match input.destination {
        AgentInputLane::Addition { turn_task_id }
            if addition_is_active(tx, input.session_id, turn_task_id)? =>
        {
            input.destination.clone()
        }
        // A stale UI cannot inject into a different task or manufacture an answer.
        _ => AgentInputLane::NextTurn,
    };
    if !skills.is_empty() && destination != AgentInputLane::NextTurn {
        return Err(Error::Invalid("agent.skills_need_new_turn"));
    }
    let mut next = previous.clone();
    // A pause protects input that is already queued. With nothing pending there
    // is no queue to preserve, and the next authenticated send is a new explicit
    // user action: it must start instead of inheriting a stale pause left by a
    // restart, stop or failure. Messages that are still queued keep the pause.
    if previous.paused && previous.messages.is_empty() {
        next.paused = false;
        next.pause_reason = None;
    }
    let message_id = EventId::new();
    if !skill_texts.is_empty() {
        super::skills::set_chosen_texts(tx, message_id, input.session_id, skill_texts, at)?;
    }
    super::references::set(tx, message_id, input.session_id, references, at)?;
    if let Some(sender) = sender {
        super::sender::set(tx, message_id, input.session_id, sender, at)?;
    }
    next.messages.push(AgentPendingMessage {
        message_id,
        revision: Revision::INITIAL,
        text: input.text.clone(),
        destination,
        created_at: at,
        skills: skills.to_vec(),
        reasoning_effort: input.reasoning_effort,
        speed_mode: input.speed_mode.clone(),
        computer_mode: input.computer_mode,
        attachments: super::attachments::keep(tx, input.session_id, prepared, at)?,
        references: references.iter().map(ResolvedMessageReference::view).collect(),
    });
    let next = save(tx, &previous, next, at)?;
    receipt(tx, command, input, at)?;
    Ok(next)
}

/// Lets a paused queue run again without a command: Aura continued the cut-off turn by itself,
/// and the queued messages follow that turn as they would have followed the one it continues.
pub fn resume(tx: &Transaction<'_>, id: SessionId, at: UtcTimestamp) -> StoreResult<()> {
    let previous = load(tx, id)?;
    if !previous.paused {
        return Ok(());
    }
    let mut next = previous.clone();
    next.paused = false;
    next.pause_reason = None;
    save(tx, &previous, next, at).map(|_| ())
}

pub fn mutate(
    tx: &Transaction<'_>,
    command: CommandInvocationId,
    input: &AgentInboxMutation,
    at: UtcTimestamp,
) -> StoreResult<AgentInboxProjection> {
    if replay(tx, command, input)? {
        return load(tx, input.session_id);
    }
    super::resumption::FileRestoreClaim::ensure_idle(input.session_id)?;
    let previous = load(tx, input.session_id)?;
    if previous.revision != input.expected_revision {
        return Err(Error::Conflict);
    }
    let mut next = previous.clone();
    match &input.action {
        AgentInboxAction::Pause => {
            next.paused = true;
            next.pause_reason = Some("agent.inbox.user_paused".into());
        }
        AgentInboxAction::Resume => {
            next.paused = false;
            next.pause_reason = None;
        }
        AgentInboxAction::Remove { message_id } => {
            let index = next
                .messages
                .iter()
                .position(|m| m.message_id == *message_id)
                .ok_or(Error::Conflict)?;
            let removed = next.messages.remove(index);
            super::attachments::release(tx, input.session_id, &removed.attachments)?;
        }
        action => {
            let id = match action {
                AgentInboxAction::Edit { message_id, .. }
                | AgentInboxAction::Append { message_id, .. }
                | AgentInboxAction::Revoke { message_id } => *message_id,
                _ => return Err(Error::Conflict),
            };
            let message =
                next.messages.iter_mut().find(|m| m.message_id == id).ok_or(Error::Conflict)?;
            message.revision =
                Revision::new(message.revision.value().checked_add(1).ok_or(Error::Conflict)?);
            match action {
                AgentInboxAction::Edit { text, .. } => {
                    validate_agent_message(
                        text,
                        !message.attachments.is_empty() || !message.references.is_empty(),
                    )
                    .map_err(|_| Error::Invalid("agent.input_invalid"))?;
                    message.text = text.clone();
                }
                AgentInboxAction::Append { turn_task_id, .. } => {
                    // Chosen Skills belong to a new turn; they cannot join a running one.
                    if !message.skills.is_empty() {
                        return Err(Error::Invalid("agent.skills_need_new_turn"));
                    }
                    if message.destination != AgentInputLane::NextTurn
                        || !addition_is_active(tx, input.session_id, *turn_task_id)?
                    {
                        return Err(Error::Conflict);
                    }
                    message.destination = AgentInputLane::Addition { turn_task_id: *turn_task_id };
                }
                AgentInboxAction::Revoke { .. } => {
                    if message.destination == AgentInputLane::NextTurn {
                        return Err(Error::Conflict);
                    }
                    message.destination = AgentInputLane::NextTurn;
                }
                _ => return Err(Error::Conflict),
            }
        }
    }
    if next.messages.iter().map(|m| m.text.len()).sum::<usize>() > 4 * 1024 * 1024 {
        return Err(Error::Invalid("agent.inbox_full"));
    }
    let next = save(tx, &previous, next, at)?;
    receipt(tx, command, input, at)?;
    Ok(next)
}

pub fn pending_additions(db: &Connection, turn: &TurnTask) -> StoreResult<bool> {
    Ok(load(db, turn.session_id)?
        .messages
        .iter()
        .any(|m| m.destination == (AgentInputLane::Addition { turn_task_id: turn.turn_task_id })))
}

/// Called inside the transaction that starts/updates the owning Turn. The
/// caller first freezes and persists every message with its original identity.
pub fn consume(
    tx: &Transaction<'_>,
    previous: &AgentInboxProjection,
    turn: TurnTaskId,
    lane: AgentInputLane,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let target = turns::load(tx, turn)?;
    if target.session_id != previous.session_id || target.state.terminal() {
        return Err(Error::Conflict);
    }
    if lane == AgentInputLane::NextTurn && previous.paused {
        return Err(Error::Conflict);
    }
    let ids: Vec<_> =
        previous.messages.iter().filter(|m| m.destination == lane).map(|m| m.message_id).collect();
    if ids.is_empty() {
        return Ok(());
    }
    for id in &ids {
        session::user_message(tx, previous.session_id, *id)?;
    }
    let mut next = previous.clone();
    next.messages.retain(|m| !ids.contains(&m.message_id));
    save(tx, previous, next, at)?;
    let message_revisions = previous
        .messages
        .iter()
        .filter(|m| ids.contains(&m.message_id))
        .map(|m| (m.message_id, m.revision))
        .collect();
    facts::append(
        tx,
        EventId::new(),
        &turn.to_string(),
        "agent.input_consumed",
        &AgentConsumedInput {
            turn_task_id: turn,
            user_event_ids: ids,
            message_revisions,
            destination: lane,
            consumed_at: at,
        },
        at,
    )
}

pub fn consumed(db: &Connection, turn: TurnTaskId) -> StoreResult<Vec<AgentConsumedInput>> {
    let mut q = db.prepare("SELECT payload FROM events WHERE owner=?1 AND kind='agent.input_consumed' ORDER BY sequence")?;
    q.query_map([turn.to_string()], |r| r.get::<_, String>(0))?
        .map(|raw| Ok(serde_json::from_str(&raw?)?))
        .collect()
}

pub fn pause(tx: &Transaction<'_>, id: SessionId, at: UtcTimestamp) -> StoreResult<()> {
    pause_with_reason(tx, id, None, at)
}
pub fn pause_with_reason(
    tx: &Transaction<'_>,
    id: SessionId,
    reason: Option<String>,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let old = load(tx, id)?;
    let mut next = old.clone();
    next.paused = true;
    next.pause_reason = reason;
    // A terminated task cannot receive additions later. Preserve the input for
    // explicit next-turn execution instead of dropping it or changing history.
    for m in &mut next.messages {
        if m.destination != AgentInputLane::NextTurn {
            m.destination = AgentInputLane::NextTurn;
            m.revision = Revision::new(m.revision.value().checked_add(1).ok_or(Error::Conflict)?);
        }
    }
    if old != next {
        save(tx, &old, next, at)?;
    }
    Ok(())
}

pub fn startup(tx: &Transaction<'_>, at: UtcTimestamp) -> StoreResult<()> {
    for id in inbox_sessions(tx)? {
        let queue = load(tx, id)?;
        if !queue.messages.is_empty() {
            pause_with_reason(
                tx,
                id,
                queue.pause_reason.or_else(|| Some("agent.inbox.restart_paused".into())),
                at,
            )?;
        }
    }
    Ok(())
}

/// Older Core paused every known inbox on startup, even an empty one. Its authenticated
/// pause commands have receipts, so a user's pause in the current pause period stays held.
pub(super) fn legacy_empty_pause_is_automatic(
    db: &Connection,
    queue: &AgentInboxProjection,
) -> StoreResult<bool> {
    if !queue.paused || !queue.messages.is_empty() || queue.pause_reason.is_some() {
        return Ok(false);
    }
    let manual = db.query_row(
        "SELECT EXISTS(
            SELECT 1 FROM events WHERE kind='agent.inbox_command'
              AND sequence>COALESCE((
                  SELECT MAX(sequence) FROM events
                  WHERE owner=?1 AND kind='agent.inbox' AND json_extract(payload,'$.paused')=0
              ),0)
              AND json_extract(payload,'$.session_id')=?2
              AND json_extract(payload,'$.action.action')='pause'
        )",
        rusqlite::params![owner(queue.session_id), queue.session_id.to_string()],
        |row| row.get::<_, bool>(0),
    )?;
    Ok(!manual)
}

/// Reads pending input without changing any user's, restart's or failure's pause.
pub fn pending_sessions(db: &Connection) -> StoreResult<Vec<SessionId>> {
    let mut pending = Vec::new();
    for id in inbox_sessions(db)? {
        if !load(db, id)?.messages.is_empty() {
            pending.push(id);
        }
    }
    Ok(pending)
}

fn inbox_sessions(db: &Connection) -> StoreResult<Vec<SessionId>> {
    // Every inbox is an owner of this prefix: a range of the index, not the journal.
    let mut q = db.prepare(
        "SELECT DISTINCT owner FROM events \
         WHERE owner>='agent-inbox:' AND owner<'agent-inbox;' AND kind='agent.inbox'",
    )?;
    let owners = q.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    let mut sessions = Vec::new();
    for name in owners {
        let id = name
            .strip_prefix("agent-inbox:")
            .ok_or(Error::Conflict)?
            .parse()
            .map_err(|_| Error::Conflict)?;
        sessions.push(id);
    }
    Ok(sessions)
}

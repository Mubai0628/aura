//! A handoff owns exactly one dispatch and budget reservation. A deliberate continuation
//! binds another run to that delivery without replacing the durable first claim.
use super::*;
use aura_agent_collaboration::{PeerDeliveryKind, graph};

pub fn for_run(db: &Connection, run: AgentRunId) -> StoreResult<Option<Delivery>> {
    if let Some(delivery) = dispatch::for_run(db, run)? {
        return Ok(Some(delivery));
    }
    let id: Option<EventId> = facts::latest(db, &run.to_string(), "agent.peer_attempt")?;
    id.map(|id| dispatch::load(db, id)?.ok_or(Error::Conflict)).transpose()
}

pub fn current_run(db: &Connection, delivery: &Delivery) -> StoreResult<Option<AgentRunId>> {
    let Some(original) = delivery.target_run else { return Ok(None) };
    let Some(id) = facts::latest::<TurnTaskId>(db, &delivery.id.to_string(), "agent.peer_head")?
    else {
        return Ok(Some(original));
    };
    let Some(turn) = turns::try_load(db, id)? else { return Ok(None) };
    if turn.session_id != delivery.target
        || turn.root_user_event_id != delivery.id
        || turn.workspace_id != delivery.origin.workspace_id
        || facts::latest::<EventId>(db, &turn.agent_run_id.to_string(), "agent.peer_attempt")?
            != Some(delivery.id)
    {
        return Err(Error::Conflict);
    }
    Ok(Some(turn.agent_run_id))
}

pub(super) fn recipient_stopped(db: &Connection, run: AgentRunId) -> StoreResult<bool> {
    Ok(facts::latest::<bool>(db, &run.to_string(), "agent.peer_recipient_stop")? == Some(true))
}

pub(crate) fn verify(db: &Connection, source: &TurnTask, delivery: &Delivery) -> StoreResult<()> {
    let sender = delivery.sender.session_id;
    let target = delivery.target;
    let workspace = source.workspace_id;
    let root = &delivery.origin;
    let graph = graph::load(db, sender, workspace)?;
    let active_link = graph.edges.iter().any(|edge| {
        (edge.source_session_id == sender && edge.target_session_id == target)
            || (delivery.kind == PeerDeliveryKind::Question
                && edge.source_session_id == target
                && edge.target_session_id == sender)
    });
    let scope = |session| -> StoreResult<bool> {
        Ok(crate::workspace::session(db, session)?.is_some_and(|s| s.workspace_id == workspace))
    };
    let lineage = lineage::load(db, root.lineage_id)?;
    if !active_link
        || delivery.cancelled
        || root.workspace_id != workspace
        || current_run(db, delivery)? != Some(source.agent_run_id)
        || delivery.id != source.root_user_event_id
        || target != source.session_id
        || !scope(sender)?
        || !scope(root.session_id)?
        || !scope(target)?
        || lineage.root_user_event_id != root.root_event_id
        || lineage.session_id != root.session_id
        || lineage.revision < root.lineage_revision
        || matches!(lineage.state, TaskLineageState::CancelledByUser | TaskLineageState::Expired)
        || (matches!(source.state, TurnTaskState::Cancelled)
            && !recipient_stopped(db, source.agent_run_id)?)
        || facts::latest::<bool>(db, &source.agent_run_id.to_string(), "agent.peer_recipient_stop")?
            == Some(false)
        || source.mode != AgentTaskMode::Normal
        || mode::load(db, target)?.is_some_and(|m| m.is_active_special() || m.disposition_required)
        || !inbox::load(db, target)?.messages.is_empty()
        || dispatch::review::waiting(db, delivery.id)?
        || dispatch::controls::budget(db, workspace, root.root_event_id)?.stopped
    {
        return Err(Error::Invalid("agent.continue_peer_unavailable"));
    }
    Ok(())
}

pub(super) fn bind(
    tx: &Transaction<'_>,
    delivery: &Delivery,
    turn: &TurnTask,
    at: UtcTimestamp,
) -> StoreResult<()> {
    facts::append(
        tx,
        EventId::new(),
        &turn.agent_run_id.to_string(),
        "agent.peer_attempt",
        &delivery.id,
        at,
    )?;
    facts::append(
        tx,
        EventId::new(),
        &delivery.id.to_string(),
        "agent.peer_head",
        &turn.turn_task_id,
        at,
    )?;
    dispatch::controls::reopen_result(tx, delivery)
}

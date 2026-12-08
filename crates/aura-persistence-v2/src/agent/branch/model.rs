//! The model side of a branch: the history its requests begin with, and what the model can read
//! back of it with `context.read_events`, `context.read_tool_result` and `context.read_compaction`.
use super::record::{
    self, CarriedModel, CarriedRow, CarriedToolResult, CarriedUserMessage, USER_KIND,
};
use aura_domain_common::*;
use aura_model_domain::{LogicalConversationItem, ProviderToolCallWireBinding};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeMap;

/// The carried turns' history, as the model was sent it, oldest first.
pub struct ModelPrefix {
    pub items: Vec<LogicalConversationItem>,
    pub wire_bindings: Vec<ProviderToolCallWireBinding>,
}

/// The branch's record for the model side. While its older turns are still being carried
/// the model is sent nothing of it; a run waits for the copy to finish first.
fn finished(db: &Connection, session: SessionId) -> StoreResult<Option<record::BranchRecord>> {
    match record::load(db, session)? {
        Some(branch) if branch.copying.is_some() => Err(Error::Invalid("agent.branch_copying")),
        branch => Ok(branch),
    }
}

fn carried(db: &Connection, session: SessionId) -> StoreResult<Vec<CarriedModel>> {
    let Some(branch) = finished(db, session)? else { return Ok(Vec::new()) };
    branch.turns.iter().map(|turn| record::read_json(db, session, turn.model_artifact_id)).collect()
}

pub fn model_prefix(db: &Connection, session: SessionId) -> StoreResult<Option<ModelPrefix>> {
    if finished(db, session)?.is_none() {
        return Ok(None);
    }
    let mut prefix = ModelPrefix { items: Vec::new(), wire_bindings: Vec::new() };
    for model in carried(db, session)? {
        prefix.items.extend(model.items);
        prefix.wire_bindings.extend(model.wire_bindings);
    }
    Ok(Some(prefix))
}

/// Apply the local read budget before loading a carried turn's transcript and tool artifacts.
pub(crate) fn context_prefix(
    db: &Connection,
    session: SessionId,
    plan: &mut crate::agent::model_context::ReadPlan,
) -> StoreResult<Option<ModelPrefix>> {
    let Some(branch) = finished(db, session)? else { return Ok(None) };
    let mut selected = Vec::new();
    for turn in branch.turns.iter().rev() {
        let (bytes, ids) = model_index(db, session, turn.model_artifact_id)?;
        if plan.include_carried(bytes, &ids) {
            selected.push(turn.model_artifact_id);
        }
    }
    let mut prefix = ModelPrefix { items: vec![], wire_bindings: vec![] };
    for id in selected.into_iter().rev() {
        let model: CarriedModel = record::read_json(db, session, id)?;
        prefix.items.extend(model.items.into_iter().filter(|i| !plan.omits(event_of(i))));
        prefix.wire_bindings.extend(model.wire_bindings);
    }
    Ok(Some(prefix))
}

/// Each carried item's place in the conversation. A compaction orders history units by it; the
/// conversation they came from may no longer exist to ask.
pub fn history_sequences(
    db: &Connection,
    session: SessionId,
) -> StoreResult<BTreeMap<EventId, u64>> {
    let mut sequences = BTreeMap::new();
    if let Some(branch) = finished(db, session)? {
        for turn in &branch.turns {
            let (_, rows) = model_index(db, session, turn.model_artifact_id)?;
            for (id, sequence) in rows {
                sequences.insert(id, u64::try_from(sequence).map_err(|_| Error::Conflict)?);
            }
        }
    }
    Ok(sequences)
}

/// Extract identities and ordering in SQLite. Reading a selected artifact still verifies its bytes.
fn model_index(
    db: &Connection,
    session: SessionId,
    artifact: ArtifactId,
) -> StoreResult<(u64, Vec<(EventId, i64)>)> {
    let hash = aura_persistence_core::artifact::identity(db, artifact, &session.to_string())?;
    let packed: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM model_packed_manifests WHERE object_hash=?1)",
        [&hash.hex],
        |row| row.get(0),
    )?;
    let original = packed
        .then(|| aura_persistence_core::artifact::read(db, artifact, &session.to_string()))
        .transpose()?;
    let (bytes,ids,sequences):(i64,String,String)=db.query_row(
        "WITH decoded(body) AS (SELECT CAST(coalesce(?2,bytes) AS TEXT) FROM artifact_objects WHERE hash=?1)
         SELECT octet_length(body),(SELECT json_group_array(json_extract(value,'$.source_event_id'))
         FROM json_each(body,'$.items')),json_extract(body,'$.sequences') FROM decoded",
        params![hash.hex,original], |row|Ok((row.get(0)?,row.get(1)?,row.get(2)?)))?;
    let ids: Vec<EventId> = serde_json::from_str(&ids)?;
    let sequences: Vec<i64> = serde_json::from_str(&sequences)?;
    if ids.len() != sequences.len() {
        return Err(Error::Conflict);
    }
    Ok((
        u64::try_from(bytes).map_err(|_| Error::Conflict)?,
        ids.into_iter().zip(sequences).collect(),
    ))
}

pub(super) fn event_of(item: &LogicalConversationItem) -> EventId {
    match item {
        LogicalConversationItem::User { source_event_id, .. }
        | LogicalConversationItem::Assistant { source_event_id, .. }
        | LogicalConversationItem::ToolResult { source_event_id, .. } => *source_event_id,
    }
}

/// The text of a user message this branch carried, for the check that the model is sent exactly
/// what the user wrote.
pub fn carried_user_text(
    db: &Connection,
    session: SessionId,
    event: EventId,
) -> StoreResult<Option<String>> {
    let raw: Option<String> = db
        .query_row(
            "SELECT payload FROM events WHERE owner=?1 AND kind=?2 AND version=1 \
             AND json_extract(payload,'$.event_id')=?3",
            params![record::owner(session), USER_KIND, event.to_string()],
            |row| row.get(0),
        )
        .optional()?;
    raw.map(|raw| {
        let message: CarriedUserMessage = aura_persistence_core::record::decode(&raw)?;
        if message.event_id != event {
            return Err(Error::Conflict);
        }
        Ok(message.text)
    })
    .transpose()
}

/// What `context.read_events` reads of the carried turns, oldest first.
pub(crate) fn carried_rows(db: &Connection, session: SessionId) -> StoreResult<Vec<CarriedRow>> {
    Ok(carried(db, session)?.into_iter().flat_map(|model| model.rows).collect())
}

/// What `context.read_tool_result` reads of one carried tool call.
pub(crate) fn carried_tool_result(
    db: &Connection,
    session: SessionId,
    call: ToolCallId,
) -> StoreResult<Option<CarriedToolResult>> {
    Ok(carried(db, session)?
        .into_iter()
        .flat_map(|model| model.tool_results)
        .find(|result| result.tool_call_id == call))
}

/// The branch's copy of a compaction the model knows by its original identity.
pub(crate) fn carried_compaction(
    db: &Connection,
    session: SessionId,
    original: ContextProjectionSnapshotId,
) -> StoreResult<Option<ContextProjectionSnapshotId>> {
    Ok(finished(db, session)?.and_then(|branch| {
        branch
            .compactions
            .iter()
            .find(|copy| copy.original_id == original)
            .map(|copy| copy.compaction_id)
    }))
}

/// Each carried turn's root user message, by turn.
pub(crate) fn carried_roots(
    db: &Connection,
    session: SessionId,
) -> StoreResult<BTreeMap<TurnTaskId, EventId>> {
    Ok(finished(db, session)?
        .map(|branch| {
            branch.turns.iter().map(|turn| (turn.turn_task_id, turn.root_user_event_id)).collect()
        })
        .unwrap_or_default())
}

/// A carried turn as the history tools see it: its first message and whether it completed.
pub(crate) struct CarriedHead {
    pub completed: bool,
    /// Its first message's place in the carried history.
    pub sequence: u64,
    pub sent_at: UtcTimestamp,
    pub text: String,
}

/// The carried turns, oldest first, each by its first message.
pub(crate) fn carried_heads(db: &Connection, session: SessionId) -> StoreResult<Vec<CarriedHead>> {
    let Some(branch) = finished(db, session)? else { return Ok(Vec::new()) };
    let rows = carried_rows(db, session)?;
    let mut heads = Vec::new();
    for turn in &branch.turns {
        let display: record::CarriedDisplay =
            record::read_json(db, session, turn.display_artifact_id)?;
        let Some(row) = rows.iter().find(|row| row.view.event_id == turn.root_user_event_id) else {
            continue;
        };
        let sent_at = display
            .view
            .user_messages
            .iter()
            .find(|message| message.event_id == turn.root_user_event_id)
            .map_or(display.view.turn.created_at, |message| message.at);
        heads.push(CarriedHead {
            completed: matches!(
                display.view.turn.state,
                aura_agent_domain::TurnTaskState::Completed { .. }
            ),
            sequence: row.view.session_sequence.value(),
            sent_at,
            text: row.view.content.clone(),
        });
    }
    Ok(heads)
}

/// When each carried user message was sent.
pub(crate) fn carried_user_times(
    db: &Connection,
    session: SessionId,
) -> StoreResult<BTreeMap<EventId, UtcTimestamp>> {
    let Some(branch) = finished(db, session)? else { return Ok(BTreeMap::new()) };
    let mut times = BTreeMap::new();
    for turn in &branch.turns {
        let display: record::CarriedDisplay =
            record::read_json(db, session, turn.display_artifact_id)?;
        times.extend(
            display.view.user_messages.iter().map(|message| (message.event_id, message.at)),
        );
    }
    Ok(times)
}

/// Every carried tool call's name, input and result, by call.
pub(crate) fn carried_tool_results(
    db: &Connection,
    session: SessionId,
) -> StoreResult<BTreeMap<ToolCallId, CarriedToolResult>> {
    Ok(carried(db, session)?
        .into_iter()
        .flat_map(|model| model.tool_results)
        .map(|result| (result.tool_call_id, result))
        .collect())
}

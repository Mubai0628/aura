use super::{facts, turns};
use aura_agent_domain::{AgentInspectorRequest, ModelStepState};
use aura_context_domain::{
    AgentPromptInspection, ContextProjectionSnapshot, PromptInspectorActivitySourceView,
    PromptInspectorProjection, PromptInspectorTaskLineageView, SessionCacheUsageView,
};
use aura_domain_common::*;
use aura_model_domain::ModelExecutionSnapshot;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use rusqlite::{Connection, Transaction};

/// A turn awaiting semantic reconciliation has only a reserved lineage ID.
/// Do not fabricate that lineage or read it as an existing persistent record.
pub fn active_lineage_view(
    db: &Connection,
    turn_id: TurnTaskId,
) -> StoreResult<Option<PromptInspectorTaskLineageView>> {
    let turn = turns::load(db, turn_id)?;
    if turn.lineage_resolution_required {
        return Ok(None);
    }
    lineage_view(db, turn.lineage_id).map(Some)
}

pub fn lineage_view(
    db: &Connection,
    id: TaskLineageId,
) -> StoreResult<PromptInspectorTaskLineageView> {
    let lineage = super::lineage::load(db, id)?;
    let preview = lineage
        .sources
        .iter()
        .map(|source| source.immutable_preview.as_str())
        .collect::<Vec<_>>()
        .join("\n");
    Ok(PromptInspectorTaskLineageView {
        lineage_id: id,
        revision: lineage.revision,
        state: serde_json::to_value(lineage.state)?.as_str().ok_or(Error::Conflict)?.into(),
        source_count: u32::try_from(lineage.sources.len()).map_err(|_| Error::Conflict)?,
        completion_policy: serde_json::to_value(&lineage.completion_policy)?["policy"]
            .as_str()
            .ok_or(Error::Conflict)?
            .into(),
        completion_gate: serde_json::to_value(&lineage.completion_gate)?["gate"]
            .as_str()
            .ok_or(Error::Conflict)?
            .into(),
        source_recheck_required: lineage.source_recheck_required(),
        preview_characters: preview.chars().count() as u64,
        // Matches the P06 default UTF-8 byte upper-bound estimator.
        preview_estimated_tokens: preview.len() as u64,
    })
}

pub fn previous_context(
    db: &Connection,
    session: SessionId,
) -> StoreResult<Option<ContextProjectionSnapshot>> {
    // The context the newest step was sent with (`counted_request::last_sent_steps`).
    let newest = super::counted_request::last_sent_steps(db, session, 1)?;
    let id = match newest.first() {
        Some((_, sent)) => super::counted_request::sent_context(db, session, sent)?,
        None => None,
    };
    match id {
        Some(id) => crate::context::snapshot(db, id.parse().map_err(|_| Error::Conflict)?),
        None => Ok(None),
    }
}

/// Successful context projection for the next ordinary request. An interrupted draft can
/// still be displayed by the inspector, but never replaces this prefix.
pub fn adopted_context(
    db: &Connection,
    turn: &aura_agent_domain::TurnTask,
) -> StoreResult<Option<ContextProjectionSnapshot>> {
    let Some(raw) = crate::context::latest_adopted_in_scope(db, turn)? else { return Ok(None) };
    match crate::context::snapshot(db, raw.parse().map_err(|_| Error::Conflict)?) {
        Ok(snapshot) => Ok(snapshot),
        Err(Error::Invalid(_) | Error::Conflict | Error::Json(_)) => Ok(None),
        Err(error) => Err(error),
    }
}

pub fn freeze(
    tx: &Transaction<'_>,
    view: &PromptInspectorProjection,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let step = view.active_model_step_id.ok_or(Error::Conflict)?;
    let snapshot = crate::model::step_snapshot(tx, step)?;
    freeze_projection(tx, view, &snapshot, at)
}

/// Store an estimate for an existing preparation slot without attaching an execution to the step.
pub fn freeze_compaction_preview(
    tx: &Transaction<'_>,
    view: &PromptInspectorProjection,
    preview: &ModelExecutionSnapshot,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let step = turns::step(tx, preview.model_step_id)?;
    if step.state != ModelStepState::Preparing {
        return Err(Error::Conflict);
    }
    freeze_projection(tx, view, preview, at)?;
    facts::append(
        tx,
        EventId::new(),
        &step.model_step_id.to_string(),
        COMPACTION_PREVIEW,
        preview,
        at,
    )
}

pub fn frozen_projection(
    db: &Connection,
    step: ModelStepId,
) -> StoreResult<Option<PromptInspectorProjection>> {
    facts::latest(db, &step.to_string(), "agent.prompt_inspector")
}

fn freeze_projection(
    tx: &Transaction<'_>,
    view: &PromptInspectorProjection,
    snapshot: &ModelExecutionSnapshot,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let step = snapshot.model_step_id;
    if view.active_model_step_id != Some(step)
        || view.context_snapshot_id != Some(snapshot.context_snapshot_id)
        || view.prompt_bundle_snapshot_id != Some(snapshot.prompt_bundle_snapshot_id)
        || view.model_profile_id != Some(snapshot.model_profile_id)
        || frozen_projection(tx, step)?.is_some()
    {
        return Err(Error::Conflict);
    }
    if view.reduction.as_ref().is_some_and(|reduction| reduction.history_on_demand) {
        // Keep the version-one projection readable by older builds that reject new fields.
        let mut frozen = view.clone();
        if let Some(reduction) = &mut frozen.reduction {
            reduction.history_on_demand = false;
        }
        facts::append(tx, EventId::new(), &step.to_string(), HISTORY_ON_DEMAND, &true, at)?;
        facts::append(tx, EventId::new(), &step.to_string(), "agent.prompt_inspector", &frozen, at)
    } else {
        facts::append(tx, EventId::new(), &step.to_string(), "agent.prompt_inspector", view, at)
    }
}

/// The sessions behind the other tasks a step's task state numbered. It is a fact of its own, so
/// the frozen inspector keeps the shape an earlier version reads.
pub fn freeze_activity_sources(
    tx: &Transaction<'_>,
    step: ModelStepId,
    sources: &[PromptInspectorActivitySourceView],
    at: UtcTimestamp,
) -> StoreResult<()> {
    if sources.is_empty() {
        return Ok(());
    }
    facts::append(tx, EventId::new(), &step.to_string(), ACTIVITY_SOURCES, &sources, at)
}

const COMPACTION_PREVIEW: &str = "agent.prompt_inspector.compaction_preview";
const ACTIVITY_SOURCES: &str = "agent.prompt_inspector.activity_sources";
const HISTORY_ON_DEMAND: &str = "agent.prompt_inspector.history_on_demand";

pub fn read(
    db: &Connection,
    request: &AgentInspectorRequest,
) -> StoreResult<AgentPromptInspection> {
    let step = turns::step(db, request.model_step_id)?;
    let run = turns::load_run(db, step.agent_run_id)?;
    if turns::load(db, run.turn_task_id)?.session_id != request.session_id {
        return Err(Error::Conflict);
    }
    let mut projection = frozen_projection(db, step.model_step_id)?
        .ok_or(Error::Invalid("agent.inspector_not_recorded"))?;
    if let Some(reduction) = &mut projection.reduction {
        reduction.history_on_demand |=
            facts::latest::<bool>(db, &step.model_step_id.to_string(), HISTORY_ON_DEMAND)?
                .unwrap_or_default();
    }
    let preview = if step.state == ModelStepState::Cancelled {
        facts::latest(db, &step.model_step_id.to_string(), COMPACTION_PREVIEW)?
    } else {
        None
    };
    let execution = match preview {
        Some(snapshot) => snapshot,
        None => crate::model::step_snapshot(db, step.model_step_id)?,
    };
    // Only a conversation's newest full snapshots are kept; an older step shows its figures.
    let context = crate::context::snapshot(db, execution.context_snapshot_id)?;
    if projection.session_id != request.session_id
        || projection.context_snapshot_id != Some(execution.context_snapshot_id)
    {
        return Err(Error::Conflict);
    }
    if matches!(step.state, ModelStepState::Completed { .. }) {
        let usage = super::history::output(db, step.model_step_id)?.usage;
        projection.cache_usage.actual_input_tokens = Some(usage.input_tokens);
        projection.cache_usage.actual_cached_input_tokens = usage.cached_input_tokens;
    }
    // A read that cannot add up the conversation still shows the step.
    let session_cache = session_cache(db, request.session_id).ok();
    let activity_sources =
        facts::latest(db, &step.model_step_id.to_string(), ACTIVITY_SOURCES)?.unwrap_or_default();
    Ok(AgentPromptInspection { projection, execution, context, session_cache, activity_sources })
}

/// The conversation's finished requests, and what their Providers read from the cache. Each
/// finished step names the response event it recorded; the usage is read from there.
pub fn session_cache(db: &Connection, session: SessionId) -> StoreResult<SessionCacheUsageView> {
    let (steps, reported_steps, input_tokens, cached_input_tokens): (i64, i64, i64, i64) = db
        .query_row(
            "SELECT count(*),                     count(json_extract(e.payload,'$.usage.cached_input_tokens')),                     coalesce(sum(CASE WHEN json_extract(e.payload,'$.usage.cached_input_tokens')                         IS NOT NULL THEN json_extract(e.payload,'$.usage.input_tokens') END),0),                     coalesce(sum(json_extract(e.payload,'$.usage.cached_input_tokens')),0)              FROM turn_tasks t JOIN agent_runs r ON r.turn_task_id=t.id              JOIN model_steps m ON m.agent_run_id=r.id AND m.state='completed'              JOIN events e ON e.event_id=json_extract(m.payload,'$.state.assistant_event_id')              WHERE t.session_id=?1",
            [session.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )?;
    let count = |value: i64| u64::try_from(value).unwrap_or_default();
    Ok(SessionCacheUsageView {
        steps: count(steps),
        reported_steps: count(reported_steps),
        input_tokens: count(input_tokens),
        cached_input_tokens: count(cached_input_tokens),
    })
}

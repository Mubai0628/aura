//! Recent summary outcomes for an automatic tool continuation. The failed draft
//! is never an adopted request. Only the failure, route and retry identity matter.
use super::*;
use aura_agent_domain::ModelStep;

pub struct SummaryFailure {
    pub code: String,
    pub attempt: ModelExecutionSnapshot,
    pub retrying_continuation: bool,
}

/// Search only preceding steps of this run. A subsequent committed summary ends
/// the streak, including when the ordinary request following it did not finish.
pub fn recent_summary_failure(
    db: &Connection,
    current: &ModelStep,
    lookback: u32,
) -> StoreResult<Option<SummaryFailure>> {
    // Drive the scan from the run/ordinal and event-owner indexes. In particular,
    // do not walk all compaction manifests or load any earlier conversation bodies.
    let row: Option<(String, Option<String>, Option<String>)> = db.query_row(
        "SELECT s.id, s.snapshot_id, CASE WHEN e.kind='context.compaction_failure'
             THEN json_extract(e.payload,'$.code') END
         FROM model_steps AS s CROSS JOIN events AS e ON e.owner=s.id
         WHERE s.agent_run_id=?1 AND s.ordinal>=?2 AND s.ordinal<?3
           AND e.version=1 AND (e.kind='context.compaction_failure' OR
                (e.kind='agent.prompt_inspector' AND json_extract(e.payload,'$.reduction.compacted')=1))
         ORDER BY s.ordinal DESC, e.sequence DESC LIMIT 1",
        params![current.agent_run_id.to_string(),current.ordinal.saturating_sub(lookback),current.ordinal],
        |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
    ).optional()?;
    let Some((id, Some(snapshot), Some(code))) = row else { return Ok(None) };
    let id = id.parse().map_err(|_| Error::Conflict)?;
    let Some(attempt) = crate::model::snapshot(db, snapshot.parse().map_err(|_| Error::Conflict)?)?
    else {
        return Ok(None);
    };
    let failed = crate::agent::turns::step(db, id)?;
    if failed.agent_run_id != current.agent_run_id || attempt.model_step_id != id {
        return Err(Error::Conflict);
    }
    let retrying_continuation = failed.continuation == current.continuation
        && matches!(failed.state, ModelStepState::Failed { .. })
        && crate::model::transient_retry::retried(db, id)?;
    Ok(Some(SummaryFailure { code, attempt, retrying_continuation }))
}

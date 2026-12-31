//! A user can leave a lost foreground command unresolved and explicitly skip it.
//! The decision belongs to the successor. It never edits an operation or an episode.
use super::*;
use aura_execution_contract::{
    AttemptState, ExecutionOutcome, ExecutionResult, SideEffectStateV1, TerminationEvidence,
};
use aura_persistence_core::artifact;
use aura_tool_contract::{NormalizedToolCallInputStateV1 as Input, ToolResultOutcomeV1};
use aura_windows_user_contract::{ManagedShell, ManagedShellCommand};
use serde_json::{Value, json};

#[cfg(test)]
mod tests;

#[derive(Serialize)]
struct LostCommand {
    operation: SecurityOperationId,
    call: ToolCallId,
    shell: InterruptedShell,
    script: String,
    pid: u32,
    started: UtcTimestamp,
    working_dir: Option<String>,
    receipt: ArtifactId,
    binding: ContentHash,
}

#[derive(Clone, Debug)]
pub struct ObservedCommand {
    pub operation: SecurityOperationId,
    pub call: ToolCallId,
    pub shell: InterruptedShell,
    pub script: String,
    pub pid: u32,
    pub started: UtcTimestamp,
    pub working_dir: Option<String>,
}

#[derive(Serialize)]
pub struct Interruption {
    point: ResumePoint,
    episode: u32,
    commands: Vec<LostCommand>,
}

/// The ordered set must account for every unknown operation in both journals.
/// This excludes live writers, missing attempts, ambiguous file effects and
/// unconfirmed sends, even when a shell in the same batch is reviewable.
pub(super) fn candidate(
    db: &Connection,
    source: &TurnTask,
    status: &operations::Status,
) -> StoreResult<Option<Interruption>> {
    if status.uncertain.is_empty()
        || status.blocks_restore
        || !matches!(&source.state, TurnTaskState::RecoveryRequired { reason } if reason == "agent.core_restarted")
        || application::purpose(db, source.agent_run_id)? != AgentTaskPurpose::Conversation
    {
        return Ok(None);
    }
    let run = turns::load_run(db, source.agent_run_id)?;
    let AgentRunState::RecoveryRequired { episode } = run.state else { return Ok(None) };
    let mut ids: Vec<_> = status.uncertain.iter().map(|(id, _)| *id).collect();
    ids.sort_unstable();
    let episodes = crate::agent::recovery::episodes(db, source.agent_run_id)?;
    if run.turn_task_id != source.turn_task_id
        || episodes.last().is_none_or(|last| {
            last.agent_run_id != source.agent_run_id
                || last.ordinal != episode
                || last.reason != "agent.core_restarted"
                || last.resolved_at.is_some()
                || last.unresolved_operation_ids != ids
        })
    {
        return Ok(None);
    }
    let mut commands = Vec::new();
    let mut bytes = 0;
    for &(id, call) in &status.uncertain {
        let Some(command) = lost_command(db, source, id, call)? else { return Ok(None) };
        bytes += command.script.len();
        if bytes > 256 * 1024 {
            return Ok(None);
        }
        commands.push(command);
    }
    Ok(Some(Interruption { point: source.into(), episode, commands }))
}

fn lost_command(
    db: &Connection,
    source: &TurnTask,
    id: SecurityOperationId,
    call: ToolCallId,
) -> StoreResult<Option<LostCommand>> {
    let key = id.to_string();
    let Some((raw, receipt)) = db.query_row(
        "SELECT o.payload,r.payload FROM operations o
         JOIN execution_results r ON r.operation_id=o.id AND r.ordinal=1
         JOIN operation_artifact_links l ON l.operation_id=o.id AND l.artifact_id=r.receipt_artifact_id
         WHERE o.id=?1 AND o.kind IN ('shell.powershell','shell.cmd') AND o.state='unknown'
           AND o.kind=json_extract(o.payload,'$.content.action_kind')
           AND l.purpose='execution_evidence' AND r.receipt_artifact_id=json_extract(r.payload,'$.receipt.evidence_ref')
           AND r.outcome=?2 AND r.side_effect=?3",
        rusqlite::params![key,record::encode(&ExecutionOutcome::Unknown)?,record::encode(&SideEffectStateV1::Unknown)?],
        |r| Ok((r.get::<_,String>(0)?, r.get::<_,String>(1)?)),
    ).optional()? else { return Ok(None) };
    let operation: aura_execution_contract::SecuredOperation = record::decode(&raw)?;
    let identity = &operation.content.identity;
    let attempt = crate::execution::load(db, id, 1)?;
    let AttemptState::Terminal { result } = &attempt.state else { return Ok(None) };
    let stored: ExecutionResult = record::decode(&receipt)?;
    if operation.operation_id != id
        || identity.session_id != Some(source.session_id)
        || identity.agent_run_id != Some(source.agent_run_id)
        || identity.turn_task_id != Some(source.turn_task_id)
        || identity.workspace_id != Some(source.workspace_id)
        || attempt.binding.operation_fingerprint != operation.fingerprint
        || attempt.binding.attempt.operation_id != id
        || attempt.binding.attempt.ordinal.get() != 1
        || attempt.dispatched_at.is_none()
        || result.as_ref() != &stored
        || result.outcome != ExecutionOutcome::Unknown
        || result.side_effect != SideEffectStateV1::Unknown
        || result.termination != TerminationEvidence::Unknown
    {
        return Ok(None);
    }
    let evidence = result.receipt.evidence_ref;
    let proof: Value = serde_json::from_slice(&artifact::read(db, evidence, &key)?)?;
    if proof
        != json!({"schema":"windows-user-execution-evidence-v2","observation":null,
        "missing":["direct_exit_status"],"replayed":false})
    {
        return Ok(None);
    }
    let original = crate::tool::execution::call(db, call)?;
    let Input::Ready { arguments, .. } = &original.call.input else { return Ok(None) };
    let command: ManagedShellCommand = serde_json::from_value(operation.content.action)?;
    let shell = match (operation.content.action_kind.as_str(), command.shell) {
        ("shell.powershell", ManagedShell::PowerShell) => InterruptedShell::PowerShell,
        ("shell.cmd", ManagedShell::Cmd) => InterruptedShell::Cmd,
        _ => return Ok(None),
    };
    if original.attempt_id.is_none()
        || original.result.is_none_or(|r| {
            r.tool_call_id != call
                || r.side_effect_state != SideEffectStateV1::Unknown
                || !matches!(r.outcome, ToolResultOutcomeV1::Indeterminate { .. })
        })
        || command.validate().is_err()
        || arguments["script"] != command.script
    {
        return Ok(None);
    }
    let Some((pid, started)) = foreground(db, &key)? else { return Ok(None) };
    let working_dir = (!command.working_directory.is_empty()).then_some(command.working_directory);
    let binding = ContentHash::blake3(&serde_json::to_vec(&attempt)?);
    Ok(Some(LostCommand {
        operation: id,
        call,
        shell,
        script: command.script,
        pid,
        started,
        working_dir,
        receipt: evidence,
        binding,
    }))
}

/// Inspects uncertain shell operations for any recorded `shell.started` PID, regardless of whether
/// file restore is blocked or a stop event was already recorded, so the dialog keeps showing the
/// command card and can flip to `ended` once it terminates.
pub(super) fn observed_commands(
    db: &Connection,
    _source: &TurnTask,
    status: &operations::Status,
) -> StoreResult<Vec<ObservedCommand>> {
    let mut commands = Vec::new();
    for &(id, call) in &status.uncertain {
        let key = id.to_string();
        let Some((kind, raw)) = db
            .query_row(
                "SELECT kind, payload FROM operations WHERE id=?1 AND kind IN ('shell.powershell','shell.cmd')",
                [&key],
                |r| Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?)),
            )
            .optional()?
        else {
            continue;
        };
        let Some(payload_raw) = db
            .query_row(
                "SELECT payload FROM events WHERE owner=?1 AND kind='shell.started' ORDER BY sequence DESC LIMIT 1",
                [&key],
                |r| r.get::<_, String>(0),
            )
            .optional()?
        else {
            continue;
        };
        let Ok(payload) = record::decode::<Value>(&payload_raw) else {
            continue;
        };
        let Some(pid) =
            payload["process_id"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0)
        else {
            continue;
        };
        let Ok(started) = serde_json::from_value::<UtcTimestamp>(payload["at"].clone()) else {
            continue;
        };
        let shell_from_op = record::decode::<aura_execution_contract::SecuredOperation>(&raw)
            .ok()
            .and_then(|op| serde_json::from_value::<ManagedShellCommand>(op.content.action).ok());
        let (shell, script, working_dir) = if let Some(cmd) = shell_from_op {
            let shell = match (kind.as_str(), cmd.shell) {
                ("shell.cmd", _) | (_, ManagedShell::Cmd) => InterruptedShell::Cmd,
                _ => InterruptedShell::PowerShell,
            };
            let working_dir = (!cmd.working_directory.is_empty()).then_some(cmd.working_directory);
            (shell, cmd.script, working_dir)
        } else {
            let script = db
                .query_row(
                    "SELECT json_extract(payload,'$.call.input.arguments.script') FROM tool_calls WHERE id=?1",
                    [call.to_string()],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .flatten()
                .unwrap_or_default();
            let shell = if kind == "shell.cmd" {
                InterruptedShell::Cmd
            } else {
                InterruptedShell::PowerShell
            };
            (shell, script, None)
        };
        commands.push(ObservedCommand {
            operation: id,
            call,
            shell,
            script,
            pid,
            started,
            working_dir,
        });
    }
    Ok(commands)
}

pub fn active_review(
    commands: &[ObservedCommand],
    live_ops: &[operations::LiveOperation],
    observe: impl Fn(u32, UtcTimestamp) -> (InterruptedProcessState, Option<String>),
) -> Option<AgentInterruptionReview> {
    if commands.is_empty() && live_ops.is_empty() {
        return None;
    }
    let commands = commands
        .iter()
        .map(|cmd| {
            let (process_state, process_name) = observe(cmd.pid, cmd.started);
            AgentInterruptedCommand {
                tool_call_id: cmd.call,
                shell: cmd.shell,
                script: cmd.script.clone(),
                process_id: cmd.pid,
                process_state,
                operation_id: Some(cmd.operation),
                started_at: Some(cmd.started),
                working_dir: cmd.working_dir.clone(),
                process_name,
            }
        })
        .collect();
    let active_operations = live_ops
        .iter()
        .map(|op| AgentLiveOperation {
            operation_id: op.operation,
            tool_call_id: op.call,
            kind: op.kind.clone(),
            state: op.state.clone(),
            summary: op.summary.clone(),
            started_at: op.started_at,
        })
        .collect();
    Some(AgentInterruptionReview { revision: None, commands, active_operations })
}

fn foreground(db: &Connection, owner: &str) -> StoreResult<Option<(u32, UtcTimestamp)>> {
    // Only shell.started followed by Core's lost-runtime marker qualifies.
    // Never treat a background tree, a late exit, or a partial journal as stopped.
    let mut query = db.prepare(
        "SELECT kind,payload FROM events WHERE owner=?1 AND kind IN
         ('shell.started','shell.runtime_lost','shell.background','shell.late_observation',
          'shell.runtime_stopped') ORDER BY sequence LIMIT 3",
    )?;
    let mut rows = query.query([owner])?;
    let Some(start) = rows.next()? else { return Ok(None) };
    if start.get::<_, String>(0)? != "shell.started" {
        return Ok(None);
    }
    let payload: Value = record::decode(&start.get::<_, String>(1)?)?;
    let Some(pid) =
        payload["process_id"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0)
    else {
        return Ok(None);
    };
    let Some(lost) = rows.next()? else { return Ok(None) };
    let cause: Value = record::decode(&lost.get::<_, String>(1)?)?;
    if lost.get::<_, String>(0)? != "shell.runtime_lost"
        || cause["reason"] != "core_restarted"
        || cause["replayed"] != false
        || rows.next()?.is_some()
    {
        return Ok(None);
    }
    Ok(Some((pid, serde_json::from_value(payload["at"].clone())?)))
}

impl Interruption {
    fn digest(&self, through: TurnTaskId, files: &str) -> StoreResult<ContentHash> {
        Ok(ContentHash::blake3(&serde_json::to_vec(&(
            "skip-interrupted-v1",
            self,
            through,
            files,
        ))?))
    }

    pub fn view(
        &self,
        through: TurnTaskId,
        files: &str,
        observe: impl Fn(u32, UtcTimestamp) -> (InterruptedProcessState, Option<String>),
    ) -> StoreResult<AgentInterruptionReview> {
        let commands: Vec<_> = self
            .commands
            .iter()
            .map(|cmd| {
                let (process_state, process_name) = observe(cmd.pid, cmd.started);
                AgentInterruptedCommand {
                    tool_call_id: cmd.call,
                    shell: cmd.shell,
                    script: cmd.script.clone(),
                    process_id: cmd.pid,
                    process_state,
                    operation_id: Some(cmd.operation),
                    started_at: Some(cmd.started),
                    working_dir: cmd.working_dir.clone(),
                    process_name,
                }
            })
            .collect();
        let ended = commands.iter().all(|row| row.process_state == InterruptedProcessState::Ended);
        let revision = ended.then(|| self.digest(through, files)).transpose()?;
        Ok(AgentInterruptionReview { revision, commands, active_operations: Vec::new() })
    }
}

pub struct ReviewedInterruption {
    revision: ContentHash,
    files: String,
}

impl ReviewedInterruption {
    /// Called with a fresh Core preview, never a renderer-supplied file list or process state.
    pub fn checked(
        ack: ContentHash,
        preview: &AgentChangePreview,
        through: TurnTaskId,
    ) -> StoreResult<Self> {
        let current = preview
            .review
            .as_ref()
            .filter(|r| r.confirmed_through == through)
            .and_then(|r| r.interruption.as_ref())
            .and_then(|r| r.revision.as_ref());
        if current != Some(&ack) {
            return Err(Error::Invalid("agent.continue_review_changed"));
        }
        Ok(Self { revision: ack, files: preview.revision.clone() })
    }
}

#[derive(Serialize, Deserialize)]
pub(super) struct Decision {
    point: ResumePoint,
    through: TurnTaskId,
    revision: ContentHash,
    commands: Vec<Skipped>,
}

#[derive(Serialize, Deserialize)]
struct Skipped {
    operation: SecurityOperationId,
    call: ToolCallId,
    receipt: ArtifactId,
    script_hash: ContentHash,
}

fn script_hash(script: &str) -> ContentHash {
    ContentHash::blake3(script.trim().replace("\r\n", "\n").as_bytes())
}

pub(super) fn validate(
    current: Option<&Interruption>,
    reviewed: Option<&ReviewedInterruption>,
    through: TurnTaskId,
) -> StoreResult<Option<Decision>> {
    let Some(reviewed) = reviewed else {
        if current.is_some() {
            return Err(Error::Invalid("agent.continue_review_required"));
        }
        return Ok(None);
    };
    let current = current.ok_or(Error::Invalid("agent.continue_review_changed"))?;
    if current.digest(through, &reviewed.files)? != reviewed.revision {
        return Err(Error::Invalid("agent.continue_review_changed"));
    }
    Ok(Some(Decision {
        point: current.point,
        through,
        revision: reviewed.revision.clone(),
        commands: current
            .commands
            .iter()
            .map(|cmd| Skipped {
                operation: cmd.operation,
                call: cmd.call,
                receipt: cmd.receipt,
                script_hash: script_hash(&cmd.script),
            })
            .collect(),
    }))
}

fn skipped(db: &Connection, mut turn: TurnTaskId) -> StoreResult<Vec<Skipped>> {
    let mut commands = Vec::new();
    let mut seen = std::collections::BTreeSet::new();
    while let Some(previous) = super::previous(db, turn)? {
        if !seen.insert(turn) || seen.len() > 256 {
            return Err(Error::Conflict);
        }
        if let Some(decision) =
            facts::latest::<Decision>(db, &turn.to_string(), "agent.interruption_reviewed")?
        {
            if decision.point != previous {
                return Err(Error::Conflict);
            }
            commands.extend(decision.commands);
        }
        turn = previous.turn_task_id;
    }
    Ok(commands)
}

/// Both tool planning and dispatch call this. Resource limits, purpose and
/// line-ending changes do not turn the skipped script into a new command.
pub(in crate::agent) fn blocks_command(
    db: &Connection,
    turn: TurnTaskId,
    args: &Value,
) -> StoreResult<bool> {
    let Some(script) = args["script"].as_str() else { return Ok(false) };
    let commands = skipped(db, turn)?;
    if commands.is_empty() {
        return Ok(false);
    }
    let digest = script_hash(script);
    Ok(commands.iter().any(|cmd| cmd.script_hash == digest))
}

pub(super) fn describe(
    db: &Connection,
    current: TurnTaskId,
    progress: &mut Value,
) -> StoreResult<()> {
    let skipped = skipped(db, current)?;
    if !skipped.is_empty() {
        progress["skip_reviewed_commands"] = json!({
            "calls":skipped.iter().map(|cmd|cmd.call).collect::<Vec<_>>(),
            "instruction":"The user chose to keep current files and skip these interrupted commands. Their effects and exit status are still unknown. Do not repeat them or equivalent effects. Read the current files first. Verify independently with read-only checks, continue other unfinished work, and ask the user if an external effect cannot be verified."
        });
    }
    Ok(())
}

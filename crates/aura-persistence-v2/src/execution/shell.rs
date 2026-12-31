//! Append-only Shell observations reuse the operation journal and Artifact
//! store. Query authority comes from the original batch's session, not a path.
use aura_domain_common::*;
use aura_execution_contract::*;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, artifact, event};
use aura_windows_user_contract::*;
use rusqlite::{Connection, OptionalExtension, Transaction};
use serde_json::{Value, json};

pub fn append(
    tx: &Transaction<'_>,
    request: &DispatchRequest,
    kind: &str,
    payload: &Value,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let attempt =
        super::load(tx, request.operation.operation_id, request.binding.attempt.ordinal.get())?;
    if attempt.binding != request.binding
        || !matches!(
            request.operation.content.action_kind.as_str(),
            "shell.powershell" | "shell.cmd"
        )
    {
        return Err(Error::Conflict);
    }
    event::append(
        tx,
        &event::EventDraft {
            id: EventId::new(),
            owner: &request.operation.operation_id.to_string(),
            kind,
            version: 2,
            payload,
            at,
        },
        "execution",
    )?;
    Ok(())
}

pub fn operation_for_call(
    db: &Connection,
    session: SessionId,
    call: ToolCallId,
) -> StoreResult<Option<SecuredOperation>> {
    let (batch, operation): (String, Option<String>) = db.query_row(
        "SELECT batch_id,operation_id FROM tool_calls WHERE id=?1",
        [call.to_string()],
        |r| Ok((r.get(0)?, r.get(1)?)),
    )?;
    let batch = crate::tool::execution::batch(db, batch.parse().map_err(|_| Error::Conflict)?)?;
    if batch.batch.invocation_identity.session_id != session {
        return Err(Error::Conflict);
    }
    let Some(operation) = operation else {
        return Ok(None);
    };
    let bytes: String =
        db.query_row("SELECT payload FROM operations WHERE id=?1", [operation], |r| r.get(0))?;
    let operation: SecuredOperation = serde_json::from_str(&bytes)?;
    if !matches!(operation.content.action_kind.as_str(), "shell.powershell" | "shell.cmd") {
        return Err(Error::Conflict);
    }
    Ok(Some(operation))
}

/// What shell.query and shell.stop say about an id that names no Shell call of the session.
pub const NOT_A_SHELL_CALL: &str = "shell.tool_call_id: no shell.powershell or shell.cmd call in this session has this tool_call_id. Pass the tool_call_id field of that call's result (tcl_...), not the provider's call id, a tool name or an artifact id";

/// A missing call, another session's call and another tool's call are all the same wrong id.
fn not_a_shell_call(error: Error) -> Error {
    match error {
        Error::Sqlite(rusqlite::Error::QueryReturnedNoRows) | Error::Conflict => {
            Error::Invalid(NOT_A_SHELL_CALL)
        }
        other => other,
    }
}

/// What follows [`NOT_A_SHELL_CALL`] for the model: the ids it may have meant, so a wrong id is
/// corrected without searching the conversation for them.
pub fn wrong_id_hint(db: &Connection, session: SessionId) -> StoreResult<String> {
    let calls = latest_calls(db, session, 5)?;
    if calls.is_empty() {
        return Ok(" This session has run no shell.powershell or shell.cmd call yet.".into());
    }
    let ids = calls.iter().map(ToString::to_string).collect::<Vec<_>>();
    Ok(format!(
        " The latest shell.powershell and shell.cmd calls of this session, newest first: {}.",
        ids.join(", ")
    ))
}

/// Newest first. A session's batches follow one another, so their ids give the order, and a
/// batch's calls are in ordinal order; call ids alone do not, as ids made in the same millisecond
/// are in no particular order.
fn latest_calls(db: &Connection, session: SessionId, limit: u32) -> StoreResult<Vec<ToolCallId>> {
    let mut statement = db.prepare(
        "SELECT c.id FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id \
         JOIN operations o ON o.id=c.operation_id WHERE b.session_id=?1 \
         AND json_extract(o.payload,'$.content.action_kind') IN ('shell.powershell','shell.cmd') \
         ORDER BY b.id DESC, c.ordinal DESC LIMIT ?2",
    )?;
    let ids = statement
        .query_map(rusqlite::params![session.to_string(), limit], |row| row.get::<_, String>(0))?
        .collect::<Result<Vec<_>, _>>()?;
    ids.into_iter().map(|id| id.parse().map_err(|_| Error::Conflict)).collect()
}

pub fn query(
    db: &Connection,
    session: SessionId,
    input: &ShellQueryInput,
) -> StoreResult<ShellExecutionView> {
    if input.max_bytes == 0 || input.max_bytes > 65536 {
        return Err(Error::Invalid("shell.query.max_bytes: max_bytes is 1 to 65536"));
    }
    let operation =
        operation_for_call(db, session, input.tool_call_id).map_err(not_a_shell_call)?;
    let call = crate::tool::execution::call(db, input.tool_call_id)?;
    let reference = call.call.definition_ref.as_ref().ok_or(Error::Conflict)?;
    let original = || -> StoreResult<ShellExecuteInput> {
        let aura_tool_contract::NormalizedToolCallInputStateV1::Ready { arguments, .. } =
            &call.call.input
        else {
            return Err(Error::Invalid("invalid original shell input"));
        };
        Ok(serde_json::from_value(arguments.clone())?)
    };
    let (original_input, command): (_, ManagedShellCommand) = if let Some(operation) = &operation {
        (original()?, serde_json::from_value(operation.content.action.clone())?)
    } else {
        let registry =
            crate::tool::registry(db, reference.registry_snapshot_ref.tool_registry_snapshot_id)?
                .ok_or(Error::Conflict)?;
        let entry = registry
            .catalog_entries
            .iter()
            .find(|v| v.tool_id == reference.tool_id && v.tool_version == reference.tool_version)
            .ok_or(Error::Conflict)?;
        let shell = match entry.canonical_name.as_str() {
            "shell.powershell" => ManagedShell::PowerShell,
            "shell.cmd" => ManagedShell::Cmd,
            _ => return Err(Error::Invalid(NOT_A_SHELL_CALL)),
        };
        if call.result.as_ref().is_some_and(|r| {
            matches!(
                r.outcome,
                aura_tool_contract::ToolResultOutcomeV1::NotExecuted {
                    reason: aura_tool_contract::ToolNotExecutedReasonV1::SchemaValidationFailed,
                    ..
                }
            )
        }) {
            return Err(Error::Invalid(
                "shell.tool_call_id: the Shell arguments were rejected before execution. No process or output exists for this call.",
            ));
        }
        let input = original()?;
        let command = input.command(shell).map_err(|_| Error::Invalid("original shell input"))?;
        (input, command)
    };
    let mut view = ShellExecutionView {
        tool_call_id: input.tool_call_id,
        original_input,
        command,
        submitted_script: None,
        environment_version: SHELL_ENVIRONMENT_VERSION.into(),
        shell_image: None,
        state: ShellCallState::Waiting,
        process_id: None,
        started_at: None,
        finished_at: None,
        exit_code: None,
        stop_reason: None,
        diagnostic: None,
        filtered_environment_names: vec![],
        background: None,
        stdout: vec![],
        stderr: vec![],
        stdout_total: 0,
        stderr_total: 0,
        stdout_next: None,
        stderr_next: None,
        output_truncated: false,
    };
    if let Some(result) = &call.result {
        use aura_tool_contract::ToolResultOutcomeV1 as O;
        view.state = match &result.outcome {
            O::Cancelled { .. }
            | O::NotExecuted {
                reason: aura_tool_contract::ToolNotExecutedReasonV1::CancelledBeforeDispatch,
                ..
            } => ShellCallState::Interrupted,
            O::Indeterminate { .. } => ShellCallState::Indeterminate,
            O::Failed { .. } => ShellCallState::Failed,
            _ => ShellCallState::Completed,
        };
        view.finished_at = Some(result.completed_at);
        if let O::NotExecuted { reason, .. } = &result.outcome {
            view.diagnostic = Some(
                crate::tool::activity::failure_sentence("shell.powershell", result)
                    .unwrap_or_else(|| crate::tool::activity::not_run_line(*reason).to_owned()),
            );
        }
    }
    let Some(operation) = operation else {
        return Ok(view);
    };
    let mut has_direct_snapshot = false;
    if call.attempt_id.is_some() {
        let attempt = super::load(db, operation.operation_id, 1)?;
        if let AttemptState::Terminal { result } = attempt.state {
            let receipt: Value = serde_json::from_slice(&artifact::read(
                db,
                result.receipt.evidence_ref,
                &operation.operation_id.to_string(),
            )?)?;
            view.state = match result.outcome {
                ExecutionOutcome::Succeeded => ShellCallState::Completed,
                ExecutionOutcome::Failed => ShellCallState::Failed,
                ExecutionOutcome::Cancelled | ExecutionOutcome::TimedOut => {
                    ShellCallState::Interrupted
                }
                ExecutionOutcome::Unknown => ShellCallState::Indeterminate,
            };
            view.finished_at = Some(result.completed_at);
            if !receipt["not_started"].is_null() {
                view.diagnostic = Some(not_started_line(&receipt["not_started"]));
            }
            if !receipt["observation"].is_null() {
                has_direct_snapshot = true;
                let observed: RunnerObservation =
                    serde_json::from_value(receipt["observation"].clone())?;
                view.process_id = Some(observed.process_id);
                view.started_at = Some(observed.started_at);
                view.finished_at = Some(observed.finished_at);
                view.exit_code = observed.exit_code;
                view.stop_reason = Some(observed.stop_reason);
                view.shell_image = Some(observed.shell_image);
                view.submitted_script =
                    (!observed.submitted_script.is_empty()).then_some(observed.submitted_script);
                view.background =
                    (!observed.process_tree_stopped).then_some(BackgroundState::Running);
                view.stdout = observed.stdout;
                view.stderr = observed.stderr;
                view.output_truncated = observed.output_truncated;
            }
        }
    }
    let mut query = db.prepare(
        "SELECT kind,payload FROM events WHERE owner=?1 AND kind LIKE 'shell.%' ORDER BY rowid",
    )?;
    for row in query.query_map([operation.operation_id.to_string()], |r| {
        Ok((r.get::<_, String>(0)?, r.get::<_, String>(1)?))
    })? {
        let (kind, text) = row?;
        let payload: Value = serde_json::from_str(&text)?;
        match kind.as_str() {
            "shell.progress" => {
                let update: RunnerProgress = serde_json::from_value(payload)?;
                if view.submitted_script.is_none() {
                    view.submitted_script = update.submitted_script;
                }
                // Terminal snapshots contain these bytes. On transport loss,
                // retain only received deltas and do not invent an exit status.
                if !has_direct_snapshot {
                    view.stdout.extend(update.stdout);
                    view.stderr.extend(update.stderr);
                    view.output_truncated |= update.output_truncated;
                }
            }
            "shell.diagnostic" => {
                view.diagnostic = payload["reason"].as_str().map(runner_line);
            }
            "shell.environment_filtered" => {
                view.filtered_environment_names = serde_json::from_value(payload["names"].clone())?;
            }
            "shell.started" => {
                if view.state == ShellCallState::Waiting {
                    view.state = ShellCallState::Running;
                }
                if view.process_id.is_none() {
                    view.process_id =
                        payload["process_id"].as_u64().and_then(|v| u32::try_from(v).ok());
                }
                if view.started_at.is_none() {
                    view.started_at = Some(serde_json::from_value(payload["at"].clone())?);
                }
            }
            "shell.background" => {
                let update: RunnerBackgroundUpdate = serde_json::from_value(payload)?;
                view.background = Some(update.state);
                view.stdout.extend(update.stdout);
                view.stderr.extend(update.stderr);
                view.output_truncated |= update.output_truncated;
            }
            "shell.late_observation" => {
                // Preserve the original indeterminate terminal record; expose recovered facts separately.
                if view.exit_code.is_none() && !payload["observation"].is_null() {
                    let observed: RunnerObservation =
                        serde_json::from_value(payload["observation"].clone())?;
                    view.process_id = Some(observed.process_id);
                    view.started_at = Some(observed.started_at);
                    view.exit_code = observed.exit_code;
                    view.stop_reason = Some(observed.stop_reason);
                    view.shell_image = Some(observed.shell_image);
                    view.submitted_script = Some(observed.submitted_script);
                    view.stdout = observed.stdout;
                    view.stderr = observed.stderr;
                    view.output_truncated |= observed.output_truncated;
                    view.diagnostic = Some(LATE_FACTS.into());
                }
            }
            "shell.runtime_stopped"
                if matches!(
                    view.background,
                    Some(BackgroundState::Running | BackgroundState::Unknown)
                ) =>
            {
                view.background = Some(if payload["stopped"] == true {
                    BackgroundState::Interrupted
                } else {
                    BackgroundState::Unknown
                });
            }
            "shell.runtime_lost" if view.background == Some(BackgroundState::Running) => {
                view.background = Some(BackgroundState::Unknown);
            }
            _ => {}
        }
    }
    view.stdout_total = view.stdout.len() as u64;
    view.stderr_total = view.stderr.len() as u64;
    (view.stdout, view.stdout_next) = page(view.stdout, input.stdout_offset, input.max_bytes)?;
    (view.stderr, view.stderr_next) = page(view.stderr, input.stderr_offset, input.max_bytes)?;
    Ok(view)
}

pub fn request_stop(
    tx: &Transaction<'_>,
    session: SessionId,
    call: ToolCallId,
    at: UtcTimestamp,
) -> StoreResult<Option<SecurityOperationId>> {
    // Query validates the exact original Shell and session, including queued calls.
    query(
        tx,
        session,
        &ShellQueryInput { tool_call_id: call, stdout_offset: 0, stderr_offset: 0, max_bytes: 1 },
    )?;
    let operation = operation_for_call(tx, session, call)?;
    if let Some(operation) = operation {
        super::request_cancel(
            tx,
            &AttemptRef {
                operation_id: operation.operation_id,
                ordinal: std::num::NonZeroU32::MIN,
            },
            at,
        )?;
        Ok(Some(operation.operation_id))
    } else {
        let batch: String =
            tx.query_row("SELECT batch_id FROM tool_calls WHERE id=?1", [call.to_string()], |r| {
                r.get(0)
            })?;
        crate::tool::result::not_executed_with_notice(
            tx,
            batch.parse().map_err(|_| Error::Conflict)?,
            call,
            aura_tool_contract::ToolNotExecutedReasonV1::CancelledBeforeDispatch,
            Some(
                "shell.stopped_before_start: This command was stopped while it was still waiting to start. Nothing ran and nothing was changed. Run it again if it is still needed.",
            ),
            at,
        )?;
        Ok(None)
    }
}

/// A new Core cannot assert that old background children are still running.
/// The original direct result stays immutable; actual Job reconciliation is separate.
pub fn runtime_restarted(tx: &Transaction<'_>, at: UtcTimestamp) -> StoreResult<()> {
    let mut q =
        tx.prepare("SELECT id FROM operations WHERE kind IN ('shell.powershell','shell.cmd')")?;
    let ids = q.query_map([], |r| r.get::<_, String>(0))?.collect::<Result<Vec<_>, _>>()?;
    for id in ids {
        let running: bool = tx.query_row("SELECT COALESCE((SELECT CASE WHEN kind='shell.background' THEN json_extract(payload,'$.state')='running' WHEN kind='shell.runtime_stopped' OR kind='shell.runtime_lost' THEN 0 ELSE 1 END FROM events WHERE owner=?1 AND kind IN ('shell.started','shell.background','shell.runtime_stopped','shell.runtime_lost') ORDER BY rowid DESC LIMIT 1),0)", [&id], |r|r.get(0))?;
        if running {
            event::append(
                tx,
                &event::EventDraft {
                    id: EventId::new(),
                    owner: &id,
                    kind: "shell.runtime_lost",
                    version: 2,
                    payload: &json!({"reason":"core_restarted","replayed":false}),
                    at,
                },
                "execution",
            )?;
        }
    }
    Ok(())
}

fn page(bytes: Vec<u8>, offset: u64, limit: u32) -> StoreResult<(Vec<u8>, Option<u64>)> {
    let start = usize::try_from(offset).map_err(|_| Error::Invalid("shell offset"))?;
    if start > bytes.len() {
        return Err(Error::Invalid("shell offset"));
    }
    let end = start.saturating_add(limit as usize).min(bytes.len());
    Ok((bytes[start..end].to_vec(), (end < bytes.len()).then_some(end as u64)))
}

/// Latest recorded `shell.started` PID and timestamp for an operation, used when stopping
/// an orphan process that survived a previous Core restart.
pub fn recorded_orphan_process(
    db: &Connection,
    operation: SecurityOperationId,
) -> StoreResult<Option<(u32, UtcTimestamp)>> {
    let payload_raw: Option<String> = db
        .query_row(
            "SELECT payload FROM events WHERE owner=?1 AND kind='shell.started' ORDER BY sequence DESC LIMIT 1",
            [operation.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    let Some(raw) = payload_raw else { return Ok(None) };
    let payload: Value = serde_json::from_str(&raw)?;
    let Some(pid) =
        payload["process_id"].as_u64().and_then(|n| u32::try_from(n).ok()).filter(|n| *n > 0)
    else {
        return Ok(None);
    };
    let Ok(started) = serde_json::from_value::<UtcTimestamp>(payload["at"].clone()) else {
        return Ok(None);
    };
    Ok(Some((pid, started)))
}

/// Records that the user confirmed stopping a surviving orphan shell process after restart.
pub fn record_orphan_stopped(
    tx: &Transaction<'_>,
    operation: SecurityOperationId,
    at: UtcTimestamp,
) -> StoreResult<()> {
    event::append(
        tx,
        &event::EventDraft {
            id: EventId::new(),
            owner: &operation.to_string(),
            kind: "shell.runtime_stopped",
            version: 2,
            payload: &json!({"stopped": true, "reason": "user_stopped_after_restart"}),
            at,
        },
        "execution",
    )?;
    Ok(())
}

/// Returns whether a shell call is confirmed stopped, including post-restart orphan shells
/// stopped by identity-verified process termination.
pub fn is_stopped(db: &Connection, session: SessionId, call: ToolCallId) -> StoreResult<bool> {
    let view = query(
        db,
        session,
        &ShellQueryInput { tool_call_id: call, stdout_offset: 0, stderr_offset: 0, max_bytes: 1 },
    )?;
    if matches!(view.background, Some(BackgroundState::Interrupted | BackgroundState::Exited)) {
        return Ok(true);
    }
    let Some(op) = operation_for_call(db, session, call)? else { return Ok(false) };
    let stopped: Option<bool> = db
        .query_row(
            "SELECT json_extract(payload,'$.stopped')=1 FROM events WHERE owner=?1 AND kind='shell.runtime_stopped' ORDER BY sequence DESC LIMIT 1",
            [op.operation_id.to_string()],
            |r| r.get(0),
        )
        .optional()?;
    Ok(stopped == Some(true))
}

/// A lost actual execution observation becomes a terminal indeterminate call,
/// never a hidden retry or an indefinitely running history entry.
pub fn lost(
    tx: &Transaction<'_>,
    operation: SecurityOperationId,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let attempt = super::load(tx, operation, 1)?;
    if matches!(attempt.state, AttemptState::Terminal { .. }) {
        return Ok(());
    }
    let not_dispatched = attempt.dispatched_at.is_none();
    let id = ArtifactId::new();
    artifact::put(
        tx,
        id,
        &operation.to_string(),
        "application/vnd.aura.command-evidence+json",
        &serde_json::to_vec(&json!({
            "schema":"windows-user-execution-evidence-v2","observation":null,"missing":["direct_exit_status"],"replayed":false
        }))?,
        at,
    )?;
    super::complete(
        tx,
        operation,
        1,
        &ExecutionResult {
            outcome: if not_dispatched {
                ExecutionOutcome::Failed
            } else {
                ExecutionOutcome::Unknown
            },
            side_effect: if not_dispatched {
                SideEffectStateV1::NoEffect
            } else {
                SideEffectStateV1::Unknown
            },
            receipt: ExecutionReceipt {
                attempt: attempt.binding.attempt,
                evidence_ref: id,
                postcondition_fingerprint: None,
                rollback: if not_dispatched {
                    RollbackEvidence::NotApplicable
                } else {
                    RollbackEvidence::Unavailable
                },
            },
            termination: if not_dispatched {
                TerminationEvidence::Confirmed { evidence_ref: id }
            } else {
                TerminationEvidence::Unknown
            },
            completed_at: at,
            warnings: if not_dispatched { vec!["execution.not_dispatched".into()] } else { vec![] },
        },
    )
}

/// What a person reads when Aura found a command's result again after a restart.
const LATE_FACTS: &str = "Aura 重启后找回了这次命令的结果；原来的“结果未知”记录保留，没有重做。";

/// Why a command did not start, in words.
fn not_started_line(reason: &Value) -> String {
    match reason.as_str() {
        Some("cancelled") => "命令没有启动：任务已停止，什么都没有运行。".into(),
        _ => "命令没有启动（Aura 的命令运行环境出错），什么都没有运行；可以让模型重试，仍不行请重启 Aura。"
            .into(),
    }
}

/// A problem the command runner reported: its own sentence, or the code it gave, which is the one
/// clue there is (no other record holds it).
fn runner_line(reason: &str) -> String {
    if reason.chars().any(|ch| ('\u{4e00}'..='\u{9fff}').contains(&ch)) {
        reason.to_owned()
    } else {
        format!("命令运行环境报告了一个问题（代码 {reason}）。")
    }
}

#[cfg(test)]
mod text_tests {
    use super::*;

    #[test]
    fn a_command_record_says_in_words_why_it_did_not_start_or_what_was_found_later() {
        assert_eq!(
            not_started_line(&serde_json::json!("cancelled")),
            "命令没有启动：任务已停止，什么都没有运行。"
        );
        assert!(
            not_started_line(&serde_json::json!("runner.spawn_failed"))
                .starts_with("命令没有启动（")
        );
        assert_eq!(
            runner_line("runner.output_capped"),
            "命令运行环境报告了一个问题（代码 runner.output_capped）。"
        );
        assert_eq!(runner_line("输出太多，已截断"), "输出太多，已截断");
        assert!(!LATE_FACTS.is_ascii());
    }
}

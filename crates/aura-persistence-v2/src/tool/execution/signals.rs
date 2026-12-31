//! Bounded command and failure term extraction from recent tool calls.
use super::CallExecution;
use aura_domain_common::{AgentRunId, SessionId, ToolCallId};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, record};
use aura_tool_contract::{
    ModelVisibleToolResultEnvelopeV1, ModelVisibleToolResultOutcomeV1,
    ModelVisibleToolSuccessPayloadV1, NormalizedToolCallInputStateV1, ToolResultOutcomeV1,
};
use rusqlite::{Connection, OptionalExtension, params};
use serde_json::Value;
use std::collections::BTreeSet;

const MAX_RECENT_CALLS: usize = 8;
const MAX_COMMAND_TERMS: usize = 12;
const MAX_FAILURE_TERMS: usize = 3;
const MAX_FAILURE_SNIPPET_CHARS: usize = 180;
const MAX_DETAIL_COMMAND_CHARS: usize = 260;
const MAX_DETAIL_ERROR_CHARS: usize = 320;

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct CallCommandDetail {
    pub command: Option<String>,
    pub exit_code: Option<i64>,
    pub error_snippet: Option<String>,
}

/// Returns tool call IDs for a run in ascending execution order, capped at `limit`.
pub fn run_call_ids(
    connection: &Connection,
    session: SessionId,
    run: AgentRunId,
    limit: usize,
) -> StoreResult<Vec<ToolCallId>> {
    let mut statement = connection.prepare(
        "SELECT c.id FROM tool_calls c JOIN tool_batches b ON b.id=c.batch_id \
         WHERE b.session_id=?1 AND json_extract(b.payload,'$.batch.invocation_identity.agent_run_id')=?2 \
         ORDER BY c.rowid ASC LIMIT ?3",
    )?;
    statement
        .query_map(params![session.to_string(), run.to_string(), limit as i64], |row| {
            row.get::<_, String>(0)
        })?
        .map(|id| id?.parse::<ToolCallId>().map_err(|_| Error::Conflict))
        .collect()
}

/// Extracts bounded command text and nonzero-exit error output for a single call by primary key.
pub fn call_command_detail(
    connection: &Connection,
    call_id: ToolCallId,
    run: AgentRunId,
) -> StoreResult<Option<CallCommandDetail>> {
    let Some(raw): Option<String> = connection
        .query_row("SELECT payload FROM tool_calls WHERE id=?1", [call_id.to_string()], |row| {
            row.get(0)
        })
        .optional()?
    else {
        return Ok(None);
    };
    let Ok(exec) = record::decode::<CallExecution>(&raw) else {
        return Ok(None);
    };
    let mut command_text = String::new();
    let command = if let NormalizedToolCallInputStateV1::Ready { arguments, .. } = &exec.call.input
        && extract_command_text(arguments, &mut command_text)
    {
        let trimmed = sanitize_snippet(&command_text, MAX_DETAIL_COMMAND_CHARS);
        (!trimmed.is_empty()).then_some(trimmed)
    } else {
        None
    };
    let (exit_code, error_snippet) = exec
        .result
        .as_ref()
        .and_then(|r| r.model_visible_result_ref)
        .and_then(|art_id| {
            read_nonzero_shell_outcome(connection, art_id, &run.to_string(), MAX_DETAIL_ERROR_CHARS)
        })
        .unwrap_or((None, None));
    if command.is_none() && exit_code.is_none() && error_snippet.is_none() {
        return Ok(None);
    }
    Ok(Some(CallCommandDetail { command, exit_code, error_snippet }))
}

#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct RecentCallSignals {
    pub command_terms: Vec<String>,
    pub failure_terms: Vec<String>,
    pub has_command_or_failure: bool,
}

/// Inspects only the supplied recent calls (at most 8) by primary key.
pub fn recent_call_signals(
    connection: &Connection,
    calls: &[ToolCallId],
) -> StoreResult<RecentCallSignals> {
    if calls.is_empty() {
        return Ok(RecentCallSignals::default());
    }
    let slice = &calls[calls.len().saturating_sub(MAX_RECENT_CALLS)..];
    let mut call_stmt = connection.prepare(
        "SELECT c.payload, json_extract(b.payload, '$.batch.invocation_identity.agent_run_id')
         FROM tool_calls c
         JOIN tool_batches b ON b.id = c.batch_id
         WHERE c.id = ?1",
    )?;
    let mut signals = RecentCallSignals::default();
    let mut seen_cmd = BTreeSet::new();
    let mut seen_fail = BTreeSet::new();
    let mut failures_collected = 0usize;

    for call_id in slice.iter().rev() {
        let Some((raw, run_id)) = call_stmt
            .query_row([call_id.to_string()], |row| {
                Ok((row.get::<_, String>(0)?, row.get::<_, Option<String>>(1)?))
            })
            .optional()?
        else {
            continue;
        };
        let Ok(exec) = record::decode::<CallExecution>(&raw) else {
            continue;
        };
        let canonical_name =
            exec.call.definition_ref.as_ref().map(|d| d.tool_id.to_string()).unwrap_or_default();
        let mut command_text = String::new();
        let is_command =
            if let NormalizedToolCallInputStateV1::Ready { arguments, .. } = &exec.call.input {
                extract_command_text(arguments, &mut command_text)
            } else {
                false
            };
        let tool_looks_command = is_command
            || canonical_name.contains("shell")
            || canonical_name.contains("terminal")
            || canonical_name.contains("command")
            || canonical_name.contains("git")
            || canonical_name.contains("package");

        if tool_looks_command && !command_text.is_empty() {
            signals.has_command_or_failure = true;
            for token in extract_command_tokens(&command_text) {
                if signals.command_terms.len() >= MAX_COMMAND_TERMS {
                    break;
                }
                let key = token.to_ascii_lowercase();
                if seen_cmd.insert(key) {
                    signals.command_terms.push(token);
                }
            }
        }

        if failures_collected >= MAX_FAILURE_TERMS {
            continue;
        }
        let Some(result) = &exec.result else {
            continue;
        };
        match &result.outcome {
            ToolResultOutcomeV1::Failed { error }
            | ToolResultOutcomeV1::OperationRejected { error }
            | ToolResultOutcomeV1::Indeterminate { error, .. } => {
                signals.has_command_or_failure = true;
                push_failure_term(
                    &mut signals.failure_terms,
                    &mut seen_fail,
                    &error.code.to_string(),
                );
                let msg = sanitize_snippet(&error.message, MAX_FAILURE_SNIPPET_CHARS);
                if !msg.is_empty() {
                    push_failure_term(&mut signals.failure_terms, &mut seen_fail, &msg);
                }
                failures_collected += 1;
            }
            ToolResultOutcomeV1::NotExecuted { reason, error } => {
                signals.has_command_or_failure = true;
                let text = error
                    .as_ref()
                    .map(|e| {
                        format!(
                            "{} {}",
                            e.code,
                            sanitize_snippet(&e.message, MAX_FAILURE_SNIPPET_CHARS)
                        )
                    })
                    .unwrap_or_else(|| format!("{reason:?}"));
                push_failure_term(&mut signals.failure_terms, &mut seen_fail, &text);
                failures_collected += 1;
            }
            ToolResultOutcomeV1::Succeeded if tool_looks_command => {
                if let (Some(art_id), Some(owner)) =
                    (result.model_visible_result_ref, run_id.as_deref())
                    && let Some((exit_code, snippet)) = read_nonzero_shell_outcome(
                        connection,
                        art_id,
                        owner,
                        MAX_FAILURE_SNIPPET_CHARS,
                    )
                {
                    signals.has_command_or_failure = true;
                    let term =
                        snippet.unwrap_or_else(|| format!("exit_code={}", exit_code.unwrap_or(-1)));
                    push_failure_term(&mut signals.failure_terms, &mut seen_fail, &term);
                    failures_collected += 1;
                }
            }
            ToolResultOutcomeV1::Succeeded | ToolResultOutcomeV1::Cancelled { .. } => {}
        }
    }
    Ok(signals)
}

fn push_failure_term(out: &mut Vec<String>, seen: &mut BTreeSet<String>, raw: &str) {
    let trimmed = sanitize_snippet(raw, MAX_FAILURE_SNIPPET_CHARS);
    if trimmed.is_empty() {
        return;
    }
    let key = trimmed.to_ascii_lowercase();
    if seen.insert(key) {
        out.push(trimmed);
    }
}

fn extract_command_text(args: &Value, out: &mut String) -> bool {
    let Some(obj) = args.as_object() else {
        return false;
    };
    if obj.contains_key("tool")
        && let Some(inner) = obj.get("arguments").filter(|v| v.is_object())
    {
        return extract_command_text_inner(inner, out);
    }
    extract_command_text_inner(args, out)
}

fn extract_command_text_inner(args: &Value, out: &mut String) -> bool {
    let Some(obj) = args.as_object() else {
        return false;
    };
    for key in ["command", "cmd", "script", "command_line"] {
        if let Some(text) = obj.get(key).and_then(Value::as_str)
            && !text.trim().is_empty()
        {
            out.push_str(text);
            return true;
        }
    }
    if obj.contains_key("terminal_id")
        && let Some(text) = obj.get("input").and_then(Value::as_str)
        && !text.trim().is_empty()
    {
        out.push_str(text);
        return true;
    }
    if let Some(program) = obj.get("program").and_then(Value::as_str) {
        out.push_str(program);
        if let Some(list) = obj.get("args").and_then(Value::as_array) {
            for item in list.iter().filter_map(Value::as_str).take(6) {
                out.push(' ');
                out.push_str(item);
            }
        }
        return true;
    }
    false
}

fn extract_command_tokens(command: &str) -> Vec<String> {
    let mut out = Vec::new();
    for raw in
        command.split(|c: char| c.is_whitespace() || matches!(c, ';' | '|' | '&' | '"' | '\''))
    {
        let token = raw.trim().trim_matches(|c: char| matches!(c, '(' | ')' | ',' | ':'));
        if token.len() < 2 || token.len() > 64 || token.starts_with('-') {
            continue;
        }
        let lower = token.to_ascii_lowercase();
        if matches!(
            lower.as_str(),
            "set-location"
                | "cd"
                | "write-host"
                | "echo"
                | "cat"
                | "ls"
                | "dir"
                | "get-childitem"
                | "get-content"
                | "select-object"
                | "where-object"
                | "foreach-object"
                | "if"
                | "else"
                | "then"
                | "fi"
                | "exit"
                | "true"
                | "false"
        ) {
            continue;
        }
        if let Some(leaf) = token.rsplit(['/', '\\']).next()
            && !leaf.is_empty()
        {
            let leaf_lower = leaf.to_ascii_lowercase();
            let is_script_or_tool = matches!(
                leaf_lower.as_str(),
                "cargo"
                    | "xtask"
                    | "pnpm"
                    | "npm"
                    | "npx"
                    | "node"
                    | "python"
                    | "python3"
                    | "pytest"
                    | "ffmpeg"
                    | "ffprobe"
                    | "git"
                    | "docker"
                    | "rustc"
                    | "electron"
                    | "electron-builder"
                    | "vitest"
                    | "playwright"
                    | "pwsh"
                    | "powershell"
            ) || leaf_lower.ends_with(".py")
                || leaf_lower.ends_with(".ts")
                || leaf_lower.ends_with(".tsx")
                || leaf_lower.ends_with(".js")
                || leaf_lower.ends_with(".mjs")
                || leaf_lower.ends_with(".cjs")
                || leaf_lower.ends_with(".ps1")
                || leaf_lower.ends_with(".sh");
            if is_script_or_tool
                || (leaf.len() >= 3
                    && out.len() < 4
                    && !out.is_empty()
                    && leaf.bytes().all(|b| b.is_ascii_alphanumeric() || b == b'-' || b == b'_'))
            {
                out.push(leaf.to_owned());
            }
        }
        if out.len() >= MAX_COMMAND_TERMS {
            break;
        }
    }
    out
}

fn read_nonzero_shell_outcome(
    connection: &Connection,
    artifact_id: aura_domain_common::ArtifactId,
    owner: &str,
    limit: usize,
) -> Option<(Option<i64>, Option<String>)> {
    let bytes = aura_persistence_core::artifact::read(connection, artifact_id, owner).ok()?;
    let env: ModelVisibleToolResultEnvelopeV1 = serde_json::from_slice(&bytes).ok()?;
    let ModelVisibleToolResultOutcomeV1::Succeeded {
        payload: ModelVisibleToolSuccessPayloadV1::StructuredJson { value },
    } = env.outcome
    else {
        return None;
    };
    let exit_code = value.get("exit_code").and_then(Value::as_i64);
    if exit_code.is_none_or(|code| code == 0) {
        return None;
    }
    let pick =
        |key: &str| value.get(key).and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty());
    let text = pick("stderr")
        .or_else(|| pick("diagnostic"))
        .or_else(|| pick("stdout"))
        .or_else(|| pick("output"))
        .unwrap_or("");
    let snippet = sanitize_snippet(text, limit);
    let snippet = (!snippet.is_empty()).then_some(snippet);
    Some((exit_code, snippet))
}

fn sanitize_snippet(raw: &str, limit: usize) -> String {
    let collapsed = raw.split_whitespace().collect::<Vec<_>>().join(" ");
    let mut chars = collapsed.chars();
    let head: String = chars.by_ref().take(limit).collect();
    if head.is_empty() {
        String::new()
    } else if chars.next().is_some() {
        format!("{head}…")
    } else {
        head
    }
}

//! Model-organized `OtherAgent` memory import coordinator.
//! Processes one pending source file per `memory.import.advance` call using Track A tools
//! with field-level validation, draft locking, and up to 3 local correction retries per chunk.

mod chunker;
mod tools;

use std::{
    collections::HashMap,
    sync::{Arc, Mutex},
};

use aura_domain_common::{ArtifactId, CommandInvocationId, CorrelationId};
use aura_memory::{
    MemoryImportMode, MemoryImportSnapshot, MemoryImportTaskRequest, MemoryScope, MemoryService,
    ModelImportItemOutcome, NextModelImportItem, StagedImportDocument, Vault,
};
use aura_model_service::p05::{
    P05Services,
    memory_import::{MemoryImportChatMessage, MemoryImportModelError},
};
use aura_model_transport::ModelCancellationToken;
use aura_network_control::AuthenticatedConfigurationChannelIdentity;
use serde_json::json;

const SYSTEM_PROMPT: &str =
    include_str!("../../../../../resources/prompts/maintenance/memory-import.md");
const MAX_ATTEMPTS_PER_CHUNK: usize = 4;
const MAX_EXISTING_TITLES_IN_PROMPT: usize = 60;

#[derive(Default)]
pub struct MemoryImportCoordinator {
    in_flight: Mutex<HashMap<ArtifactId, ModelCancellationToken>>,
}

struct InFlightGuard<'a> {
    coordinator: &'a MemoryImportCoordinator,
    task_id: ArtifactId,
}

impl Drop for InFlightGuard<'_> {
    fn drop(&mut self) {
        if let Ok(mut map) = self.coordinator.in_flight.lock() {
            map.remove(&self.task_id);
        }
    }
}

impl MemoryImportCoordinator {
    pub fn cancel(&self, task_id: ArtifactId) {
        if let Ok(mut map) = self.in_flight.lock()
            && let Some(token) = map.remove(&task_id)
        {
            token.cancel();
        }
    }

    pub fn cancel_all(&self) {
        if let Ok(mut map) = self.in_flight.lock() {
            for (_, token) in map.drain() {
                token.cancel();
            }
        }
    }

    fn register(&self, task_id: ArtifactId) -> (ModelCancellationToken, InFlightGuard<'_>) {
        let token = ModelCancellationToken::default();
        if let Ok(mut map) = self.in_flight.lock()
            && let Some(previous) = map.insert(task_id, token.clone())
        {
            previous.cancel();
        }
        (token, InFlightGuard { coordinator: self, task_id })
    }

    /// Advances one pending source file when the task is in `OtherAgent` mode.
    /// Returns `Ok(None)` if the task is in `AuraNative` mode so the caller falls through to the
    /// synchronous native import path.
    #[allow(clippy::too_many_arguments)]
    pub async fn try_advance_other_agent(
        &self,
        p05: &P05Services,
        memory: &MemoryService,
        vault: &Arc<Vault>,
        channel: AuthenticatedConfigurationChannelIdentity,
        command_invocation_id: CommandInvocationId,
        correlation_id: CorrelationId,
        request: &MemoryImportTaskRequest,
    ) -> Result<Option<MemoryImportSnapshot>, aura_memory::MemoryError> {
        let mode = memory.peek_import_mode(vault, request.task_id)?;
        if mode != MemoryImportMode::OtherAgent {
            return Ok(None);
        }
        let item = memory.next_model_import_item(vault, request.task_id)?;
        let (index, filename, target_scope, content, existing_titles) = match item {
            NextModelImportItem::AlreadyDone(snapshot) => return Ok(Some(snapshot)),
            NextModelImportItem::Item {
                index,
                filename,
                target_scope,
                content,
                existing_titles,
                ..
            } => (index, filename, target_scope, content, existing_titles),
        };
        let (token, _guard) = self.register(request.task_id);
        let chunks =
            chunker::chunk_source_text(&content, chunker::MAX_CHUNK_BYTES, chunker::MAX_CHUNKS);
        if chunks.is_empty() {
            return memory
                .commit_model_import_item(
                    vault,
                    request.task_id,
                    index,
                    ModelImportItemOutcome::Skipped {
                        reason: "文件正文为空，已跳过。".to_owned()
                    },
                )
                .map(Some);
        }

        let scope_label = match target_scope {
            MemoryScope::Global => "global",
            MemoryScope::Project => "project",
        };
        let existing_preview =
            existing_titles.iter().take(MAX_EXISTING_TITLES_IN_PROMPT).cloned().collect::<Vec<_>>();
        let tool_specs = tools::tool_specs();
        let mut all_notes: Vec<StagedImportDocument> = Vec::new();
        let mut skip_reason: Option<String> = None;
        let total_chunks = chunks.len();

        let _ = correlation_id;
        for (chunk_idx, chunk_text) in chunks.into_iter().enumerate() {
            if token.is_cancelled() {
                return vault.import_status(None).map(Some);
            }
            let user_payload = json!({
                "filename": filename,
                "target_scope": scope_label,
                "chunk_index": chunk_idx + 1,
                "total_chunks": total_chunks,
                "existing_titles": existing_preview,
            });
            let mut messages = vec![MemoryImportChatMessage::User(format!(
                "Organize this source file into Aura memory notes.\nMetadata: {user_payload}\n<source_file>\n{chunk_text}\n</source_file>"
            ))];
            let mut chunk_notes: Vec<StagedImportDocument> = Vec::new();
            let mut chunk_skip: Option<String> = None;

            for _attempt in 0..MAX_ATTEMPTS_PER_CHUNK {
                if token.is_cancelled() {
                    return vault.import_status(None).map(Some);
                }
                let reply = match p05
                    .execute_memory_import_request(
                        channel,
                        command_invocation_id,
                        CorrelationId::new(),
                        SYSTEM_PROMPT,
                        &messages,
                        &tool_specs,
                        token.clone(),
                    )
                    .await
                {
                    Ok(reply) => reply,
                    Err(MemoryImportModelError::Cancelled) => {
                        return vault.import_status(None).map(Some);
                    }
                    Err(err) => {
                        return memory
                            .commit_model_import_item(
                                vault,
                                request.task_id,
                                index,
                                ModelImportItemOutcome::TransientError { message: err.to_string() },
                            )
                            .map(Some);
                    }
                };
                if reply.tool_calls.is_empty() {
                    if !chunk_notes.is_empty() || chunk_skip.is_some() {
                        break;
                    }
                    messages.push(MemoryImportChatMessage::User(
                        "Please call `stage_import_note` to save durable notes, or `skip_import_file` with a reason if nothing durable should be saved.".to_owned(),
                    ));
                    continue;
                }
                let mut results = Vec::with_capacity(reply.tool_calls.len());
                let mut had_error = false;
                for call in &reply.tool_calls {
                    let result_text = match call.name.as_str() {
                        tools::TOOL_STAGE_NOTE => {
                            match tools::validate_staged_note(&call.arguments) {
                                Ok(note) => {
                                    chunk_notes.push(note);
                                    "ok: draft accepted and locked; do not repeat this call."
                                        .to_owned()
                                }
                                Err(err) => {
                                    had_error = true;
                                    format!("error: {err}. Fix and resend ONLY this failed call.")
                                }
                            }
                        }
                        tools::TOOL_SKIP_FILE => match tools::validate_skip_file(&call.arguments) {
                            Ok(reason) => {
                                chunk_skip = Some(reason);
                                "ok: skip recorded.".to_owned()
                            }
                            Err(err) => {
                                had_error = true;
                                format!("error: {err}. Fix and resend ONLY this failed call.")
                            }
                        },
                        other => {
                            had_error = true;
                            format!(
                                "error: unknown tool '{other}'. Use only `stage_import_note` or `skip_import_file`."
                            )
                        }
                    };
                    results.push(MemoryImportChatMessage::ToolResult {
                        call_id: call.id.clone(),
                        name: call.name.clone(),
                        content: result_text,
                    });
                }
                if !had_error && (!chunk_notes.is_empty() || chunk_skip.is_some()) {
                    break;
                }
                messages.push(MemoryImportChatMessage::AssistantToolCalls {
                    text: (!reply.text.is_empty()).then_some(reply.text),
                    calls: reply.tool_calls,
                });
                messages.extend(results);
            }

            all_notes.extend(chunk_notes);
            if skip_reason.is_none() {
                skip_reason = chunk_skip;
            }
        }

        if token.is_cancelled() {
            return vault.import_status(None).map(Some);
        }
        let outcome = if !all_notes.is_empty() {
            ModelImportItemOutcome::Notes(all_notes)
        } else if let Some(reason) = skip_reason {
            ModelImportItemOutcome::Skipped { reason }
        } else {
            ModelImportItemOutcome::Skipped {
                reason: "模型多次尝试后仍未输出有效记忆结构，已跳过该文件。".to_owned(),
            }
        };
        memory.commit_model_import_item(vault, request.task_id, index, outcome).map(Some)
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn try_handle_route(
        &self,
        p05: Option<&P05Services>,
        memory: &MemoryService,
        workspace: Option<&aura_workspace::WorkspaceRuntime>,
        channel: AuthenticatedConfigurationChannelIdentity,
        command_invocation_id: Option<CommandInvocationId>,
        correlation_id: CorrelationId,
        method: &str,
        params: &serde_json::Value,
    ) -> Result<Option<serde_json::Value>, anyhow::Error> {
        match method {
            "memory.import.cancel" => {
                if let Some(id) =
                    params.get("task_id").and_then(|v| serde_json::from_value(v.clone()).ok())
                {
                    self.cancel(id);
                }
                Ok(None)
            }
            "memory.import.projects" => {
                let _: aura_agent_domain::EmptyToolInput = serde_json::from_value(params.clone())?;
                let projects = workspace
                    .map(aura_workspace::WorkspaceRuntime::canvas_workspaces)
                    .transpose()?
                    .unwrap_or_default()
                    .into_iter()
                    .filter(|project| project.online_root.is_some())
                    .map(|project| aura_memory::MemoryImportProject {
                        workspace_id: project.id,
                        name: project.name,
                    })
                    .collect();
                let default_model = p05.and_then(P05Services::default_model_import_status);
                Ok(Some(serde_json::to_value(aura_memory::MemoryImportProjects {
                    projects,
                    default_model,
                })?))
            }
            "memory.import.advance" => {
                if params.get("scan_after").is_some_and(|v| !v.is_null()) {
                    return Ok(None);
                }
                let request: MemoryImportTaskRequest = serde_json::from_value(params.clone())?;
                let vault = aura_core_broker::memory_management::resolve_vault(
                    memory,
                    workspace,
                    &request.vault,
                )?;
                let Some(p05) = p05 else {
                    if memory.peek_import_mode(&vault, request.task_id)?
                        == MemoryImportMode::OtherAgent
                    {
                        anyhow::bail!("模型服务暂不可用，请稍后重试。");
                    }
                    return Ok(None);
                };
                let command =
                    command_invocation_id.ok_or_else(|| anyhow::anyhow!("缺少操作标识。"))?;
                let snapshot = self
                    .try_advance_other_agent(
                        p05,
                        memory,
                        &vault,
                        channel,
                        command,
                        correlation_id,
                        &request,
                    )
                    .await?;
                snapshot.map(|s| serde_json::to_value(s).map_err(Into::into)).transpose()
            }
            _ => Ok(None),
        }
    }
}

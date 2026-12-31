//! Standalone default-model caller for Settings-initiated `OtherAgent` memory imports.
//! Runs over `ConfigurationTransport::execute` without creating synthetic Agent session/turn rows.

use std::sync::Arc;

use aura_domain_common::{
    CommandInvocationId, CorrelationId, ModelProfileId, Revision, UtcTimestamp,
};
use aura_memory_domain::MemoryImportDefaultModel;
use aura_model_config::{endpoint_fingerprint, resolve_api_url};
use aura_model_domain::{
    ChatInstructionRole, ChatOutputTokenField, ModelApiFormat, ModelEndpointConfig,
    ModelProfileConfig, TransportAttemptKind, TransportOperationContext,
};
use aura_model_transport::{ModelCancellationToken, build_memory_import_request_plan};
use aura_network_control::{
    AuthenticatedConfigurationChannelIdentity, ConfigurationOperationKind,
    ConfigurationRequestPurpose, UserConfigurationOperationIdentity,
};
use serde_json::{Map, Value, json};
use thiserror::Error;

use super::{
    P05Services,
    configuration_transport::{
        ConfigurationTransportExecuteRequest, ConfigurationTransportOutcome,
    },
};

const REQUEST_TIMEOUT_MS: u64 = 90_000;
const MAX_OUTPUT_TOKENS: u64 = 4_096;

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct MemoryImportToolSpec {
    pub name: &'static str,
    pub description: &'static str,
    pub parameters: Value,
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemoryImportToolCall {
    pub id: String,
    pub name: String,
    /// Parsed JSON arguments, or `Value::Null` when the model emitted malformed JSON.
    pub arguments: Value,
    pub raw_arguments: String,
}

#[derive(Clone, Debug, PartialEq)]
pub enum MemoryImportChatMessage {
    User(String),
    AssistantToolCalls { text: Option<String>, calls: Vec<MemoryImportToolCall> },
    ToolResult { call_id: String, name: String, content: String },
}

#[derive(Clone, Debug, PartialEq)]
pub struct MemoryImportModelReply {
    pub text: String,
    pub tool_calls: Vec<MemoryImportToolCall>,
    pub finish_reason: Option<String>,
}

#[derive(Debug, Error)]
pub enum MemoryImportModelError {
    #[error("{0}")]
    Unconfigured(String),
    #[error("{0}")]
    CredentialsMissing(String),
    #[error("{0}")]
    AuthFailed(String),
    #[error("{0}")]
    RateLimited(String),
    #[error("{0}")]
    Timeout(String),
    #[error("memory_import.cancelled: 导入已取消。")]
    Cancelled,
    #[error("{0}")]
    ProviderError(String),
    #[error("{0}")]
    NetworkError(String),
    #[error("{0}")]
    InvalidResponse(String),
}

struct ResolvedDefaultTarget {
    profile: ModelProfileConfig,
    endpoint: ModelEndpointConfig,
    endpoint_fingerprint: aura_domain_common::ContentHash,
    models_revision: Revision,
    request_url: String,
}

impl P05Services {
    pub fn default_model_import_status(&self) -> Option<MemoryImportDefaultModel> {
        let default = self.model_config.default_model_selection().ok()?;
        let profile_id = default.model_profile_id?;
        let Ok(snapshot) = self.model_config.snapshot() else {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name: "默认模型".to_owned(),
                available: false,
                unavailable_reason: Some("无法读取模型配置，请检查设置后重试。".to_owned()),
            });
        };
        let Some(profile) = snapshot.registry.models.get(&profile_id) else {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name: "默认模型".to_owned(),
                available: false,
                unavailable_reason: Some(
                    "默认模型已不存在，请在「模型」设置中重新选择。".to_owned(),
                ),
            });
        };
        let display_name = display_name_for(profile);
        if !profile.enabled {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name,
                available: false,
                unavailable_reason: Some(
                    "默认模型已被停用，请在「模型」设置中启用或更换。".to_owned(),
                ),
            });
        }
        let Some(endpoint) = snapshot.registry.endpoints.get(&profile.endpoint_id) else {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name,
                available: false,
                unavailable_reason: Some(
                    "默认模型的连接配置已缺失，请在「模型」设置中检查。".to_owned(),
                ),
            });
        };
        if resolve_api_url(&endpoint.base_url, endpoint.api_format).is_err() {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name,
                available: false,
                unavailable_reason: Some(
                    "默认模型的接口地址无效，请在「模型」设置中检查 Base URL。".to_owned(),
                ),
            });
        }
        if self.configuration_credential_preflight(endpoint).is_err() {
            return Some(MemoryImportDefaultModel {
                model_profile_id: profile_id,
                display_name,
                available: false,
                unavailable_reason: Some(
                    "默认模型的 API Key 未配置或暂不可用，请在「模型」设置中重新保存。".to_owned(),
                ),
            });
        }
        Some(MemoryImportDefaultModel {
            model_profile_id: profile_id,
            display_name,
            available: true,
            unavailable_reason: None,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub async fn execute_memory_import_request(
        &self,
        channel: AuthenticatedConfigurationChannelIdentity,
        command_invocation_id: CommandInvocationId,
        correlation_id: CorrelationId,
        system_prompt: &str,
        messages: &[MemoryImportChatMessage],
        tools: &[MemoryImportToolSpec],
        cancellation: ModelCancellationToken,
    ) -> Result<MemoryImportModelReply, MemoryImportModelError> {
        let target = self.resolve_default_target()?;
        let preflight =
            self.configuration_credential_preflight(&target.endpoint).map_err(|_| {
                MemoryImportModelError::CredentialsMissing(
                    "默认模型的 API Key 未配置或暂不可用，请在「模型」设置中重新保存。".to_owned(),
                )
            })?;
        let configured_field = target
            .profile
            .request_defaults
            .chat_output_token_field
            .or(target.endpoint.chat_output_token_field)
            .unwrap_or(ChatOutputTokenField::MaxCompletionTokens);
        let first = self
            .send_memory_import_once(
                channel,
                command_invocation_id,
                correlation_id,
                &target,
                preflight.credential_binding.clone(),
                system_prompt,
                messages,
                tools,
                configured_field,
                1,
                TransportAttemptKind::Initial,
                cancellation.clone(),
            )
            .await;
        match first {
            Err(RetryOrError::RetryMaxTokens) => {
                match self
                    .send_memory_import_once(
                        channel,
                        command_invocation_id,
                        correlation_id,
                        &target,
                        preflight.credential_binding,
                        system_prompt,
                        messages,
                        tools,
                        ChatOutputTokenField::MaxTokens,
                        2,
                        TransportAttemptKind::CompatibilityAdjustedRetry,
                        cancellation,
                    )
                    .await
                {
                    Ok(reply) => Ok(reply),
                    Err(RetryOrError::Final(err)) => Err(err),
                    Err(RetryOrError::RetryMaxTokens) => {
                        Err(MemoryImportModelError::ProviderError(
                            "模型服务拒绝了请求参数，请检查默认模型配置后重试。".to_owned(),
                        ))
                    }
                }
            }
            Ok(reply) => Ok(reply),
            Err(RetryOrError::Final(err)) => Err(err),
        }
    }

    fn resolve_default_target(&self) -> Result<ResolvedDefaultTarget, MemoryImportModelError> {
        let default = self.model_config.default_model_selection().map_err(|_| {
            MemoryImportModelError::Unconfigured("无法读取默认模型设置，请稍后重试。".to_owned())
        })?;
        let Some(profile_id) = default.model_profile_id else {
            return Err(MemoryImportModelError::Unconfigured(
                "尚未配置默认模型，请先在「模型」设置中选择默认模型。".to_owned(),
            ));
        };
        let snapshot = self.model_config.snapshot().map_err(|_| {
            MemoryImportModelError::Unconfigured("无法读取模型配置，请稍后重试。".to_owned())
        })?;
        let profile = snapshot.registry.models.get(&profile_id).cloned().ok_or_else(|| {
            MemoryImportModelError::Unconfigured(
                "默认模型已不存在，请在「模型」设置中重新选择。".to_owned(),
            )
        })?;
        if !profile.enabled {
            return Err(MemoryImportModelError::Unconfigured(
                "默认模型已被停用，请在「模型」设置中启用或更换。".to_owned(),
            ));
        }
        let endpoint =
            snapshot.registry.endpoints.get(&profile.endpoint_id).cloned().ok_or_else(|| {
                MemoryImportModelError::Unconfigured(
                    "默认模型的连接配置已缺失，请在「模型」设置中检查。".to_owned(),
                )
            })?;
        let request_url = resolve_api_url(&endpoint.base_url, endpoint.api_format)
            .map_err(|_| {
                MemoryImportModelError::Unconfigured(
                    "默认模型的接口地址无效，请在「模型」设置中检查 Base URL。".to_owned(),
                )
            })?
            .to_string();
        let endpoint_fingerprint = endpoint_fingerprint(&endpoint).map_err(|_| {
            MemoryImportModelError::Unconfigured("无法校验默认模型连接指纹，请重试。".to_owned())
        })?;
        Ok(ResolvedDefaultTarget {
            profile,
            endpoint,
            endpoint_fingerprint,
            models_revision: Revision::new(snapshot.revision),
            request_url,
        })
    }

    #[allow(clippy::too_many_arguments)]
    async fn send_memory_import_once(
        &self,
        channel: AuthenticatedConfigurationChannelIdentity,
        command_invocation_id: CommandInvocationId,
        correlation_id: CorrelationId,
        target: &ResolvedDefaultTarget,
        credential_binding: Option<aura_network_control::ConfigurationRequestCredentialBindingV1>,
        system_prompt: &str,
        messages: &[MemoryImportChatMessage],
        tools: &[MemoryImportToolSpec],
        output_token_field: ChatOutputTokenField,
        attempt_number: u32,
        attempt_kind: TransportAttemptKind,
        cancellation: ModelCancellationToken,
    ) -> Result<MemoryImportModelReply, RetryOrError> {
        let model_profile_id: ModelProfileId = target.profile.id;
        let operation_context =
            TransportOperationContext::MemoryImport { model_profile_id, correlation_id };
        let body = compile_request_body(
            &target.endpoint,
            &target.profile,
            system_prompt,
            messages,
            tools,
            output_token_field,
        )
        .map_err(RetryOrError::Final)?;
        let request_plan = build_memory_import_request_plan(
            &target.endpoint,
            &target.request_url,
            &operation_context,
            body,
        )
        .map_err(|_| {
            RetryOrError::Final(MemoryImportModelError::NetworkError(
                "无法构造模型请求，请检查默认模型连接配置。".to_owned(),
            ))
        })?;
        let identity = UserConfigurationOperationIdentity::from_authenticated_settings_command(
            command_invocation_id,
            correlation_id,
            channel,
            ConfigurationOperationKind::MemoryImport,
            target.endpoint.id,
            target.models_revision,
            UtcTimestamp::now(),
        );
        let persistence = Arc::clone(&self.persistence);
        let outcome = self
            .configuration_transport
            .execute(ConfigurationTransportExecuteRequest {
                identity,
                correlation_id,
                models_revision: target.models_revision,
                endpoint_id: target.endpoint.id,
                endpoint_security_fingerprint: target.endpoint_fingerprint.clone(),
                purpose: ConfigurationRequestPurpose::MemoryImport { model_profile_id },
                operation_context,
                request_plan,
                credential_binding,
                attempt_number,
                attempt_kind,
                timeout_ms: REQUEST_TIMEOUT_MS,
                cancellation,
                persist_and_bind_attempt: Arc::new(move |attempt| {
                    persistence
                        .create_transport_attempt(correlation_id, attempt)
                        .map(|_| ())
                        .map_err(|error| error.to_string())
                }),
            })
            .await
            .map_err(|error| {
                RetryOrError::Final(MemoryImportModelError::NetworkError(format!(
                    "模型请求未发出：{error}"
                )))
            })?;

        match outcome {
            ConfigurationTransportOutcome::Response(response) => {
                let _ = self
                    .persistence
                    .transition_transport_attempt(correlation_id, &response.attempt);
                if !(200..300).contains(&response.status) {
                    if response.status == 400
                        && target.endpoint.api_format == ModelApiFormat::OpenAiChatCompletions
                        && output_token_field == ChatOutputTokenField::MaxCompletionTokens
                        && response_rejects_max_completion_tokens(&response.body)
                    {
                        return Err(RetryOrError::RetryMaxTokens);
                    }
                    return Err(RetryOrError::Final(map_http_error(response.status)));
                }
                parse_response_body(target.endpoint.api_format, &response.body)
                    .map_err(RetryOrError::Final)
            }
            ConfigurationTransportOutcome::Failed(failed) => {
                let _ =
                    self.persistence.transition_transport_attempt(correlation_id, &failed.attempt);
                Err(RetryOrError::Final(map_transport_issue(failed.issue_code.as_str())))
            }
            ConfigurationTransportOutcome::Cancelled(_) => {
                Err(RetryOrError::Final(MemoryImportModelError::Cancelled))
            }
        }
    }
}

enum RetryOrError {
    RetryMaxTokens,
    Final(MemoryImportModelError),
}

fn display_name_for(profile: &ModelProfileConfig) -> String {
    let trimmed = profile.display_name.trim();
    if trimmed.is_empty() { profile.provider_model_name.clone() } else { trimmed.to_owned() }
}

fn response_rejects_max_completion_tokens(body: &[u8]) -> bool {
    let Ok(text) = std::str::from_utf8(body) else { return false };
    let lower = text.to_ascii_lowercase();
    lower.contains("max_completion_tokens")
        && (lower.contains("unknown")
            || lower.contains("unsupported")
            || lower.contains("not allowed")
            || lower.contains("unrecognized"))
}

fn map_http_error(status: u16) -> MemoryImportModelError {
    match status {
        401 | 403 => MemoryImportModelError::AuthFailed(
            "默认模型认证失败（401/403），请检查 API Key 或账户权限后点击「继续导入」。".to_owned(),
        ),
        429 => MemoryImportModelError::RateLimited(
            "模型服务当前限流（429），已保留已完成进度，请稍后点击「继续导入」。".to_owned(),
        ),
        500..=599 => MemoryImportModelError::ProviderError(format!(
            "模型服务暂时不可用（HTTP {status}），已保留已完成进度，请稍后点击「继续导入」。"
        )),
        _ => MemoryImportModelError::ProviderError(format!(
            "模型服务拒绝了请求（HTTP {status}），请检查默认模型配置后重试。"
        )),
    }
}

fn map_transport_issue(code: &str) -> MemoryImportModelError {
    match code {
        "network.timeout" => MemoryImportModelError::Timeout(
            "模型整理请求超时，已保留已完成进度，请点击「继续导入」重试。".to_owned(),
        ),
        "credential.unavailable" | "credential.binding_mismatch" => {
            MemoryImportModelError::CredentialsMissing(
                "默认模型凭据不可用，请在「模型」设置中重新保存 API Key 后重试。".to_owned(),
            )
        }
        "provider.rate_limited" => MemoryImportModelError::RateLimited(
            "模型服务当前限流，已保留已完成进度，请稍后点击「继续导入」。".to_owned(),
        ),
        _ => MemoryImportModelError::NetworkError(
            "无法连接默认模型服务，已保留已完成进度，请检查网络后点击「继续导入」。".to_owned(),
        ),
    }
}

pub(crate) fn compile_request_body(
    endpoint: &ModelEndpointConfig,
    profile: &ModelProfileConfig,
    system_prompt: &str,
    messages: &[MemoryImportChatMessage],
    tools: &[MemoryImportToolSpec],
    output_token_field: ChatOutputTokenField,
) -> Result<Vec<u8>, MemoryImportModelError> {
    let payload = match endpoint.api_format {
        ModelApiFormat::OpenAiChatCompletions => {
            let role = match profile
                .request_defaults
                .chat_instruction_role
                .or(endpoint.chat_instruction_role)
                .unwrap_or(ChatInstructionRole::System)
            {
                ChatInstructionRole::System => "system",
                ChatInstructionRole::Developer => "developer",
            };
            let mut wire_messages = vec![json!({ "role": role, "content": system_prompt })];
            for msg in messages {
                match msg {
                    MemoryImportChatMessage::User(text) => {
                        wire_messages.push(json!({ "role": "user", "content": text }));
                    }
                    MemoryImportChatMessage::AssistantToolCalls { text, calls } => {
                        let tool_calls = calls
                            .iter()
                            .map(|call| {
                                json!({
                                    "id": call.id,
                                    "type": "function",
                                    "function": {
                                        "name": call.name,
                                        "arguments": call.raw_arguments,
                                    }
                                })
                            })
                            .collect::<Vec<_>>();
                        let mut obj = Map::new();
                        obj.insert("role".to_owned(), json!("assistant"));
                        obj.insert(
                            "content".to_owned(),
                            text.as_deref().map_or(Value::Null, |s| Value::String(s.to_owned())),
                        );
                        if !tool_calls.is_empty() {
                            obj.insert("tool_calls".to_owned(), Value::Array(tool_calls));
                        }
                        wire_messages.push(Value::Object(obj));
                    }
                    MemoryImportChatMessage::ToolResult { call_id, content, .. } => {
                        wire_messages.push(json!({
                            "role": "tool",
                            "tool_call_id": call_id,
                            "content": content,
                        }));
                    }
                }
            }
            let wire_tools = tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "function": {
                            "name": tool.name,
                            "description": tool.description,
                            "parameters": tool.parameters,
                        }
                    })
                })
                .collect::<Vec<_>>();
            let mut body = Map::new();
            body.insert("model".to_owned(), Value::String(profile.provider_model_name.clone()));
            body.insert("messages".to_owned(), Value::Array(wire_messages));
            body.insert("stream".to_owned(), Value::Bool(false));
            body.insert(
                match output_token_field {
                    ChatOutputTokenField::MaxCompletionTokens => "max_completion_tokens",
                    ChatOutputTokenField::MaxTokens => "max_tokens",
                }
                .to_owned(),
                Value::from(MAX_OUTPUT_TOKENS),
            );
            if !wire_tools.is_empty() {
                body.insert("tools".to_owned(), Value::Array(wire_tools));
            }
            Value::Object(body)
        }
        ModelApiFormat::OpenAiResponses => {
            let mut input = Vec::new();
            for msg in messages {
                match msg {
                    MemoryImportChatMessage::User(text) => {
                        input.push(json!({
                            "role": "user",
                            "content": [{ "type": "input_text", "text": text }],
                        }));
                    }
                    MemoryImportChatMessage::AssistantToolCalls { text, calls } => {
                        if let Some(t) = text.as_deref().filter(|s| !s.is_empty()) {
                            input.push(json!({
                                "role": "assistant",
                                "content": [{ "type": "output_text", "text": t }],
                            }));
                        }
                        for call in calls {
                            input.push(json!({
                                "type": "function_call",
                                "call_id": call.id,
                                "name": call.name,
                                "arguments": call.raw_arguments,
                            }));
                        }
                    }
                    MemoryImportChatMessage::ToolResult { call_id, content, .. } => {
                        input.push(json!({
                            "type": "function_call_output",
                            "call_id": call_id,
                            "output": content,
                        }));
                    }
                }
            }
            let wire_tools = tools
                .iter()
                .map(|tool| {
                    json!({
                        "type": "function",
                        "name": tool.name,
                        "description": tool.description,
                        "parameters": tool.parameters,
                    })
                })
                .collect::<Vec<_>>();
            let mut body = Map::new();
            body.insert("model".to_owned(), Value::String(profile.provider_model_name.clone()));
            body.insert("instructions".to_owned(), Value::String(system_prompt.to_owned()));
            body.insert("input".to_owned(), Value::Array(input));
            body.insert("max_output_tokens".to_owned(), Value::from(MAX_OUTPUT_TOKENS));
            body.insert("stream".to_owned(), Value::Bool(false));
            body.insert("store".to_owned(), Value::Bool(false));
            if !wire_tools.is_empty() {
                body.insert("tools".to_owned(), Value::Array(wire_tools));
            }
            Value::Object(body)
        }
        ModelApiFormat::AnthropicMessages => {
            let mut wire_messages: Vec<Value> = Vec::new();
            for msg in messages {
                match msg {
                    MemoryImportChatMessage::User(text) => {
                        wire_messages.push(json!({
                            "role": "user",
                            "content": [{ "type": "text", "text": text }],
                        }));
                    }
                    MemoryImportChatMessage::AssistantToolCalls { text, calls } => {
                        let mut blocks = Vec::new();
                        if let Some(t) = text.as_deref().filter(|s| !s.is_empty()) {
                            blocks.push(json!({ "type": "text", "text": t }));
                        }
                        for call in calls {
                            let input_obj = if call.arguments.is_object() {
                                call.arguments.clone()
                            } else {
                                json!({})
                            };
                            blocks.push(json!({
                                "type": "tool_use",
                                "id": call.id,
                                "name": call.name,
                                "input": input_obj,
                            }));
                        }
                        wire_messages.push(json!({ "role": "assistant", "content": blocks }));
                    }
                    MemoryImportChatMessage::ToolResult { call_id, content, .. } => {
                        let block = json!({
                            "type": "tool_result",
                            "tool_use_id": call_id,
                            "content": content,
                        });
                        if let Some(last) = wire_messages
                            .last_mut()
                            .filter(|m| m.get("role").and_then(Value::as_str) == Some("user"))
                            && let Some(arr) = last.get_mut("content").and_then(Value::as_array_mut)
                            && arr.first().and_then(|b| b.get("type")).and_then(Value::as_str)
                                == Some("tool_result")
                        {
                            arr.push(block);
                        } else {
                            wire_messages.push(json!({ "role": "user", "content": [block] }));
                        }
                    }
                }
            }
            let wire_tools = tools
                .iter()
                .map(|tool| {
                    json!({
                        "name": tool.name,
                        "description": tool.description,
                        "input_schema": tool.parameters,
                    })
                })
                .collect::<Vec<_>>();
            let mut body = Map::new();
            body.insert("model".to_owned(), Value::String(profile.provider_model_name.clone()));
            body.insert("system".to_owned(), json!([{ "type": "text", "text": system_prompt }]));
            body.insert("messages".to_owned(), Value::Array(wire_messages));
            body.insert("max_tokens".to_owned(), Value::from(MAX_OUTPUT_TOKENS));
            body.insert("stream".to_owned(), Value::Bool(false));
            if !wire_tools.is_empty() {
                body.insert("tools".to_owned(), Value::Array(wire_tools));
            }
            Value::Object(body)
        }
    };
    serde_json::to_vec(&payload)
        .map_err(|_| MemoryImportModelError::InvalidResponse("无法序列化模型请求。".to_owned()))
}

pub(crate) fn parse_response_body(
    api_format: ModelApiFormat,
    body: &[u8],
) -> Result<MemoryImportModelReply, MemoryImportModelError> {
    let value: Value = serde_json::from_slice(body).map_err(|_| {
        MemoryImportModelError::InvalidResponse("模型服务返回了无法解析的 JSON 响应。".to_owned())
    })?;
    match api_format {
        ModelApiFormat::OpenAiChatCompletions => parse_chat_response(&value),
        ModelApiFormat::OpenAiResponses => parse_responses_response(&value),
        ModelApiFormat::AnthropicMessages => parse_anthropic_response(&value),
    }
}

fn parse_chat_response(value: &Value) -> Result<MemoryImportModelReply, MemoryImportModelError> {
    let choice =
        value.get("choices").and_then(Value::as_array).and_then(|arr| arr.first()).ok_or_else(
            || MemoryImportModelError::InvalidResponse("模型响应缺少 choices 字段。".to_owned()),
        )?;
    let finish_reason = choice.get("finish_reason").and_then(Value::as_str).map(ToOwned::to_owned);
    let message = choice.get("message").ok_or_else(|| {
        MemoryImportModelError::InvalidResponse("模型响应缺少 message 字段。".to_owned())
    })?;
    let text = message.get("content").and_then(Value::as_str).unwrap_or_default().to_owned();
    let mut tool_calls = Vec::new();
    if let Some(calls) = message.get("tool_calls").and_then(Value::as_array) {
        for (idx, call) in calls.iter().enumerate() {
            let id = call
                .get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(ToOwned::to_owned)
                .unwrap_or_else(|| format!("call_{idx}"));
            let function = call.get("function").unwrap_or(&Value::Null);
            let name = function.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
            let raw_arguments = match function.get("arguments") {
                Some(Value::String(s)) => s.clone(),
                Some(other) => other.to_string(),
                None => String::new(),
            };
            let arguments = serde_json::from_str::<Value>(&raw_arguments).unwrap_or(Value::Null);
            tool_calls.push(MemoryImportToolCall { id, name, arguments, raw_arguments });
        }
    }
    Ok(MemoryImportModelReply { text, tool_calls, finish_reason })
}

fn parse_responses_response(
    value: &Value,
) -> Result<MemoryImportModelReply, MemoryImportModelError> {
    let output = value.get("output").and_then(Value::as_array).ok_or_else(|| {
        MemoryImportModelError::InvalidResponse("模型响应缺少 output 字段。".to_owned())
    })?;
    let finish_reason = value.get("status").and_then(Value::as_str).map(ToOwned::to_owned);
    let mut text_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for (idx, item) in output.iter().enumerate() {
        match item.get("type").and_then(Value::as_str) {
            Some("message") => {
                if let Some(content) = item.get("content").and_then(Value::as_array) {
                    for part in content {
                        if part.get("type").and_then(Value::as_str) == Some("output_text")
                            && let Some(t) = part.get("text").and_then(Value::as_str)
                        {
                            text_parts.push(t);
                        }
                    }
                }
            }
            Some("function_call") => {
                let id = item
                    .get("call_id")
                    .or_else(|| item.get("id"))
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("call_{idx}"));
                let name = item.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                let raw_arguments = match item.get("arguments") {
                    Some(Value::String(s)) => s.clone(),
                    Some(other) => other.to_string(),
                    None => String::new(),
                };
                let arguments =
                    serde_json::from_str::<Value>(&raw_arguments).unwrap_or(Value::Null);
                tool_calls.push(MemoryImportToolCall { id, name, arguments, raw_arguments });
            }
            _ => {}
        }
    }
    Ok(MemoryImportModelReply { text: text_parts.join("\n"), tool_calls, finish_reason })
}

fn parse_anthropic_response(
    value: &Value,
) -> Result<MemoryImportModelReply, MemoryImportModelError> {
    let content = value.get("content").and_then(Value::as_array).ok_or_else(|| {
        MemoryImportModelError::InvalidResponse("模型响应缺少 content 字段。".to_owned())
    })?;
    let finish_reason = value.get("stop_reason").and_then(Value::as_str).map(ToOwned::to_owned);
    let mut text_parts = Vec::new();
    let mut tool_calls = Vec::new();
    for (idx, block) in content.iter().enumerate() {
        match block.get("type").and_then(Value::as_str) {
            Some("text") => {
                if let Some(t) = block.get("text").and_then(Value::as_str) {
                    text_parts.push(t);
                }
            }
            Some("tool_use") => {
                let id = block
                    .get("id")
                    .and_then(Value::as_str)
                    .filter(|s| !s.is_empty())
                    .map(ToOwned::to_owned)
                    .unwrap_or_else(|| format!("toolu_{idx}"));
                let name = block.get("name").and_then(Value::as_str).unwrap_or_default().to_owned();
                let arguments = block.get("input").cloned().unwrap_or(Value::Null);
                let raw_arguments = arguments.to_string();
                tool_calls.push(MemoryImportToolCall { id, name, arguments, raw_arguments });
            }
            _ => {}
        }
    }
    Ok(MemoryImportModelReply { text: text_parts.join("\n"), tool_calls, finish_reason })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_openai_chat_tool_calls_and_malformed_arguments() {
        let body = serde_json::to_vec(&json!({
            "choices": [{
                "finish_reason": "tool_calls",
                "message": {
                    "role": "assistant",
                    "content": "organizing",
                    "tool_calls": [
                        {
                            "id": "call_1",
                            "type": "function",
                            "function": {
                                "name": "stage_import_note",
                                "arguments": "{\"title\":\"Build\",\"category\":\"commands\",\"body\":\"# Build\\n- pnpm dev\"}"
                            }
                        },
                        {
                            "id": "call_2",
                            "type": "function",
                            "function": {
                                "name": "stage_import_note",
                                "arguments": "{not-json"
                            }
                        }
                    ]
                }
            }]
        }))
        .expect("serialize chat fixture");
        let reply = parse_response_body(ModelApiFormat::OpenAiChatCompletions, &body)
            .expect("parse chat fixture");
        assert_eq!(reply.text, "organizing");
        assert_eq!(reply.finish_reason.as_deref(), Some("tool_calls"));
        assert_eq!(reply.tool_calls.len(), 2);
        assert_eq!(reply.tool_calls[0].arguments["title"], "Build");
        assert_eq!(reply.tool_calls[1].arguments, Value::Null);
        assert_eq!(reply.tool_calls[1].raw_arguments, "{not-json");
    }

    #[test]
    fn parses_openai_responses_and_anthropic_tool_calls() {
        let responses = serde_json::to_vec(&json!({
            "status": "completed",
            "output": [
                {
                    "type": "message",
                    "content": [{ "type": "output_text", "text": "done" }]
                },
                {
                    "type": "function_call",
                    "call_id": "fc_1",
                    "name": "skip_import_file",
                    "arguments": "{\"reason\":\"chatter\"}"
                }
            ]
        }))
        .expect("serialize responses fixture");
        let parsed_r = parse_response_body(ModelApiFormat::OpenAiResponses, &responses)
            .expect("parse responses fixture");
        assert_eq!(parsed_r.text, "done");
        assert_eq!(parsed_r.tool_calls.len(), 1);
        assert_eq!(parsed_r.tool_calls[0].id, "fc_1");
        assert_eq!(parsed_r.tool_calls[0].arguments["reason"], "chatter");

        let anthropic = serde_json::to_vec(&json!({
            "stop_reason": "tool_use",
            "content": [
                { "type": "text", "text": "splitting" },
                {
                    "type": "tool_use",
                    "id": "toolu_1",
                    "name": "stage_import_note",
                    "input": { "title": "Prefs", "category": "conventions", "body": "- 中文回答" }
                }
            ]
        }))
        .expect("serialize anthropic fixture");
        let parsed_a = parse_response_body(ModelApiFormat::AnthropicMessages, &anthropic)
            .expect("parse anthropic fixture");
        assert_eq!(parsed_a.text, "splitting");
        assert_eq!(parsed_a.tool_calls.len(), 1);
        assert_eq!(parsed_a.tool_calls[0].id, "toolu_1");
        assert_eq!(parsed_a.tool_calls[0].arguments["category"], "conventions");
    }

    #[test]
    fn maps_http_error_statuses_to_clear_messages() {
        assert!(matches!(map_http_error(401), MemoryImportModelError::AuthFailed(_)));
        assert!(matches!(map_http_error(403), MemoryImportModelError::AuthFailed(_)));
        assert!(matches!(map_http_error(429), MemoryImportModelError::RateLimited(_)));
        assert!(matches!(map_http_error(503), MemoryImportModelError::ProviderError(_)));
        assert!(response_rejects_max_completion_tokens(
            br#"{"error":{"message":"Unknown parameter: 'max_completion_tokens'"}}"#
        ));
    }
}

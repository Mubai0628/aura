//! Private auxiliary model lease for multi-step, prefix-cacheable memory organization.
use super::{tools, *};
use aura_context_domain::*;
use aura_model_config::{
    CreateModelExecutionSnapshot, ModelConfigService, ModelExecutionCredentialBinding,
};
use aura_persistence_v2::model::memory_maintenance as owner;
use aura_security_contract::*;

pub(super) const MAINTENANCE_LIMIT: std::time::Duration = std::time::Duration::from_secs(600);

pub(super) struct StepResult {
    pub(super) output: NormalizedModelOutput,
    pub(super) provider_history: Option<LogicalProviderHistory>,
    pub(super) wire_bindings: Vec<ProviderToolCallWireBinding>,
    pub(super) reuse_domain: ProviderToolCallReuseDomain,
}

enum StepOnceFailure {
    Transient { step_id: ModelStepId, failure: Box<NormalizedModelFailure>, max_retries: u32 },
    Terminal(anyhow::Error),
}

impl AgentApplication {
    pub(super) async fn memory_model_step(
        &self,
        pending: &facts::ModelInput,
        conversation_items: Vec<LogicalConversationItem>,
        mut historical_tool_call_wire_bindings: Vec<ProviderToolCallWireBinding>,
        cancel: &ModelCancellationToken,
        record: &mut MemoryMaintenanceRun,
    ) -> anyhow::Result<StepResult> {
        historical_tool_call_wire_bindings.sort_by_key(|binding| binding.tool_call_id);
        historical_tool_call_wire_bindings.dedup_by_key(|binding| binding.tool_call_id);
        let deadline = tokio::time::Instant::now() + MAINTENANCE_LIMIT;
        let mut streak = 0u32;
        let mut last_failure_code: Option<String> = None;
        loop {
            match Box::pin(self.memory_model_step_once(
                pending,
                &conversation_items,
                &historical_tool_call_wire_bindings,
                cancel,
                record,
                deadline,
                streak,
                last_failure_code.as_deref(),
            ))
            .await
            {
                Ok(result) => return Ok(result),
                Err(StepOnceFailure::Terminal(err)) => return Err(err),
                Err(StepOnceFailure::Transient { step_id, failure, max_retries }) => {
                    if streak >= max_retries || cancel.is_cancelled() {
                        return Err(if cancel.is_cancelled() {
                            anyhow::anyhow!("memory.maintenance_stopped")
                        } else {
                            maintenance_failure_from_normalized(&failure)
                        });
                    }
                    append_core_log(
                        "memory.maintenance_step_retry",
                        serde_json::json!({
                            "run": pending.run,
                            "model_step_id": step_id,
                            "streak": streak,
                            "max_retries": max_retries,
                            "code": failure.code,
                            "category": failure.category,
                            "provider_status": failure.provider_status,
                        }),
                    );
                    let waited = tokio::time::timeout_at(
                        deadline,
                        super::super::transient::wait(streak, &failure, cancel),
                    )
                    .await;
                    if cancel.is_cancelled() {
                        return Err(anyhow::anyhow!("memory.maintenance_stopped"));
                    }
                    if waited.is_err() {
                        return Err(anyhow::anyhow!("memory.model_timed_out"));
                    }
                    last_failure_code = Some(failure.code);
                    streak = streak.saturating_add(1);
                }
            }
        }
    }

    #[allow(clippy::too_many_arguments)]
    async fn memory_model_step_once(
        &self,
        pending: &facts::ModelInput,
        conversation_items: &[LogicalConversationItem],
        historical_tool_call_wire_bindings: &[ProviderToolCallWireBinding],
        cancel: &ModelCancellationToken,
        record: &mut MemoryMaintenanceRun,
        deadline: tokio::time::Instant,
        streak: u32,
        last_failure_code: Option<&str>,
    ) -> Result<StepResult, StepOnceFailure> {
        let spent = (record.input_tokens, record.output_tokens);
        let profile = self
            .execution
            .persistence
            .session_model_binding(pending.turn.session_id)
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?
            .ok_or_else(|| {
                StepOnceFailure::Terminal(anyhow::anyhow!("memory.current_model_required"))
            })?
            .model_profile_id;
        record.model_profile_id = Some(profile);
        let config = self
            .p05
            .model_config
            .snapshot()
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        let endpoint = config
            .registry
            .models
            .get(&profile)
            .and_then(|m| config.registry.endpoints.get(&m.endpoint_id))
            .ok_or_else(|| StepOnceFailure::Terminal(anyhow::anyhow!("memory.model_unavailable")))?
            .clone();
        #[cfg(any(test, feature = "test-hooks"))]
        {
            let url = aura_model_config::resolve_api_url(&endpoint.base_url, endpoint.api_format)
                .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
            if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "::1")) {
                return Err(StepOnceFailure::Terminal(anyhow::anyhow!(
                    "memory.fixture_requires_loopback_model"
                )));
            }
        }
        #[cfg(all(not(any(test, feature = "test-hooks")), feature = "memory-test-profile"))]
        {
            let allow_remote = std::env::var_os("AURA_MEMORY_TEST_ALLOW_REMOTE_MAINTENANCE")
                .is_some_and(|v| v == "1");
            if !allow_remote {
                let url =
                    aura_model_config::resolve_api_url(&endpoint.base_url, endpoint.api_format)
                        .map_err(StepOnceFailure::Terminal)?;
                if !matches!(url.host_str(), Some("127.0.0.1" | "localhost" | "::1")) {
                    return Err(StepOnceFailure::Terminal(anyhow::anyhow!(
                        "memory.fixture_requires_loopback_model"
                    )));
                }
            }
        }
        let credential = self
            .p05
            .configuration_credential_preflight(&endpoint)
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?
            .credential_binding
            .map(|v| ModelExecutionCredentialBinding {
                credential_id: v.credential_id,
                credential_revision: v.credential_revision,
                credential_binding_fingerprint: v.credential_binding_fingerprint,
            });
        let mut snapshot = ModelConfigService::freeze_execution_snapshot(
            &config,
            CreateModelExecutionSnapshot {
                model_step_id: ModelStepId::new(),
                model_profile_id: profile,
                context_snapshot_id: ContextProjectionSnapshotId::new(),
                prompt_bundle_snapshot_id: pending.bundle,
                historical_tool_call_wire_bindings: historical_tool_call_wire_bindings.to_vec(),
                credential_binding: credential,
                endpoint_id: None,
            },
        )
        .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        snapshot.request_options.effective_max_output_tokens =
            snapshot.request_options.effective_max_output_tokens.min(16384);
        if let Some(model) = config.registry.models.get(&profile) {
            let offered = aura_model_domain::offered_reasoning_efforts(
                &model.request_defaults,
                endpoint.api_format,
                model.catalog.as_ref(),
            );
            let lowest = offered
                .first()
                .and_then(|lowest| aura_model_domain::level_to_send(*lowest, &offered));
            if lowest.is_some() || snapshot.request_options.reasoning_effort.is_some() {
                snapshot.request_options.reasoning_effort = lowest;
            }
        }
        let reuse_domain = ProviderToolCallReuseDomain {
            endpoint_id: snapshot.endpoint_id,
            endpoint_security_fingerprint: snapshot.endpoint_fingerprint.clone(),
            api_format: snapshot.api_format,
        };
        let policy = static_policy();
        let instructions = aura_prompt_runtime::compile_instruction_envelope(BTreeMap::from([(
            LogicalInstructionKind::Core,
            vec![aura_prompt_runtime::CanonicalInstructionSource {
                content: policy.to_owned(),
                source_event_ids: vec![],
            }],
        )]))
        .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        let tool_schema_set =
            tools::schema_set(pending.registry.clone()).map_err(StepOnceFailure::Terminal)?;
        let logical = LogicalModelRequest {
            model_step_id: snapshot.model_step_id,
            execution_snapshot_id: snapshot.id,
            context_snapshot_id: snapshot.context_snapshot_id,
            instruction_envelope: instructions.clone(),
            conversation_items: conversation_items.to_vec(),
            tool_schema_set,
            fixed_tool_ids: tools::fixed_tool_ids(),
            attachments: vec![],
            provider_continuation: None,
            output_request: ModelOutputRequest {
                format: ModelOutputFormat::Text,
                effective_max_output_tokens: snapshot.request_options.effective_max_output_tokens,
            },
            closing_question: None,
            closing_exchange: Vec::new(),
        };
        let artifact = ArtifactId::new();
        let source = serde_json::to_vec(&logical.conversation_items)
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        let source_hash = ContentHash::sha256(&source);
        let source_len = source.len() as u64;
        let frozen = snapshot.clone();
        let run = pending.run;
        let runtime = self.execution.runtime;
        self.store
            .write(StoreStep::run(run, "memory.model.open"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    owner::open(tx, run, runtime, &frozen, UtcTimestamp::now())?;
                    aura_persistence_core::artifact::put(
                        tx,
                        artifact,
                        &frozen.model_step_id.to_string(),
                        "application/json",
                        &source,
                        UtcTimestamp::now(),
                    )?;
                    Ok(())
                })
            })
            .await
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        let step = snapshot.model_step_id;
        let single_attempt =
            streak > 0 && super::super::transient::is_step_retry_single_attempt(last_failure_code);
        let idle_retry = streak > 0
            && last_failure_code == Some(aura_persistence_v2::model::transient_retry::STREAM_IDLE);
        let call = async {
            record.usage_complete = false;
            let mut drafts: Vec<aura_context_runtime::ModelEgressSourceDraft> = instructions
                .ordered_blocks
                .iter()
                .map(|b| aura_context_runtime::ModelEgressSourceDraft {
                    source_ref: ContextSourceRef::RuntimeState {
                        state_kind: format!("memory.maintenance.policy.{:?}.v1", b.kind),
                        state_revision: Revision::INITIAL,
                    },
                    source_kind: ModelEgressSourceKind::AuraCore,
                    data_class: NetworkDataClass::PublicContent,
                    authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
                    content_hash: b.content_hash.clone(),
                    byte_length: b.content.len() as u64,
                })
                .collect();
            drafts.push(aura_context_runtime::ModelEgressSourceDraft {
                source_ref: ContextSourceRef::Artifact { artifact_id: artifact },
                source_kind: ModelEgressSourceKind::MemoryMaintenance,
                data_class: NetworkDataClass::WorkspaceSource,
                authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
                content_hash: source_hash,
                byte_length: source_len,
            });
            let manifest = aura_context_runtime::build_model_egress_manifest(
                snapshot.context_snapshot_id,
                drafts,
            )
            .map_err(|err| StepOnceFailure::Terminal(err.into()))?;
            let mut identity = InvocationIdentity::runtime_user(
                pending.turn.workspace_id,
                pending.turn.session_id,
                CorrelationId::new(),
            );
            identity.actor = InvocationActor::ParentAgent;
            identity.agent_run_id = Some(run);
            identity.turn_task_id = Some(pending.turn.turn_task_id);
            let request = super::super::provider::Request {
                p05: self.p05.clone(),
                endpoint,
                store: self.store.clone(),
                identity,
                logical,
                snapshot: snapshot.clone(),
                manifest,
                attachments: Arc::from([]),
                single_attempt,
                step_retry_streak: streak,
                backup_waiting: false,
                idle_retry,
            };
            let request_cancel = ModelCancellationToken::default();
            let result = tokio::select! {
                result = tokio::time::timeout_at(deadline, super::super::provider::execute(self, request, &request_cancel)) => Some(result),
                _ = cancel.cancelled() => None,
            };
            match result {
                Some(Ok(Ok(TransportRunTerminal::Completed { output, .. }))) => Ok(output),
                Some(Ok(Ok(TransportRunTerminal::Failed { failure, .. }))) => {
                    request_cancel.cancel();
                    if let Some(max_retries) =
                        super::super::transient::retries(&failure.failure, false)
                    {
                        Err(StepOnceFailure::Transient {
                            step_id: step,
                            failure: Box::new(failure.failure),
                            max_retries,
                        })
                    } else {
                        Err(StepOnceFailure::Terminal(maintenance_failure_from_normalized(
                            &failure.failure,
                        )))
                    }
                }
                other => {
                    request_cancel.cancel();
                    Err(StepOnceFailure::Terminal(maintenance_failure(other)))
                }
            }
        }
        .await;
        let usage = self
            .store
            .read(StoreStep::run(run, "memory.model.usage"), move |db| owner::usage(db, step))
            .await;
        let closed = self
            .store
            .write(StoreStep::run(run, "memory.model.close"), move |journal| {
                journal.database.unit_of_work(|tx| {
                    owner::close(tx, step, runtime, "finished; never replay", UtcTimestamp::now())
                })
            })
            .await;
        if let Some(usage) = usage.map_err(|err| StepOnceFailure::Terminal(err.into()))? {
            let counted = |n: Option<u64>| n.filter(|n| *n <= i64::MAX as u64).unwrap_or(0);
            record.input_tokens = spent.0.saturating_add(counted(usage.input_tokens));
            record.output_tokens = spent.1.saturating_add(counted(usage.output_tokens));
        }
        closed.map_err(|err| StepOnceFailure::Terminal(err.into()))?;
        let output = call?;
        let frozen_for_history = snapshot.clone();
        let output_for_history = output.clone();
        let provider_history = self
            .store
            .read(StoreStep::run(run, "memory.model.history"), move |db| {
                aura_persistence_v2::agent::model_context::provider_history(
                    db,
                    step,
                    &frozen_for_history,
                    &output_for_history,
                )
            })
            .await
            .ok()
            .flatten();
        let wire_bindings = build_wire_bindings(&output.tool_calls, &reuse_domain);
        Ok(StepResult { output, provider_history, wire_bindings, reuse_domain })
    }
}

fn build_wire_bindings(
    calls: &[NormalizedToolCall],
    reuse_domain: &ProviderToolCallReuseDomain,
) -> Vec<ProviderToolCallWireBinding> {
    calls
        .iter()
        .map(|call| ProviderToolCallWireBinding {
            tool_call_id: call.tool_call_id,
            tool_id: Some(tools::tool_id(&call.tool_name)),
            provider_wire_tool_name: call.tool_name.clone(),
            wire_identity: ProviderToolCallWireIdentity::ProviderOpaque {
                reuse_domain: reuse_domain.clone(),
                provider_tool_call_id: call.provider_call_id.clone(),
            },
        })
        .collect()
}

pub(super) fn static_policy() -> &'static str {
    include_str!("../../../../../resources/prompts/maintenance/memory-maintenance.md")
}

fn maintenance_failure_from_normalized(failure: &NormalizedModelFailure) -> anyhow::Error {
    use aura_model_domain::ModelFailureCategory as C;
    let cause = match failure.category {
        C::Authentication | C::Authorization => "模型服务拒绝了凭据或权限",
        C::RateLimit => "模型服务限流",
        C::QuotaOrBalance => "模型服务的额度或余额不足",
        C::InvalidRequest | C::UnsupportedParameter | C::UnsupportedModel => {
            "模型服务不接受这次请求"
        }
        C::ContextWindowExceeded => "要整理的内容超过了模型的上下文长度",
        C::Transport | C::StreamInterrupted => "连接模型服务时出错或中途断开",
        C::Protocol | C::EmptyOutput | C::InvalidToolCall => "模型的回答格式不对",
        C::ContentFilter | C::Refusal => "模型拒绝了整理请求",
        C::Persistence => "Aura 保存请求记录时出错",
        C::Cancelled => "请求被取消",
        C::Unknown => "模型服务出错",
    };
    anyhow::anyhow!("memory.model_failed: {cause}")
}

fn maintenance_failure(
    ended: Option<Result<anyhow::Result<TransportRunTerminal>, tokio::time::error::Elapsed>>,
) -> anyhow::Error {
    let cause = match ended {
        None => return anyhow::anyhow!("memory.maintenance_stopped"),
        Some(Err(_)) => return anyhow::anyhow!("memory.model_timed_out"),
        Some(Ok(Ok(TransportRunTerminal::Failed { failure, .. }))) => {
            return maintenance_failure_from_normalized(&failure.failure);
        }
        Some(Ok(Ok(TransportRunTerminal::Cancelled { .. }))) => "请求被取消",
        Some(Ok(Ok(TransportRunTerminal::Completed { .. }))) => "模型服务出错",
        Some(Ok(Err(err))) => {
            append_core_log(
                "memory.model_transport_error",
                serde_json::json!({ "error": err.to_string() }),
            );
            "模型服务出错"
        }
    };
    anyhow::anyhow!("memory.model_failed: {cause}")
}

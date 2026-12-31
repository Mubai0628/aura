//! Cache-preserving single retry when a compaction answer drifted into tool calls.
use super::*;
use aura_model_domain::{
    LogicalHistoricalToolCall, ProviderToolCallWireBinding, ProviderToolCallWireIdentity,
};

const NO_TOOL_RUNS: &str = "Compaction is read-only: NO tool runs and NO side effects occurred. Do NOT call any tool or continue the task. Keep reasoning brief and immediately output ONLY the Markdown background summary of the covered conversation now.";
const MIN_RETRY_OUTPUT_TOKENS: u64 = 1_024;

struct Exchange {
    items: Vec<LogicalConversationItem>,
    bindings: Vec<ProviderToolCallWireBinding>,
    source: ModelEgressSourceDraft,
}

impl Execution {
    pub(super) async fn tool_call_retry_attempt(
        &self,
        failed: &PreparedCompactionModelAttempt,
        output: &NormalizedModelOutput,
        ordinal: u8,
    ) -> anyhow::Result<Option<PreparedCompactionModelAttempt>> {
        if self.cancel.is_cancelled()
            || !dependencies::visible(&self.record.background_sources, &self.source_access)
        {
            return Ok(None);
        }
        let turn = self.app.turn_blocking(self.record.agent_run_id).await?;
        if turn.mode == AgentTaskMode::Goal {
            let turn_task_id = turn.turn_task_id;
            let run_id = self.record.agent_run_id;
            let exhausted = self
                .app
                .store
                .read(StoreStep::run(run_id, "agent.compaction.goal_budget"), move |db| {
                    Ok(aura_persistence_v2::agent::work::goal(db, turn_task_id)?.budget_exhausted())
                })
                .await?;
            if exhausted {
                return Ok(None);
            }
        }
        let failed_snapshot = failed.execution_snapshot.clone();
        let output_for_read = output.clone();
        let history = self
            .app
            .store
            .read(
                StoreStep::run(self.record.agent_run_id, "agent.compaction.tool_answer"),
                move |db| {
                    aura_persistence_v2::agent::model_context::provider_history(
                        db,
                        failed_snapshot.model_step_id,
                        &failed_snapshot,
                        &output_for_read,
                    )
                },
            )
            .await?;
        let exchange = answered(failed, output, history, self.record.id)?;
        let exchange_bytes = serde_json::to_vec(&exchange.items)?;
        let exchange_tokens =
            reference_text_tokens(std::str::from_utf8(&exchange_bytes).unwrap_or_default());
        let tool_results_tokens = output
            .tool_calls
            .len()
            .try_into()
            .unwrap_or(1_u64)
            .saturating_mul(reference_text_tokens(NO_TOOL_RUNS));
        let used_by_exchange =
            output.usage.output_tokens.max(exchange_tokens).saturating_add(tool_results_tokens);
        let next_max_output = failed
            .logical_request
            .output_request
            .effective_max_output_tokens
            .saturating_sub(used_by_exchange);
        if next_max_output < MIN_RETRY_OUTPUT_TOKENS {
            return Ok(None);
        }

        let mut snapshot = failed.execution_snapshot.clone();
        snapshot.id = ModelExecutionSnapshotId::new();
        snapshot.model_step_id = ModelStepId::new();
        snapshot.context_snapshot_id = ContextProjectionSnapshotId::new();
        snapshot.created_at = UtcTimestamp::now();
        snapshot.request_options.effective_max_output_tokens = next_max_output;
        snapshot.historical_tool_call_wire_bindings.extend(exchange.bindings);

        let mut logical = failed.logical_request.clone();
        logical.model_step_id = snapshot.model_step_id;
        logical.execution_snapshot_id = snapshot.id;
        logical.context_snapshot_id = snapshot.context_snapshot_id;
        logical.output_request.effective_max_output_tokens = next_max_output;
        logical.closing_exchange.extend(exchange.items);

        let mut egress_sources = self.prefix.egress_sources.clone();
        egress_sources.push(exchange.source);
        let egress_manifest =
            build_model_egress_manifest(snapshot.context_snapshot_id, egress_sources)?;
        Ok(Some(PreparedCompactionModelAttempt {
            attempt_ordinal: ordinal,
            logical_request: logical,
            execution_snapshot: snapshot,
            egress_manifest,
            shape: CompactionRequestShape::SessionPrefix,
        }))
    }
}

fn answered(
    failed: &PreparedCompactionModelAttempt,
    output: &NormalizedModelOutput,
    history: Option<aura_model_domain::LogicalProviderHistory>,
    compaction: ContextProjectionSnapshotId,
) -> anyhow::Result<Exchange> {
    anyhow::ensure!(!output.tool_calls.is_empty(), "context.compaction_tool_answer_missing");
    let names = aura_model_transport::provider_tool_name_bindings(&failed.logical_request)
        .map_err(|error| anyhow::anyhow!("context.compaction_tool_answer_names: {error}"))?;
    let snapshot = &failed.execution_snapshot;
    let reuse_domain = aura_model_domain::ProviderToolCallReuseDomain {
        endpoint_id: snapshot.endpoint_id,
        endpoint_security_fingerprint: snapshot.endpoint_fingerprint.clone(),
        api_format: snapshot.api_format,
    };
    let mut made = output.tool_calls.iter().collect::<Vec<_>>();
    made.sort_by_key(|call| call.position);
    let mut calls = Vec::with_capacity(made.len());
    let mut bindings = Vec::with_capacity(made.len());
    let mut results = Vec::with_capacity(made.len());
    for call in made {
        let named = names.iter().find(|binding| binding.provider_wire_name == call.tool_name);
        let tool_id = named.map(|binding| binding.tool_definition.tool_id);
        let name = named.map_or_else(|| call.tool_name.clone(), |b| b.canonical_name.clone());
        let arguments = aura_model_domain::history_tool_call_arguments_v1(&call.arguments_json);
        calls.push(LogicalHistoricalToolCall {
            tool_call_id: call.tool_call_id,
            tool_id,
            canonical_name: name.clone(),
            arguments_hash: ContentHash::sha256(arguments.as_bytes()),
            arguments_json: arguments,
        });
        bindings.push(ProviderToolCallWireBinding {
            tool_call_id: call.tool_call_id,
            tool_id,
            provider_wire_tool_name: call.tool_name.clone(),
            wire_identity: ProviderToolCallWireIdentity::ProviderOpaque {
                provider_tool_call_id: call.provider_call_id.clone(),
                reuse_domain: reuse_domain.clone(),
            },
        });
        results.push(LogicalConversationItem::ToolResult {
            source_event_id: EventId::new(),
            tool_call_id: call.tool_call_id,
            tool_name: name,
            content: NO_TOOL_RUNS.to_owned(),
            content_hash: ContentHash::sha256(NO_TOOL_RUNS.as_bytes()),
            is_error: true,
        });
    }
    let text = output.assistant_blocks.iter().map(|block| block.text.as_str()).collect::<String>();
    let content = (!text.trim().is_empty()).then_some(text);
    let mut items = Vec::with_capacity(1 + results.len());
    items.push(LogicalConversationItem::Assistant {
        source_event_id: EventId::new(),
        content_hash: content.as_ref().map(|text| ContentHash::sha256(text.as_bytes())),
        content,
        tool_calls: calls,
        provider_history: history,
    });
    items.extend(results);
    let bytes = serde_json::to_vec(&items)?;
    let source = ModelEgressSourceDraft {
        source_ref: ContextSourceRef::Compaction { context_snapshot_id: compaction },
        source_kind: ModelEgressSourceKind::Compaction,
        data_class: aura_security_contract::NetworkDataClass::WorkspaceSource,
        content_hash: ContentHash::sha256(&bytes),
        byte_length: bytes.len() as u64,
        authorization_basis: ModelEgressAuthorizationBasis::ModelChannelPolicy,
    };
    Ok(Exchange { items, bindings, source })
}

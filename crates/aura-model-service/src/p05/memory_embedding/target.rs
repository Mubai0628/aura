use super::*;
use aura_config::{MemorySemanticModel, VectorModelSettings};
use aura_domain_common::{CommandInvocationId, EndpointId, UtcTimestamp};
use aura_memory_domain::{
    VectorEndpoint, VectorEndpoints, VectorModelChoice, VectorModels, VectorModelsRequest,
    VectorProbeRequest, VectorProbeResult,
};
use aura_memory_embedding::{
    EmbeddingGuard, EmbeddingKind, embedding_request, embedding_response, reported_embedding_model,
};
use aura_model_domain::{
    EmbeddingAuthentication, EmbeddingDimensionOptions, EmbeddingInputKindPolicy,
    ModelProviderSource, OnlineEmbeddingCapability, embedding_capability,
    online_embedding_capabilities,
};
use aura_network_control::{AuthenticatedConfigurationChannelIdentity, ConfigurationOperationKind};

const QUERY_TIMEOUT_MS: u64 = 10_000;
const BACKFILL_TIMEOUT_MS: u64 = 15_000;
const BACKFILL_ATTEMPTS: u32 = 3;
const MAX_BACKFILL_BATCH: usize = 16;
const FIXED_PROBE: &str = "Aura embedding connection check.";

#[derive(Clone)]
pub(super) struct Target {
    pub endpoint: ModelEndpointConfig,
    pub fingerprint: ContentHash,
    pub models_revision: Revision,
    pub provider_key: String,
    pub catalog_key: String,
    pub provider_display: String,
    pub url: String,
    pub model: String,
    pub capability: OnlineEmbeddingCapability,
}

#[derive(Clone)]
enum Authority {
    Saved(Revision),
    Probe(CommandInvocationId, AuthenticatedConfigurationChannelIdentity),
}

impl ConfiguredOnlineEmbedding {
    pub fn endpoints(&self) -> VectorEndpoints {
        let Ok(snapshot) = self.p05.model_config.snapshot() else {
            return VectorEndpoints {
                endpoints: vec![],
                issue: Some("提供商配置暂时不可用，请修复模型设置。".into()),
            };
        };
        let mut endpoints = snapshot
            .registry
            .endpoints
            .keys()
            .filter_map(|&id| {
                self.resolve_target(&snapshot, id, "probe")
                    .ok()
                    .map(|target| target.endpoint_view())
            })
            .collect::<Vec<_>>();
        endpoints.sort_by(|a, b| {
            (&a.provider, &a.endpoint, a.endpoint_id).cmp(&(
                &b.provider,
                &b.endpoint,
                b.endpoint_id,
            ))
        });
        let issue = endpoints.is_empty().then(|| "请先在模型设置添加可用的提供商端点。".into());
        VectorEndpoints { endpoints, issue }
    }

    pub fn target_choices(
        &self,
        request: VectorModelsRequest,
    ) -> Result<VectorModels, EmbeddingError> {
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let target = self.resolve_target(
            &snapshot,
            request.endpoint_id,
            request.manual_model.as_deref().unwrap_or("probe"),
        )?;
        let provider_key = target.catalog_key.clone();
        let mut names = online_embedding_capabilities()
            .models
            .iter()
            .filter(|entry| entry.providers.contains(&provider_key))
            .map(|entry| entry.model.clone())
            .collect::<std::collections::BTreeSet<_>>();
        if let Some(catalog) = self.p05.provider_catalog.current_snapshot()
            && let Some(provider) = catalog.providers.get(&provider_key)
        {
            names.extend(
                provider
                    .models
                    .values()
                    .filter(|m| m.model_type.as_deref() == Some("embedding"))
                    .map(|m| m.catalog_model_id.clone()),
            );
        }
        names.extend(request.manual_model);
        let models = names
            .into_iter()
            .filter_map(|name| {
                let target = self.resolve_target(&snapshot, request.endpoint_id, &name).ok()?;
                let prefix = target.calibration_prefix();
                let mut calibrated_dimensions = self
                    .calibrations
                    .as_ref()
                    .ok()
                    .into_iter()
                    .flat_map(|table| table.iter())
                    .filter_map(|(key, profile)| {
                        let dim =
                            key.strip_prefix(&prefix)?.strip_prefix('/')?.parse::<u16>().ok()?;
                        (target.capability.dimensions.permits(dim) && profile.validate().is_ok())
                            .then_some(dim)
                    })
                    .collect::<Vec<_>>();
                calibrated_dimensions.sort_unstable();
                let (dimensions_min, dimensions_max, dimensions_choices) =
                    match target.capability.dimensions.allowed {
                        Some(EmbeddingDimensionOptions::Range { min, max }) => {
                            (Some(min), Some(max), vec![])
                        }
                        Some(EmbeddingDimensionOptions::Values { values }) => (None, None, values),
                        None => (None, None, vec![]),
                    };
                Some(VectorModelChoice {
                    model: name,
                    default_dimensions: target.capability.dimensions.default,
                    dimensions_min,
                    dimensions_max,
                    dimensions_choices,
                    calibration_key_prefix: prefix,
                    calibrated_dimensions,
                })
            })
            .collect();
        Ok(VectorModels { endpoint: target.endpoint_view(), models })
    }

    pub fn vector_model_settings(&self) -> VectorModelSettings {
        let current = self.settings.memory_settings();
        let mut issue = current.issue;
        let semantic_model = current
            .settings
            .semantic_model
            .or_else(|| match current.settings.semantic_mode {
                MemorySemanticMode::Off => Some(MemorySemanticModel::Off),
                MemorySemanticMode::Local => Some(MemorySemanticModel::Local),
                MemorySemanticMode::Online => {
                    let legacy = current.settings.semantic_online_model?;
                    let snapshot = self.p05.model_config.snapshot().ok()?;
                    let profile = snapshot.registry.models.get(&legacy.profile_id)?;
                    let (_, _, binding, _) = model_target(&snapshot, profile).ok()?;
                    (binding == legacy.binding).then(|| MemorySemanticModel::Online {
                        endpoint_id: profile.endpoint_id,
                        model: profile.provider_model_name.clone(),
                        dimensions: legacy.dimensions,
                    })
                }
            })
            .unwrap_or_else(|| {
                issue = Some("上次使用的向量模型已不可用。请选择连接并重新保存。".into());
                MemorySemanticModel::Off
            });
        VectorModelSettings { revision: current.revision, semantic_model, issue }
    }

    pub fn binding(
        &self,
        selection: &MemorySemanticModel,
    ) -> Result<Option<ContentHash>, EmbeddingError> {
        let MemorySemanticModel::Online { endpoint_id, model, dimensions } = selection else {
            return Ok(None);
        };
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let target = self.resolve_target(&snapshot, *endpoint_id, model)?;
        if !target.capability.dimensions.permits(*dimensions) {
            return Err(EmbeddingError::InputLimit);
        }
        Ok(Some(target.fingerprint))
    }

    pub fn probe(
        self: &Arc<Self>,
        request: VectorProbeRequest,
        command: CommandInvocationId,
        channel: AuthenticatedConfigurationChannelIdentity,
    ) -> Result<VectorProbeResult, EmbeddingError> {
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let target = self.resolve_target(&snapshot, request.endpoint_id, &request.model)?;
        let owner = Arc::clone(self);
        let correlation = CorrelationId::new();
        let dimensions = request.dimensions.or(target.capability.dimensions.default);
        let texts = vec![FIXED_PROBE.to_owned()];
        let response = wait_for_io(async move {
            owner
                .attempt(
                    &target,
                    AttemptCall {
                        guard: EmbeddingGuard::default(),
                        authority: Authority::Probe(command, channel),
                        correlation_id: correlation,
                        number: 1,
                        kind: EmbeddingKind::Query,
                        dimensions,
                        texts: &texts,
                    },
                )
                .await
        })?;
        Ok(VectorProbeResult {
            dimensions: response.result?.dimensions,
            elapsed_ms: response.elapsed_ms,
        })
    }

    pub fn direct_selection(
        self: &Arc<Self>,
        selection: &MemorySemanticModel,
    ) -> Result<(Arc<dyn EmbeddingSource>, HybridProfile), EmbeddingError> {
        let (target, revision, dimensions) = self.current_target(selection)?;
        let profile = self
            .calibrations
            .as_ref()
            .map_err(|e| *e)?
            .get(&format!("{}/{dimensions}", target.calibration_prefix()))
            .copied()
            .ok_or(EmbeddingError::Uncalibrated)?
            .validate()?;
        Ok((self.target_source(selection.clone(), target, revision, dimensions)?, profile))
    }

    pub(super) fn current_target(
        &self,
        selection: &MemorySemanticModel,
    ) -> Result<(Target, Revision, u16), EmbeddingError> {
        let MemorySemanticModel::Online { endpoint_id, model, dimensions } = selection else {
            return Err(EmbeddingError::SelectionChanged);
        };
        let current = self.settings.memory_settings();
        if current.settings.semantic_model.as_ref() != Some(selection) {
            return Err(EmbeddingError::SelectionChanged);
        }
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let target = self.resolve_target(&snapshot, *endpoint_id, model)?;
        if current.settings.semantic_endpoint_binding.as_ref() != Some(&target.fingerprint) {
            return Err(EmbeddingError::SelectionChanged);
        }
        if !target.capability.dimensions.permits(*dimensions) {
            return Err(EmbeddingError::InputLimit);
        }
        Ok((
            target,
            Revision::new(current.revision.ok_or(EmbeddingError::SelectionChanged)?),
            *dimensions,
        ))
    }

    pub(super) fn target_source(
        self: &Arc<Self>,
        selection: MemorySemanticModel,
        target: Target,
        revision: Revision,
        dimensions: u16,
    ) -> Result<Arc<dyn EmbeddingSource>, EmbeddingError> {
        let space = target.space(dimensions)?;
        let owner = Arc::downgrade(self);
        let batch_size = target.capability.max_batch_tokens as usize;
        Ok(Arc::new(OnlineSource::guarded(space, batch_size, move |kind, texts, guard| {
            let owner = owner.upgrade().ok_or(EmbeddingError::Online)?;
            let target = target.clone();
            let selection = selection.clone();
            wait_for_io(async move {
                let correlation = CorrelationId::new();
                let attempts = if kind == EmbeddingKind::Query { 1 } else { BACKFILL_ATTEMPTS };
                for number in 1..=attempts {
                    guard.check()?;
                    let (current, current_revision, _) = owner.current_target(&selection)?;
                    if current_revision != revision
                        || current.models_revision != target.models_revision
                        || current.fingerprint != target.fingerprint
                        || current.capability != target.capability
                    {
                        return Err(EmbeddingError::SelectionChanged);
                    }
                    let response = owner
                        .attempt(
                            &target,
                            AttemptCall {
                                guard: guard.clone(),
                                authority: Authority::Saved(revision),
                                correlation_id: correlation,
                                number,
                                kind,
                                dimensions: Some(dimensions),
                                texts: &texts,
                            },
                        )
                        .await?;
                    if let Some(delay) = response.retry_after_ms.filter(|_| number < attempts) {
                        tokio::time::sleep(std::time::Duration::from_millis(delay)).await;
                        continue;
                    }
                    return response.result.map(|result| result.vectors);
                }
                Err(EmbeddingError::Online)
            })
        })))
    }

    fn resolve_target(
        &self,
        snapshot: &ModelConfigSnapshot,
        id: EndpointId,
        model: &str,
    ) -> Result<Target, EmbeddingError> {
        if model.trim() != model
            || model.is_empty()
            || model.len() > 256
            || model.chars().any(char::is_control)
        {
            return Err(EmbeddingError::InputLimit);
        }
        SecretScanner
            .scan_text("memory.embedding.model", model)
            .map_err(|_| EmbeddingError::Credentials)?;
        let endpoint =
            snapshot.registry.endpoints.get(&id).ok_or(EmbeddingError::SelectionChanged)?;
        let provider = snapshot
            .registry
            .providers
            .get(&endpoint.provider_id)
            .ok_or(EmbeddingError::SelectionChanged)?;
        let base = normalize_base_url(&endpoint.base_url).map_err(|_| EmbeddingError::Online)?;
        if base.scheme() != "https"
            && !(base.scheme() == "http" && matches!(base.host_str(), Some("127.0.0.1" | "[::1]")))
        {
            return Err(EmbeddingError::SelectionChanged);
        }
        let catalog_id = match &provider.source {
            ModelProviderSource::ModelsDev { catalog_provider_id } => {
                Some(catalog_provider_id.as_str())
            }
            ModelProviderSource::Custom { catalog_provider_id } => catalog_provider_id.as_deref(),
        };
        let host = base.host_str().ok_or(EmbeddingError::Online)?;
        let provider_key = if matches!(provider.source, ModelProviderSource::ModelsDev { .. }) {
            catalog_id.unwrap_or(host)
        } else {
            host
        };
        let catalog_key = catalog_id.unwrap_or(host);
        let mut capability = embedding_capability(catalog_key, model).cloned().unwrap_or_default();
        if let Some(catalog) = self.p05.provider_catalog.current_snapshot()
            && let Some(row) = catalog.providers.get(catalog_key).and_then(|p| p.models.get(model))
            && row.model_type.as_deref() == Some("embedding")
            && let Some(limit) = row.input_limit_tokens.or(row.context_window_tokens)
        {
            capability.max_input_tokens =
                capability.max_input_tokens.min(u32::try_from(limit).unwrap_or(u32::MAX));
        }
        if capability.authentication == EmbeddingAuthentication::GoogleApiKey {
            return Err(EmbeddingError::Manifest);
        }
        let url = base.join(&capability.path).map_err(|_| EmbeddingError::Online)?;
        Ok(Target {
            endpoint: endpoint.clone(),
            fingerprint: endpoint_fingerprint(endpoint).map_err(|_| EmbeddingError::Online)?,
            models_revision: Revision::new(snapshot.revision),
            provider_key: provider_key.to_owned(),
            catalog_key: catalog_key.to_owned(),
            provider_display: provider.display_name.clone(),
            url: url.to_string(),
            model: model.to_owned(),
            capability,
        })
    }

    async fn attempt(
        self: &Arc<Self>,
        target: &Target,
        call: AttemptCall<'_>,
    ) -> Result<TargetResponse, EmbeddingError> {
        let AttemptCall { authority, correlation_id, number, kind, dimensions, texts, guard } =
            call;
        for text in texts {
            SecretScanner
                .scan_text("memory.embedding.input", text)
                .map_err(|_| EmbeddingError::Credentials)?;
        }
        let credential = self
            .p05
            .configuration_credential_preflight(&target.endpoint)
            .map_err(|_| EmbeddingError::Online)?
            .credential_binding;
        let selection = match authority {
            Authority::Saved(revision) => Some(revision),
            Authority::Probe(..) => None,
        };
        let operation_context = TransportOperationContext::MemoryEmbeddingTarget {
            endpoint_id: target.endpoint.id,
            model: target.model.clone(),
            selection_revision: selection,
            correlation_id,
        };
        let body = embedding_request(&target.capability, &target.model, dimensions, kind, texts)?;
        let request_plan =
            build_embedding_request_plan(&target.endpoint, &target.url, &operation_context, body)
                .map_err(|_| EmbeddingError::Online)?;
        let identity = match authority {
            Authority::Saved(revision) => {
                UserConfigurationOperationIdentity::from_saved_embedding_selection(
                    correlation_id,
                    self.runtime,
                    target.endpoint.id,
                    target.models_revision,
                    revision,
                )
            }
            Authority::Probe(command, channel) => {
                UserConfigurationOperationIdentity::from_authenticated_settings_command(
                    command,
                    correlation_id,
                    channel,
                    ConfigurationOperationKind::MemoryEmbedding,
                    target.endpoint.id,
                    target.models_revision,
                    UtcTimestamp::now(),
                )
            }
        };
        let initial_target = target.clone();
        let owner = Arc::clone(self);
        let outcome = self
            .p05
            .configuration_transport
            .execute(ConfigurationTransportExecuteRequest {
                identity,
                correlation_id,
                models_revision: target.models_revision,
                endpoint_id: target.endpoint.id,
                endpoint_security_fingerprint: target.fingerprint.clone(),
                purpose: ConfigurationRequestPurpose::MemoryEmbeddingTarget {
                    model: target.model.clone(),
                },
                operation_context,
                request_plan,
                credential_binding: credential,
                attempt_number: number,
                attempt_kind: if number == 1 {
                    TransportAttemptKind::Initial
                } else {
                    TransportAttemptKind::TransparentRetry
                },
                timeout_ms: if kind == EmbeddingKind::Query {
                    QUERY_TIMEOUT_MS
                } else {
                    BACKFILL_TIMEOUT_MS
                },
                cancellation: ModelCancellationToken::default(),
                persist_and_bind_attempt: Arc::new(move |attempt| {
                    owner.verify_binding(&initial_target, selection).map_err(|e| e.to_string())?;
                    guard.check().map_err(|e| e.to_string())?;
                    owner
                        .p05
                        .persistence
                        .create_transport_attempt(correlation_id, attempt)
                        .map(|_| ())
                        .map_err(|e| e.to_string())
                }),
            })
            .await
            .map_err(|_| EmbeddingError::Online)?;
        let persist = |attempt| {
            self.p05
                .persistence
                .transition_transport_attempt(correlation_id, attempt)
                .map(|_| ())
                .map_err(|_| EmbeddingError::Online)
        };
        match outcome {
            ConfigurationTransportOutcome::Response(mut response) => {
                response.attempt.returned_model = reported_embedding_model(&response.body);
                #[cfg(all(feature = "memory-test-profile", not(feature = "test-hooks")))]
                super::recording::log_http_result(
                    response.status,
                    &response.body,
                    response.attempt.returned_model.as_deref() == Some(target.model.as_str()),
                );
                persist(&response.attempt)?;
                self.verify_binding(target, selection)?;
                if (200..300).contains(&response.status) {
                    let result = embedding_response(
                        &response.body,
                        &target.capability,
                        &target.model,
                        texts.len(),
                        dimensions,
                    );
                    Ok(TargetResponse {
                        result,
                        retry_after_ms: None,
                        elapsed_ms: response.elapsed_ms,
                    })
                } else if response.status == 429 || (500..600).contains(&response.status) {
                    let delay =
                        response.retry_after_ms.unwrap_or(250 * u64::from(number)).min(5_000);
                    Ok(TargetResponse {
                        result: Err(EmbeddingError::Online),
                        retry_after_ms: Some(delay),
                        elapsed_ms: response.elapsed_ms,
                    })
                } else {
                    Err(EmbeddingError::Online)
                }
            }
            ConfigurationTransportOutcome::Failed(failure) => {
                persist(&failure.attempt)?;
                Err(if failure.issue_code.as_str() == "network.timeout" {
                    EmbeddingError::Timeout
                } else {
                    EmbeddingError::Online
                })
            }
            ConfigurationTransportOutcome::Cancelled(_) => Err(EmbeddingError::Online),
        }
    }

    fn verify_binding(
        &self,
        target: &Target,
        selection: Option<Revision>,
    ) -> Result<(), EmbeddingError> {
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let fresh = self.resolve_target(&snapshot, target.endpoint.id, &target.model)?;
        if fresh.models_revision != target.models_revision
            || fresh.fingerprint != target.fingerprint
            || fresh.capability != target.capability
        {
            return Err(EmbeddingError::SelectionChanged);
        }
        if let Some(revision) = selection {
            let current = self.settings.memory_settings();
            if current.revision.map(Revision::new) != Some(revision)
                || current.settings.semantic_endpoint_binding.as_ref() != Some(&target.fingerprint)
            {
                return Err(EmbeddingError::SelectionChanged);
            }
        }
        Ok(())
    }
}

impl Target {
    fn calibration_prefix(&self) -> String {
        format!("{}/{}", self.provider_key, self.model)
    }

    fn endpoint_view(&self) -> VectorEndpoint {
        VectorEndpoint {
            endpoint_id: self.endpoint.id,
            provider: self.provider_display.clone(),
            endpoint: self.url.clone(),
        }
    }

    fn space(&self, dimensions: u16) -> Result<EmbeddingSpace, EmbeddingError> {
        let (query_prefix, note_prefix) = match &self.capability.input_kind {
            EmbeddingInputKindPolicy::Prefix { query, document } => {
                (query.clone(), document.clone())
            }
            _ => (String::new(), String::new()),
        };
        let spec = serde_json::to_vec(&(
            &self.url,
            &self.model,
            &self.capability,
            online_embedding_capabilities().revision,
        ))
        .map_err(|_| EmbeddingError::Manifest)?;
        let batch = MAX_BACKFILL_BATCH
            .min(usize::from(self.capability.max_batch_items))
            .min(780_000 / (usize::from(dimensions) * 26));
        EmbeddingSpace::new(SpaceSpec {
            source: format!("online:{}", ContentHash::sha256(&spec)),
            model_files: BTreeMap::new(),
            tokenizer: "provider".into(),
            query_prefix,
            note_prefix,
            pooling: "provider".into(),
            normalization: if self.capability.normalize { "unit-f32" } else { "cosine-at-search" }
                .into(),
            dimensions: usize::from(dimensions),
            quantization: "provider-opaque".into(),
            numeric_profile: "json-f32".into(),
            segment_strategy: "utf8-paragraph-without-managed-links-v2".into(),
            max_input_bytes: (self.capability.max_input_tokens as usize).min(16 * 1024),
            batch,
            runtime_version: "openai-embeddings-json-v2".into(),
            worker_version: None,
        })
    }
}

struct AttemptCall<'a> {
    guard: EmbeddingGuard,
    authority: Authority,
    correlation_id: CorrelationId,
    number: u32,
    kind: EmbeddingKind,
    dimensions: Option<u16>,
    texts: &'a [String],
}

struct TargetResponse {
    result: Result<aura_memory_embedding::OnlineEmbeddingResponse, EmbeddingError>,
    retry_after_ms: Option<u64>,
    elapsed_ms: u64,
}

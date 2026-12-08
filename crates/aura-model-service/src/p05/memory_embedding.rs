//! The online source follows the model selected in Memory settings and records normal Provider attempts.
use std::{collections::BTreeMap, sync::Arc};

use aura_config::{MemoryOnlineEmbedding, MemorySemanticMode, SettingsFacade};
use aura_domain_common::{ContentHash, CorrelationId, Revision, RuntimeInstanceId};
use aura_memory_domain::{MemoryEmbeddingCatalogMatch, MemoryOnlineEmbeddingChoice};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingSource, EmbeddingSpace, HybridProfile, OnlineSource, SpaceSpec,
    parse_online_vector, wait_for_io,
};
use aura_model_config::{ModelConfigSnapshot, endpoint_fingerprint, normalize_base_url};
use aura_model_domain::{
    CatalogMatchState, ModelApiFormat, ModelCatalogMetadata, ModelEndpointConfig,
    ModelProfileConfig, TransportAttemptKind, TransportOperationContext,
};
use aura_model_transport::{ModelCancellationToken, build_embedding_request_plan};
use aura_network_control::{
    ConfigurationRequestPurpose, SecretScanner, UserConfigurationOperationIdentity,
};

use super::{
    P05Services,
    configuration_transport::{
        ConfigurationTransportExecuteRequest, ConfigurationTransportOutcome,
    },
};

#[cfg(test)]
mod direct_tests;
#[cfg(any(test, feature = "memory-test-profile"))]
mod recording;
mod target;
#[cfg(test)]
mod tests;

const TIMEOUT_MS: u64 = 5_000;
const RELEASE_CALIBRATIONS: &str =
    include_str!("../../../../resources/models/memory-embedding-online-profiles.v1.json");

/// Every installation ships the same table, so it is keyed by the catalog model and the
/// requested dimensions. The embedding space also binds this user's profile and endpoint.
fn calibrated(
    table: &BTreeMap<String, HybridProfile>,
    catalog: &ModelCatalogMetadata,
    dimensions: u16,
) -> Result<HybridProfile, EmbeddingError> {
    if catalog.match_state != CatalogMatchState::Matched {
        return Err(EmbeddingError::Uncalibrated);
    }
    let key = format!("{}/{}/{dimensions}", catalog.catalog_provider_id, catalog.catalog_model_id);
    table.get(&key).copied().ok_or(EmbeddingError::Uncalibrated)?.validate()
}

fn calibrated_dimensions(
    table: &BTreeMap<String, HybridProfile>,
    catalog: &ModelCatalogMetadata,
) -> Vec<u16> {
    if catalog.match_state != CatalogMatchState::Matched {
        return Vec::new();
    }
    let prefix = format!("{}/{}/", catalog.catalog_provider_id, catalog.catalog_model_id);
    let mut dimensions = table
        .keys()
        .filter_map(|key| key.strip_prefix(&prefix)?.parse::<u16>().ok())
        .filter(|&value| (1..=4096).contains(&value) && calibrated(table, catalog, value).is_ok())
        .collect::<Vec<_>>();
    dimensions.sort_unstable();
    dimensions.dedup();
    dimensions
}

pub struct ConfiguredOnlineEmbedding {
    p05: P05Services,
    settings: Arc<SettingsFacade>,
    runtime: RuntimeInstanceId,
    calibrations: Result<BTreeMap<String, HybridProfile>, EmbeddingError>,
}

struct SelectedModel {
    endpoint: ModelEndpointConfig,
    profile: ModelProfileConfig,
    binding: ContentHash,
    endpoint_fingerprint: ContentHash,
    models_revision: Revision,
    memory_revision: Revision,
    request_url: String,
}

impl SelectedModel {
    fn revisions(&self) -> (Revision, Revision) {
        (self.memory_revision, self.models_revision)
    }
}

impl ConfiguredOnlineEmbedding {
    pub fn new(
        p05: P05Services,
        settings: Arc<SettingsFacade>,
        runtime: RuntimeInstanceId,
    ) -> Arc<Self> {
        #[cfg(feature = "memory-test-profile")]
        if let Some(path) = aura_core_base::memory_test_profile::online_calibrations_path() {
            let calibrations = recording::read_calibrations(&path);
            return Arc::new(Self { p05, settings, runtime, calibrations });
        }
        Self::with_calibrations(p05, settings, runtime, RELEASE_CALIBRATIONS)
    }

    fn with_calibrations(
        p05: P05Services,
        settings: Arc<SettingsFacade>,
        runtime: RuntimeInstanceId,
        table: &str,
    ) -> Arc<Self> {
        let calibrations = serde_json::from_str(table).map_err(|_| EmbeddingError::Manifest);
        Arc::new(Self { p05, settings, runtime, calibrations })
    }

    pub fn choices(&self) -> Vec<MemoryOnlineEmbeddingChoice> {
        let Ok(snapshot) = self.p05.model_config.snapshot() else { return Vec::new() };
        snapshot
            .registry
            .models
            .values()
            .filter_map(|profile| {
                let (endpoint, _, binding, url) = model_target(&snapshot, profile).ok()?;
                let provider = snapshot.registry.providers.get(&endpoint.provider_id)?;
                let catalog = profile.catalog.as_ref()?;
                let catalog_match = match catalog.match_state {
                    CatalogMatchState::Matched => MemoryEmbeddingCatalogMatch::Matched,
                    CatalogMatchState::Unmatched => MemoryEmbeddingCatalogMatch::Unmatched,
                    CatalogMatchState::Ambiguous => MemoryEmbeddingCatalogMatch::Ambiguous,
                };
                let calibrated_dimensions = self
                    .calibrations
                    .as_ref()
                    .map_or_else(|_| Vec::new(), |table| calibrated_dimensions(table, catalog));
                Some(MemoryOnlineEmbeddingChoice {
                    profile_id: profile.id,
                    binding,
                    model: profile.provider_model_name.clone(),
                    provider: provider.display_name.clone(),
                    endpoint: url,
                    catalog_match,
                    calibrated_dimensions,
                })
            })
            .collect()
    }

    pub fn selection(
        self: &Arc<Self>,
        choice: MemoryOnlineEmbedding,
    ) -> Result<(Arc<dyn EmbeddingSource>, HybridProfile), EmbeddingError> {
        let selected = self.selected(&choice)?;
        let profile = self.profile_for(&selected, choice.dimensions)?;
        Ok((self.source(choice, &selected)?, profile))
    }

    fn profile_for(
        &self,
        selected: &SelectedModel,
        dimensions: u16,
    ) -> Result<HybridProfile, EmbeddingError> {
        let table = self.calibrations.as_ref().map_err(|error| *error)?;
        let catalog = selected.profile.catalog.as_ref().ok_or(EmbeddingError::SelectionChanged)?;
        calibrated(table, catalog, dimensions)
    }

    fn source(
        self: &Arc<Self>,
        choice: MemoryOnlineEmbedding,
        selected: &SelectedModel,
    ) -> Result<Arc<dyn EmbeddingSource>, EmbeddingError> {
        let catalog = selected.profile.catalog.as_ref().ok_or(EmbeddingError::SelectionChanged)?;
        // Remote weights and tokenizer files are opaque. The selected endpoint, provider model
        // name and catalog object identify the remote configuration that produced the vectors.
        let space = EmbeddingSpace::new(SpaceSpec {
            source: format!("online:{}", selected.binding),
            model_files: BTreeMap::new(),
            tokenizer: format!("provider:{}", catalog.catalog_object_hash),
            query_prefix: String::new(),
            note_prefix: String::new(),
            pooling: "provider".into(),
            normalization: "cosine-at-search".into(),
            dimensions: usize::from(choice.dimensions),
            quantization: "provider-opaque".into(),
            numeric_profile: "json-f32".into(),
            segment_strategy: "utf8-paragraph-v1".into(),
            max_input_bytes: catalog
                .snapshot
                .input_limit_tokens
                .or(catalog.snapshot.context_window_tokens)
                .map_or(512, |tokens| usize::try_from(tokens.clamp(4, 4096)).unwrap_or(512)),
            batch: 1,
            runtime_version: format!("openai-embeddings-json-v1:{}", catalog.catalog_object_hash),
            worker_version: None,
        })?;
        let owner = Arc::downgrade(self);
        let revisions = selected.revisions();
        Ok(Arc::new(OnlineSource::guarded(space, 64 * 1024, move |_, texts, guard| {
            let [text] = texts.try_into().map_err(|_| EmbeddingError::InputLimit)?;
            let owner = owner.upgrade().ok_or(EmbeddingError::Online)?;
            let selected = owner.selected(&choice)?;
            if selected.revisions() != revisions {
                return Err(EmbeddingError::SelectionChanged);
            }
            let choice = choice.clone();
            wait_for_io(async move {
                owner.send(&choice, selected, text, guard).await.map(|vector| vec![vector])
            })
        })))
    }

    fn selected(&self, choice: &MemoryOnlineEmbedding) -> Result<SelectedModel, EmbeddingError> {
        let current = self.settings.memory_settings();
        if current.settings.semantic_mode != MemorySemanticMode::Online
            || current.settings.semantic_online_model.as_ref() != Some(choice)
        {
            return Err(EmbeddingError::SelectionChanged);
        }
        let memory_revision =
            Revision::new(current.revision.ok_or(EmbeddingError::SelectionChanged)?);
        let snapshot = self.p05.model_config.snapshot().map_err(|_| EmbeddingError::Online)?;
        let profile = snapshot
            .registry
            .models
            .get(&choice.profile_id)
            .ok_or(EmbeddingError::SelectionChanged)?;
        let (endpoint, endpoint_fingerprint, binding, request_url) =
            model_target(&snapshot, profile)?;
        if binding != choice.binding {
            return Err(EmbeddingError::SelectionChanged);
        }
        Ok(SelectedModel {
            endpoint: endpoint.clone(),
            profile: profile.clone(),
            binding,
            endpoint_fingerprint,
            models_revision: Revision::new(snapshot.revision),
            memory_revision,
            request_url,
        })
    }

    async fn send(
        self: &Arc<Self>,
        choice: &MemoryOnlineEmbedding,
        selected: SelectedModel,
        text: String,
        guard: aura_memory_embedding::EmbeddingGuard,
    ) -> Result<Vec<f32>, EmbeddingError> {
        let credential = self
            .p05
            .configuration_credential_preflight(&selected.endpoint)
            .map_err(|_| EmbeddingError::Online)?
            .credential_binding;
        SecretScanner
            .scan_text("memory.embedding.input", &text)
            .map_err(|_| EmbeddingError::Credentials)?;
        let correlation_id = CorrelationId::new();
        let operation_context = TransportOperationContext::MemoryEmbedding {
            model_profile_id: choice.profile_id,
            selection_revision: selected.memory_revision,
            correlation_id,
        };
        let body = serde_json::to_vec(&serde_json::json!({
            "model": selected.profile.provider_model_name,
            "input": [text],
            "encoding_format": "float"
        }))
        .map_err(|_| EmbeddingError::InvalidResponse)?;
        let request_plan = build_embedding_request_plan(
            &selected.endpoint,
            &selected.request_url,
            &operation_context,
            body,
        )
        .map_err(|_| EmbeddingError::Online)?;
        let identity = UserConfigurationOperationIdentity::from_saved_embedding_selection(
            correlation_id,
            self.runtime,
            selected.endpoint.id,
            selected.models_revision,
            selected.memory_revision,
        );
        let owner = Arc::clone(self);
        let expected = choice.clone();
        let revisions = selected.revisions();
        let outcome = self
            .p05
            .configuration_transport
            .execute(ConfigurationTransportExecuteRequest {
                identity,
                correlation_id,
                models_revision: selected.models_revision,
                endpoint_id: selected.endpoint.id,
                endpoint_security_fingerprint: selected.endpoint_fingerprint,
                purpose: ConfigurationRequestPurpose::MemoryEmbedding {
                    model_profile_id: choice.profile_id,
                },
                operation_context,
                request_plan,
                credential_binding: credential,
                attempt_number: 1,
                attempt_kind: TransportAttemptKind::Initial,
                timeout_ms: TIMEOUT_MS,
                cancellation: ModelCancellationToken::default(),
                persist_and_bind_attempt: Arc::new(move |attempt| {
                    guard.check().map_err(|e| e.to_string())?;
                    let current = owner.selected(&expected).map_err(|e| e.to_string())?;
                    if current.revisions() != revisions {
                        return Err(EmbeddingError::SelectionChanged.to_string());
                    }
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

        match outcome {
            ConfigurationTransportOutcome::Response(response) => {
                self.p05
                    .persistence
                    .transition_transport_attempt(correlation_id, &response.attempt)
                    .map_err(|_| EmbeddingError::Online)?;
                if !(200..300).contains(&response.status) {
                    return Err(EmbeddingError::Online);
                }
                parse_online_vector(&response.body, &selected.profile.provider_model_name)
            }
            ConfigurationTransportOutcome::Failed(failed) => {
                self.p05
                    .persistence
                    .transition_transport_attempt(correlation_id, &failed.attempt)
                    .map_err(|_| EmbeddingError::Online)?;
                if failed.issue_code.as_str() == "network.timeout" {
                    Err(EmbeddingError::Timeout)
                } else {
                    Err(EmbeddingError::Online)
                }
            }
            ConfigurationTransportOutcome::Cancelled(_) => Err(EmbeddingError::Online),
        }
    }
}

fn model_target<'a>(
    snapshot: &'a ModelConfigSnapshot,
    profile: &ModelProfileConfig,
) -> Result<(&'a ModelEndpointConfig, ContentHash, ContentHash, String), EmbeddingError> {
    let endpoint = snapshot
        .registry
        .endpoints
        .get(&profile.endpoint_id)
        .ok_or(EmbeddingError::SelectionChanged)?;
    let catalog = profile
        .catalog
        .as_ref()
        .filter(|catalog| catalog.snapshot.model_type.as_deref() == Some("embedding"))
        .ok_or(EmbeddingError::SelectionChanged)?;
    if !profile.enabled
        || !matches!(
            endpoint.api_format,
            ModelApiFormat::OpenAiResponses | ModelApiFormat::OpenAiChatCompletions
        )
    {
        return Err(EmbeddingError::SelectionChanged);
    }
    let url = normalize_base_url(&endpoint.base_url)
        .and_then(|base| {
            base.join("embeddings").map_err(|_| aura_model_config::ModelUrlError::InvalidBaseUrl)
        })
        .map_err(|_| EmbeddingError::Online)?;
    if url.scheme() != "https"
        && !(url.scheme() == "http" && matches!(url.host_str(), Some("127.0.0.1" | "[::1]")))
    {
        return Err(EmbeddingError::SelectionChanged);
    }
    let endpoint_fingerprint =
        endpoint_fingerprint(endpoint).map_err(|_| EmbeddingError::Online)?;
    let binding = ContentHash::sha256(
        &serde_json::to_vec(&(
            profile.id,
            &profile.provider_model_name,
            &endpoint_fingerprint,
            &catalog.catalog_object_hash,
        ))
        .map_err(|_| EmbeddingError::Online)?,
    );
    Ok((endpoint, endpoint_fingerprint, binding, url.to_string()))
}

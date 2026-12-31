use std::collections::{BTreeMap, BTreeSet};

use aura_domain_common::{
    ArtifactId, ContentHash, EndpointId, ModelProfileId, ProviderId, Revision, TransportAttemptId,
    UtcTimestamp,
};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

use crate::EndpointAuthScheme;
use crate::{EndpointSlug, ProviderCatalogModelEntry, ProviderSlug};

pub const DEFAULT_MODEL_CONTEXT_WINDOW_TOKENS: u64 = 256_000;
pub const DEFAULT_HISTORICAL_SNAPSHOT_MAX_TOKENS: u64 = 1_024;
pub const DEFAULT_MAX_PARALLEL_MODEL_REQUESTS: u32 = 2;

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelApiFormat {
    OpenAiResponses,
    OpenAiChatCompletions,
    AnthropicMessages,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelDiscoveryMode {
    Automatic,
    Custom { path_and_query: String },
    Disabled,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatOutputTokenField {
    MaxCompletionTokens,
    MaxTokens,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ChatInstructionRole {
    System,
    Developer,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ModelProviderSource {
    ModelsDev { catalog_provider_id: String },
    Custom { catalog_provider_id: Option<String> },
}

/// Default per-provider upload rate limit in MiB per 60-second window.
pub const DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE: u32 = 128;
/// Minimum configurable per-provider upload rate limit in MiB per 60-second window.
pub const MIN_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE: u32 = 16;
/// Maximum configurable per-provider upload rate limit in MiB per 60-second window.
pub const MAX_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE: u32 = 4096;

#[must_use]
pub const fn default_provider_upload_limit_mib_per_minute() -> u32 {
    DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE
}

#[must_use]
pub const fn default_provider_upload_limit_bytes_per_minute() -> u64 {
    (DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE as u64) * 1024 * 1024
}

const fn is_default_provider_upload_limit_mib_per_minute(value: &u32) -> bool {
    *value == DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProviderConfig {
    pub id: ProviderId,
    pub display_name: String,
    pub slug: ProviderSlug,
    pub source: ModelProviderSource,
    pub endpoint_order: Vec<EndpointId>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
    /// The
    /// connection this provider's models are sent through. None makes the first created the
    /// default.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_endpoint_id: Option<EndpointId>,
    /// Connections tried in this order when the one used fails before it answers. Every other connection is a backup in the order they were created; a list saved before is
    /// still read and decides nothing.
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub backup_endpoint_ids: Vec<EndpointId>,
    /// Maximum upload volume allowed for this provider per 60-second window (in MiB).
    #[serde(
        default = "default_provider_upload_limit_mib_per_minute",
        skip_serializing_if = "is_default_provider_upload_limit_mib_per_minute"
    )]
    pub upload_limit_mib_per_minute: u32,
}

impl ModelProviderConfig {
    /// Per-60-second upload limit in bytes for this provider.
    #[must_use]
    pub const fn upload_limit_bytes_per_minute(&self) -> u64 {
        (self.upload_limit_mib_per_minute as u64) * 1024 * 1024
    }
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEndpointTimeouts {
    pub connect_ms: u64,
    pub first_event_ms: u64,
    pub stream_idle_ms: u64,
    pub total_ms: Option<u64>,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ChatOutputTokenFieldAlias {
    pub provider_model_name: String,
    pub configured_field: ChatOutputTokenField,
    pub effective_field: ChatOutputTokenField,
    pub learned_at: UtcTimestamp,
    pub learned_from_transport_attempt_id: TransportAttemptId,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct EndpointCompatibilityOverrides {
    pub endpoint_fingerprint: ContentHash,
    pub unsupported_parameters: BTreeSet<String>,
    pub unsupported_features: BTreeSet<String>,
    pub output_token_field_aliases: Vec<ChatOutputTokenFieldAlias>,
    pub learned_at: Option<UtcTimestamp>,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelEndpointConfig {
    pub id: EndpointId,
    pub revision: Revision,
    pub provider_id: ProviderId,
    pub display_name: String,
    pub slug: EndpointSlug,
    pub api_format: ModelApiFormat,
    pub base_url: String,
    pub discovery_mode: ModelDiscoveryMode,
    pub chat_output_token_field: Option<ChatOutputTokenField>,
    pub chat_instruction_role: Option<ChatInstructionRole>,
    pub auth_scheme: EndpointAuthScheme,
    pub openai_organization_id: Option<String>,
    pub openai_project_id: Option<String>,
    pub anthropic_workspace_id: Option<String>,
    pub timeouts: ModelEndpointTimeouts,
    pub max_parallel_model_requests: u32,
    pub model_order: Vec<ModelProfileId>,
    pub compatibility: Option<EndpointCompatibilityOverrides>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProfileOrigin {
    Discovered,
    Manual,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum CatalogMatchState {
    Matched,
    Unmatched,
    Ambiguous,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelCatalogMetadata {
    pub catalog_provider_id: String,
    pub catalog_model_id: String,
    pub catalog_revision: Revision,
    pub catalog_content_hash: ContentHash,
    pub catalog_object_hash: ContentHash,
    pub snapshot: ProviderCatalogModelEntry,
    pub matched_at: Option<UtcTimestamp>,
    pub match_state: CatalogMatchState,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct RuntimeWindowCorrectionBasis {
    pub endpoint_fingerprint: ContentHash,
    pub model_name_hash: ContentHash,
    pub user_override_revision: u64,
    pub provider_error_ref: ArtifactId,
    pub corrected_at: UtcTimestamp,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SummaryLengthMode {
    Auto,
    Custom,
}

pub const DEFAULT_COMPACTION_THRESHOLD_PERCENT: u8 = 85;
pub const MIN_COMPACTION_THRESHOLD_PERCENT: u8 = 25;
pub const MAX_COMPACTION_THRESHOLD_PERCENT: u8 = 95;
pub const MAX_OUTPUT_WINDOW_PERCENT: u64 = 80;

#[must_use]
pub fn automatic_summary_tokens(window: u64) -> u64 {
    (u128::from(window) * 3 / 100).clamp(3_000, 12_000) as u64
}

#[must_use]
pub fn max_output_tokens_limit_for_window(window_tokens: u64) -> u64 {
    ((u128::from(window_tokens) * u128::from(MAX_OUTPUT_WINDOW_PERCENT)) / 100).max(1) as u64
}

#[must_use]
pub fn compaction_threshold_tokens(window_tokens: u64, threshold_percent: u8) -> u64 {
    let pct = u128::from(
        threshold_percent.clamp(MIN_COMPACTION_THRESHOLD_PERCENT, MAX_COMPACTION_THRESHOLD_PERCENT),
    );
    let budget = (u128::from(window_tokens) * pct / 100) as u64;
    budget.clamp(1, window_tokens.saturating_sub(1).max(1))
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelContextWindowConfig {
    pub catalog_window_tokens: Option<u64>,
    pub user_override_window_tokens: Option<u64>,
    pub user_override_revision: u64,
    pub runtime_corrected_window_tokens: Option<u64>,
    pub runtime_correction_basis: Option<RuntimeWindowCorrectionBasis>,
    pub runtime_effective_window_tokens: u64,
    pub historical_snapshot_max_tokens: u64,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary_length_mode: Option<SummaryLengthMode>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub compaction_threshold_percent: Option<u8>,
}

impl ModelContextWindowConfig {
    #[must_use]
    pub fn effective_compaction_threshold_percent(&self) -> u8 {
        self.compaction_threshold_percent.unwrap_or(DEFAULT_COMPACTION_THRESHOLD_PERCENT)
    }

    #[must_use]
    pub fn summary_target_tokens(&self) -> u64 {
        self.summary_target_for_window(self.runtime_effective_window_tokens)
    }

    /// A provider correction can try a different window before the profile itself is changed.
    #[must_use]
    pub fn summary_target_for_window(&self, window_tokens: u64) -> u64 {
        let mode =
            self.summary_length_mode.unwrap_or(if self.historical_snapshot_max_tokens == 1_024 {
                SummaryLengthMode::Auto
            } else {
                SummaryLengthMode::Custom
            });
        match mode {
            SummaryLengthMode::Auto => automatic_summary_tokens(window_tokens),
            SummaryLengthMode::Custom => self.historical_snapshot_max_tokens,
        }
    }

    #[must_use]
    pub fn effective_window_tokens(&self, basis_is_current: bool) -> u64 {
        if basis_is_current && let Some(corrected) = self.runtime_corrected_window_tokens {
            return corrected;
        }
        self.user_override_window_tokens
            .or(self.catalog_window_tokens)
            .unwrap_or(DEFAULT_MODEL_CONTEXT_WINDOW_TOKENS)
    }
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRequestDefaults {
    pub max_output_tokens: Option<u64>,
    pub temperature: Option<f64>,
    pub top_p: Option<f64>,
    pub chat_output_token_field: Option<ChatOutputTokenField>,
    pub chat_instruction_role: Option<ChatInstructionRole>,
    /// The thinking level the profile asks for; none is the provider's own default and
    /// sends nothing.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_effort: Option<crate::ReasoningEffort>,
    /// The levels the model offers, when its user listed them (a model the catalog does
    /// not know, or knows wrongly); none takes them from the catalog and the API format.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reasoning_efforts: Option<Vec<crate::ReasoningEffort>>,
    /// Whether the model is sent images (the browser's screenshots), when its user said so;
    /// none takes it from the matched catalog entry.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub image_input: Option<bool>,
    /// Whether a conversation may choose, for its turns, a speed mode the model's catalog entry
    /// offers. Not allowed, every request goes in the standard mode.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub allow_speed_modes: bool,
    /// The speed mode a profile named before each turn chose its own; read, never sent.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub speed_mode: Option<String>,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ModelProfileOutputLimitStatus {
    Configured,
    NeedsOutputLimitConfiguration,
}

#[derive(Clone, Debug, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelProfileConfig {
    pub id: ModelProfileId,
    pub revision: Revision,
    pub endpoint_id: EndpointId,
    pub provider_model_name: String,
    pub display_name: String,
    pub notes: Option<String>,
    pub origin: ModelProfileOrigin,
    pub enabled: bool,
    pub available_for_subagents: bool,
    pub catalog: Option<ModelCatalogMetadata>,
    pub context: ModelContextWindowConfig,
    pub request_defaults: ModelRequestDefaults,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

#[derive(Clone, Debug, Default, Deserialize, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ModelRegistryConfig {
    pub provider_order: Vec<ProviderId>,
    pub providers: BTreeMap<ProviderId, ModelProviderConfig>,
    pub endpoints: BTreeMap<EndpointId, ModelEndpointConfig>,
    pub models: BTreeMap<ModelProfileId, ModelProfileConfig>,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateModelProviderInput {
    pub display_name: String,
    pub source: ModelProviderSource,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct CreateModelEndpointInput {
    pub provider_id: ProviderId,
    pub display_name: String,
    pub api_format: ModelApiFormat,
    pub base_url: String,
    pub discovery_mode: ModelDiscoveryMode,
    pub chat_output_token_field: Option<ChatOutputTokenField>,
    pub chat_instruction_role: Option<ChatInstructionRole>,
    pub auth_scheme: EndpointAuthScheme,
    pub openai_organization_id: Option<String>,
    pub openai_project_id: Option<String>,
    pub anthropic_workspace_id: Option<String>,
    pub timeouts: ModelEndpointTimeouts,
    pub max_parallel_model_requests: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct UpdateModelEndpointInput {
    pub endpoint_id: EndpointId,
    pub display_name: String,
    pub api_format: ModelApiFormat,
    pub base_url: String,
    pub discovery_mode: ModelDiscoveryMode,
    pub chat_output_token_field: Option<ChatOutputTokenField>,
    pub chat_instruction_role: Option<ChatInstructionRole>,
    pub auth_scheme: EndpointAuthScheme,
    pub openai_organization_id: Option<String>,
    pub openai_project_id: Option<String>,
    pub anthropic_workspace_id: Option<String>,
    pub timeouts: ModelEndpointTimeouts,
    pub max_parallel_model_requests: u32,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteModelConfigResult {
    pub deleted_provider_ids: Vec<ProviderId>,
    pub deleted_endpoint_ids: Vec<EndpointId>,
    pub deleted_model_profile_ids: Vec<ModelProfileId>,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DefaultModelSelection {
    pub model_profile_id: Option<ModelProfileId>,
    pub aura_config_revision: u64,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct DeleteModelConfigCommitResult {
    pub deleted: DeleteModelConfigResult,
    pub default_model_cleared: bool,
    /// The configuration delete committed successfully, but one or more
    /// internal CredentialDelete children still require secure cleanup.
    pub credential_cleanup_pending: bool,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ContextWindowUpdateResult {
    pub model_profile_id: ModelProfileId,
    pub runtime_effective_window_tokens: u64,
    pub user_override_revision: u64,
    pub experience_warning: bool,
}

impl ModelProfileConfig {
    #[must_use]
    pub fn effective_max_output_tokens(&self) -> Option<u64> {
        self.request_defaults.max_output_tokens.or_else(|| {
            self.catalog.as_ref().and_then(|catalog| catalog.snapshot.output_limit_tokens)
        })
    }

    #[must_use]
    pub fn output_limit_status(&self) -> ModelProfileOutputLimitStatus {
        if self.effective_max_output_tokens().is_some_and(|value| value > 0) {
            ModelProfileOutputLimitStatus::Configured
        } else {
            ModelProfileOutputLimitStatus::NeedsOutputLimitConfiguration
        }
    }
}

#[cfg(test)]
mod tests {
    use serde_json::json;

    use super::{DEFAULT_MODEL_CONTEXT_WINDOW_TOKENS, ModelContextWindowConfig};

    #[test]
    fn effective_window_uses_the_frozen_precedence() {
        let config = ModelContextWindowConfig {
            catalog_window_tokens: Some(128_000),
            user_override_window_tokens: Some(64_000),
            user_override_revision: 3,
            runtime_corrected_window_tokens: Some(32_000),
            runtime_correction_basis: None,
            runtime_effective_window_tokens: 32_000,
            summary_length_mode: None,
            historical_snapshot_max_tokens: 1_024,
            compaction_threshold_percent: None,
        };

        assert_eq!(config.effective_window_tokens(true), 32_000);
        assert_eq!(config.effective_window_tokens(false), 64_000);

        let fallback = ModelContextWindowConfig {
            catalog_window_tokens: None,
            user_override_window_tokens: None,
            runtime_corrected_window_tokens: None,
            runtime_effective_window_tokens: DEFAULT_MODEL_CONTEXT_WINDOW_TOKENS,
            ..config
        };
        assert_eq!(fallback.effective_window_tokens(false), DEFAULT_MODEL_CONTEXT_WINDOW_TOKENS);
    }

    #[test]
    fn automatic_background_targets_have_a_floor_and_soft_ceiling() {
        assert_eq!(super::automatic_summary_tokens(64_000), 3_000);
        assert_eq!(super::automatic_summary_tokens(128_000), 3_840);
        assert_eq!(super::automatic_summary_tokens(540_000), 12_000);
        assert_eq!(super::automatic_summary_tokens(u64::MAX), 12_000);
    }

    #[test]
    fn compaction_defaults_follow_a_window_correction_and_keep_explicit_targets() {
        let old = json!({"catalog_window_tokens":128000,"user_override_window_tokens":null,
            "user_override_revision":0,"runtime_corrected_window_tokens":null,"runtime_correction_basis":null,
            "runtime_effective_window_tokens":128000,"historical_snapshot_max_tokens":1024});
        let mut config: ModelContextWindowConfig =
            serde_json::from_value(old).expect("valid compaction fixture and receipt");
        assert_eq!(config.summary_target_tokens(), 3840);
        config.runtime_effective_window_tokens = 64_000;
        assert_eq!(config.summary_target_tokens(), 3000);
        config.historical_snapshot_max_tokens = 8192;
        assert_eq!(config.summary_target_tokens(), 8192);
        assert_eq!(config.summary_target_for_window(32_000), 8192);
        config.summary_length_mode = Some(super::SummaryLengthMode::Custom);
        config.historical_snapshot_max_tokens = 1024;
        let stored = serde_json::to_value(config).expect("valid compaction fixture and receipt");
        assert_eq!(
            serde_json::from_value::<ModelContextWindowConfig>(stored)
                .expect("valid compaction fixture and receipt")
                .summary_target_tokens(),
            1024
        );
    }

    #[test]
    fn context_window_contract_rejects_unknown_fields() {
        let value = json!({
            "catalog_window_tokens": 128000,
            "user_override_window_tokens": null,
            "user_override_revision": 0,
            "runtime_corrected_window_tokens": null,
            "runtime_correction_basis": null,
            "runtime_effective_window_tokens": 128000,
            "historical_snapshot_max_tokens": 1024,
            "unknown": true
        });
        assert!(serde_json::from_value::<ModelContextWindowConfig>(value).is_err());
    }

    #[test]
    fn compaction_threshold_tokens_clamps_to_min_25_percent_and_preserves_default_85() {
        assert_eq!(super::compaction_threshold_tokens(1_000_000, 25), 250_000);
        assert_eq!(super::compaction_threshold_tokens(1_000_000, 10), 250_000);
        assert_eq!(super::compaction_threshold_tokens(1_000_000, 85), 850_000);
    }
}

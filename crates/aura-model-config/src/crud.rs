use aura_domain_common::{EndpointId, ModelProfileId, ProviderId, Revision, UtcTimestamp};
use aura_model_domain::{
    ChatOutputTokenField, ChatOutputTokenFieldAlias, CreateModelEndpointInput,
    CreateModelProviderInput, DeleteModelConfigResult, EndpointCompatibilityOverrides,
    EndpointSlug, ModelApiFormat, ModelEndpointConfig, ModelProviderSource, ModelRegistryConfig,
    ModelRequestDefaults, ProviderSlug, UpdateModelEndpointInput, normalize_slug_stem,
    suffix_slug_for_collision,
};

use crate::{ModelConfigError, endpoint_fingerprint};

#[derive(Clone, Debug, Eq, PartialEq)]
pub enum LearnChatOutputTokenFieldAliasResult {
    Learned(ChatOutputTokenFieldAlias),
    AlreadyPresent(ChatOutputTokenFieldAlias),
}

#[derive(Clone, Debug, PartialEq)]
pub struct UpdateModelProfileInput {
    pub model_profile_id: ModelProfileId,
    pub display_name: String,
    pub notes: Option<String>,
    pub enabled: bool,
    pub request_defaults: ModelRequestDefaults,
    pub historical_snapshot_max_tokens: u64,
    pub summary_length_mode: Option<aura_model_domain::SummaryLengthMode>,
    pub compaction_threshold_percent: Option<u8>,
}

impl From<aura_model_domain::ModelProfileUpdateRequest> for UpdateModelProfileInput {
    fn from(request: aura_model_domain::ModelProfileUpdateRequest) -> Self {
        Self {
            model_profile_id: request.model_profile_id,
            display_name: request.display_name,
            notes: request.notes,
            enabled: request.enabled,
            request_defaults: request.request_defaults,
            historical_snapshot_max_tokens: request.historical_snapshot_max_tokens,
            summary_length_mode: request.summary_length_mode,
            compaction_threshold_percent: request.compaction_threshold_percent,
        }
    }
}

pub fn learn_chat_output_token_field_alias(
    registry: &mut ModelRegistryConfig,
    endpoint_id: EndpointId,
    provider_model_name: &str,
    configured_field: ChatOutputTokenField,
    effective_field: ChatOutputTokenField,
    learned_from_transport_attempt_id: aura_domain_common::TransportAttemptId,
    learned_at: UtcTimestamp,
) -> Result<LearnChatOutputTokenFieldAliasResult, ModelConfigError> {
    if configured_field == effective_field {
        return Err(ModelConfigError::InvalidOutputTokenFieldAlias);
    }
    let profile = registry
        .models
        .values()
        .find(|profile| {
            profile.endpoint_id == endpoint_id && profile.provider_model_name == provider_model_name
        })
        .ok_or_else(|| ModelConfigError::OutputTokenAliasProfileNotFound {
            endpoint_id,
            provider_model_name: provider_model_name.to_owned(),
        })?;
    let endpoint = registry
        .endpoints
        .get_mut(&endpoint_id)
        .ok_or(ModelConfigError::EndpointIdNotFound(endpoint_id))?;
    if endpoint.api_format != ModelApiFormat::OpenAiChatCompletions {
        return Err(ModelConfigError::OutputTokenAliasFormatMismatch(endpoint_id));
    }
    let actual_configured_field = profile
        .request_defaults
        .chat_output_token_field
        .or(endpoint.chat_output_token_field)
        .ok_or(ModelConfigError::OutputTokenAliasConfiguredFieldMissing(endpoint_id))?;
    if actual_configured_field != configured_field {
        return Err(ModelConfigError::OutputTokenAliasConfiguredFieldChanged(endpoint_id));
    }

    if let Some(existing) = endpoint
        .compatibility
        .as_ref()
        .and_then(|compatibility| {
            compatibility
                .output_token_field_aliases
                .iter()
                .find(|alias| alias.provider_model_name == provider_model_name)
        })
        .cloned()
    {
        if existing.configured_field == configured_field
            && existing.effective_field == effective_field
        {
            return Ok(LearnChatOutputTokenFieldAliasResult::AlreadyPresent(existing));
        }
        return Err(ModelConfigError::OutputTokenFieldAliasConflict {
            endpoint_id,
            provider_model_name: provider_model_name.to_owned(),
        });
    }

    let fingerprint = endpoint_fingerprint(endpoint)?;
    let alias = ChatOutputTokenFieldAlias {
        provider_model_name: provider_model_name.to_owned(),
        configured_field,
        effective_field,
        learned_at,
        learned_from_transport_attempt_id,
    };
    let compatibility =
        endpoint.compatibility.get_or_insert_with(|| EndpointCompatibilityOverrides {
            endpoint_fingerprint: fingerprint.clone(),
            unsupported_parameters: Default::default(),
            unsupported_features: Default::default(),
            output_token_field_aliases: Vec::new(),
            learned_at: Some(learned_at),
        });
    if compatibility.endpoint_fingerprint != fingerprint {
        return Err(ModelConfigError::OutputTokenAliasEndpointFingerprintChanged(endpoint_id));
    }
    compatibility.output_token_field_aliases.push(alias.clone());
    compatibility.output_token_field_aliases.sort_by(|left, right| {
        left.provider_model_name.as_bytes().cmp(right.provider_model_name.as_bytes())
    });
    compatibility.learned_at = Some(learned_at);
    endpoint.updated_at = learned_at;
    Ok(LearnChatOutputTokenFieldAliasResult::Learned(alias))
}

pub fn create_provider(
    registry: &mut ModelRegistryConfig,
    input: CreateModelProviderInput,
    created_at: UtcTimestamp,
) -> Result<ProviderId, ModelConfigError> {
    let provider_id = ProviderId::new();
    let preferred = match &input.source {
        ModelProviderSource::ModelsDev { catalog_provider_id } => catalog_provider_id,
        ModelProviderSource::Custom { catalog_provider_id: Some(catalog_provider_id) } => {
            catalog_provider_id
        }
        ModelProviderSource::Custom { catalog_provider_id: None } => &input.display_name,
    };
    let stem = normalize_slug_stem(preferred, "provider");
    let slug = allocate_provider_slug(registry, &stem, provider_id)?;
    registry.providers.insert(
        provider_id,
        aura_model_domain::ModelProviderConfig {
            id: provider_id,
            display_name: input.display_name,
            slug,
            source: input.source,
            endpoint_order: Vec::new(),
            created_at,
            updated_at: created_at,
            default_endpoint_id: None,
            backup_endpoint_ids: vec![],
            upload_limit_mib_per_minute:
                aura_model_domain::DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE,
        },
    );
    registry.provider_order.push(provider_id);
    Ok(provider_id)
}

pub fn rename_provider(
    registry: &mut ModelRegistryConfig,
    provider_id: ProviderId,
    display_name: String,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    let provider = registry
        .providers
        .get_mut(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?;
    provider.display_name = display_name;
    provider.updated_at = updated_at;
    Ok(())
}

/// Which
/// of the provider's own connections its models use, and which stand in, in order, when the one used
/// fails before answering. Each connection is named once, and only this provider's.
pub fn set_provider_connections(
    registry: &mut ModelRegistryConfig,
    provider_id: ProviderId,
    default_endpoint_id: Option<EndpointId>,
    backup_endpoint_ids: Vec<EndpointId>,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    let own = |id: &EndpointId| {
        registry.endpoints.get(id).is_some_and(|endpoint| endpoint.provider_id == provider_id)
    };
    let mut named = default_endpoint_id.into_iter().chain(backup_endpoint_ids.iter().copied());
    let mut seen = std::collections::BTreeSet::new();
    if !named.all(|id| own(&id) && seen.insert(id)) {
        return Err(ModelConfigError::InvalidProviderConnections(provider_id));
    }
    let provider = registry
        .providers
        .get_mut(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?;
    provider.default_endpoint_id = default_endpoint_id;
    provider.backup_endpoint_ids = backup_endpoint_ids;
    provider.updated_at = updated_at;
    Ok(())
}

/// Updates the per-60-second upload byte ceiling (in MiB) for one provider.
pub fn set_provider_upload_limit(
    registry: &mut ModelRegistryConfig,
    provider_id: ProviderId,
    upload_limit_mib_per_minute: u32,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    if !(aura_model_domain::MIN_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE
        ..=aura_model_domain::MAX_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE)
        .contains(&upload_limit_mib_per_minute)
    {
        return Err(ModelConfigError::InvalidProviderUploadLimit {
            provider_id,
            value: upload_limit_mib_per_minute,
        });
    }
    let provider = registry
        .providers
        .get_mut(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?;
    provider.upload_limit_mib_per_minute = upload_limit_mib_per_minute;
    provider.updated_at = updated_at;
    Ok(())
}

pub fn create_endpoint(
    registry: &mut ModelRegistryConfig,
    input: CreateModelEndpointInput,
    created_at: UtcTimestamp,
) -> Result<EndpointId, ModelConfigError> {
    if !registry.providers.contains_key(&input.provider_id) {
        return Err(ModelConfigError::ProviderNotFoundById(input.provider_id));
    }
    let endpoint_id = EndpointId::new();
    let stem = normalize_slug_stem(&input.display_name, "endpoint");
    let slug = allocate_endpoint_slug(registry, input.provider_id, &stem, endpoint_id)?;
    registry.endpoints.insert(
        endpoint_id,
        ModelEndpointConfig {
            id: endpoint_id,
            revision: Revision::INITIAL,
            provider_id: input.provider_id,
            display_name: input.display_name,
            slug,
            api_format: input.api_format,
            base_url: input.base_url,
            discovery_mode: input.discovery_mode,
            chat_output_token_field: input.chat_output_token_field,
            chat_instruction_role: input.chat_instruction_role,
            auth_scheme: input.auth_scheme,
            openai_organization_id: input.openai_organization_id,
            openai_project_id: input.openai_project_id,
            anthropic_workspace_id: input.anthropic_workspace_id,
            timeouts: input.timeouts,
            max_parallel_model_requests: input.max_parallel_model_requests,
            model_order: Vec::new(),
            compatibility: None,
            created_at,
            updated_at: created_at,
        },
    );
    registry
        .providers
        .get_mut(&input.provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(input.provider_id))?
        .endpoint_order
        .push(endpoint_id);
    Ok(endpoint_id)
}

pub fn update_endpoint(
    registry: &mut ModelRegistryConfig,
    input: UpdateModelEndpointInput,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    let endpoint = registry
        .endpoints
        .get_mut(&input.endpoint_id)
        .ok_or(ModelConfigError::EndpointIdNotFound(input.endpoint_id))?;
    let old_fingerprint = endpoint_fingerprint(endpoint)?;
    endpoint.display_name = input.display_name;
    endpoint.api_format = input.api_format;
    endpoint.base_url = input.base_url;
    endpoint.discovery_mode = input.discovery_mode;
    endpoint.chat_output_token_field = input.chat_output_token_field;
    endpoint.chat_instruction_role = input.chat_instruction_role;
    endpoint.auth_scheme = input.auth_scheme;
    endpoint.openai_organization_id = input.openai_organization_id;
    endpoint.openai_project_id = input.openai_project_id;
    endpoint.anthropic_workspace_id = input.anthropic_workspace_id;
    endpoint.timeouts = input.timeouts;
    endpoint.max_parallel_model_requests = input.max_parallel_model_requests;
    endpoint.updated_at = updated_at;
    if endpoint_fingerprint(endpoint)? != old_fingerprint {
        endpoint.compatibility = None;
        for model in
            registry.models.values_mut().filter(|model| model.endpoint_id == input.endpoint_id)
        {
            model.context.runtime_corrected_window_tokens = None;
            model.context.runtime_correction_basis = None;
            model.context.runtime_effective_window_tokens =
                model.context.effective_window_tokens(false);
            model.updated_at = updated_at;
        }
    }
    Ok(())
}

pub fn rename_model_profile(
    registry: &mut ModelRegistryConfig,
    model_profile_id: ModelProfileId,
    display_name: String,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    let model = registry
        .models
        .get_mut(&model_profile_id)
        .ok_or(ModelConfigError::ProfileNotFound(model_profile_id))?;
    model.display_name = display_name;
    model.updated_at = updated_at;
    Ok(())
}

pub fn update_model_profile(
    registry: &mut ModelRegistryConfig,
    input: UpdateModelProfileInput,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    if input.historical_snapshot_max_tokens == 0 {
        return Err(ModelConfigError::InvalidHistoricalSnapshotLimit);
    }
    if let Some(percent) = input.compaction_threshold_percent
        && !(aura_model_domain::MIN_COMPACTION_THRESHOLD_PERCENT
            ..=aura_model_domain::MAX_COMPACTION_THRESHOLD_PERCENT)
            .contains(&percent)
    {
        return Err(ModelConfigError::InvalidCompactionThreshold { percent });
    }
    let (endpoint_id, provider_model_name, previous_output_token_field, window_tokens) = registry
        .models
        .get(&input.model_profile_id)
        .map(|model| {
            (
                model.endpoint_id,
                model.provider_model_name.clone(),
                model.request_defaults.chat_output_token_field,
                model.context.runtime_effective_window_tokens,
            )
        })
        .ok_or(ModelConfigError::ProfileNotFound(input.model_profile_id))?;
    if let Some(max_output_tokens) = input.request_defaults.max_output_tokens {
        let limit_tokens = aura_model_domain::max_output_tokens_limit_for_window(window_tokens);
        if max_output_tokens > limit_tokens {
            return Err(ModelConfigError::OutputLimitExceedsWindowShare {
                max_output_tokens,
                window_tokens,
                limit_tokens,
            });
        }
    }
    let configured_output_token_field_changed =
        previous_output_token_field != input.request_defaults.chat_output_token_field;
    let model = registry
        .models
        .get_mut(&input.model_profile_id)
        .ok_or(ModelConfigError::ProfileNotFound(input.model_profile_id))?;
    model.display_name = input.display_name;
    model.notes = normalize_model_notes(input.notes)?;
    model.enabled = input.enabled;
    model.request_defaults = input.request_defaults;
    model.context.compaction_threshold_percent = input
        .compaction_threshold_percent
        .filter(|&percent| percent != aura_model_domain::DEFAULT_COMPACTION_THRESHOLD_PERCENT);
    if let Some(mode) = input.summary_length_mode {
        model.context.historical_snapshot_max_tokens = match mode {
            aura_model_domain::SummaryLengthMode::Auto => 1_024,
            aura_model_domain::SummaryLengthMode::Custom => input.historical_snapshot_max_tokens,
        };
        // Legacy profiles already express auto and non-default custom targets without an override.
        model.context.summary_length_mode = (mode == aura_model_domain::SummaryLengthMode::Custom
            && input.historical_snapshot_max_tokens == 1_024)
            .then_some(mode);
    } else if model.context.historical_snapshot_max_tokens != input.historical_snapshot_max_tokens {
        model.context.historical_snapshot_max_tokens = input.historical_snapshot_max_tokens;
        model.context.summary_length_mode = None;
    }
    model.updated_at = updated_at;
    if configured_output_token_field_changed {
        let endpoint = registry
            .endpoints
            .get_mut(&endpoint_id)
            .ok_or(ModelConfigError::EndpointIdNotFound(endpoint_id))?;
        if let Some(compatibility) = endpoint.compatibility.as_mut() {
            let previous_len = compatibility.output_token_field_aliases.len();
            compatibility
                .output_token_field_aliases
                .retain(|alias| alias.provider_model_name != provider_model_name);
            if compatibility.output_token_field_aliases.len() != previous_len {
                endpoint.updated_at = updated_at;
                if compatibility.unsupported_parameters.is_empty()
                    && compatibility.unsupported_features.is_empty()
                    && compatibility.output_token_field_aliases.is_empty()
                {
                    endpoint.compatibility = None;
                }
            }
        }
    }
    Ok(())
}

pub fn normalize_model_notes(notes: Option<String>) -> Result<Option<String>, ModelConfigError> {
    let Some(notes) = notes else {
        return Ok(None);
    };
    let normalized = notes.replace("\r\n", "\n").replace('\r', "\n");
    if normalized.len() > 4_096 {
        return Err(ModelConfigError::ModelNotesTooLarge);
    }
    if normalized.chars().any(|character| {
        matches!(character, '\u{0000}'..='\u{0008}' | '\u{000b}'..='\u{001f}' | '\u{007f}')
    }) {
        return Err(ModelConfigError::ModelNotesInvalidCharacter);
    }
    if normalized.chars().all(char::is_whitespace) { Ok(None) } else { Ok(Some(normalized)) }
}

fn allocate_provider_slug(
    registry: &ModelRegistryConfig,
    stem: &str,
    provider_id: ProviderId,
) -> Result<ProviderSlug, ModelConfigError> {
    if !registry.providers.values().any(|provider| provider.slug.as_str() == stem) {
        return stem.parse().map_err(|_| {
            ModelConfigError::InternalInvariant("generated provider slug is invalid")
        });
    }
    suffix_slug_for_collision(stem, &provider_id.ulid().to_string())
        .parse()
        .map_err(|_| ModelConfigError::InternalInvariant("generated provider slug is invalid"))
}

fn allocate_endpoint_slug(
    registry: &ModelRegistryConfig,
    provider_id: ProviderId,
    stem: &str,
    endpoint_id: EndpointId,
) -> Result<EndpointSlug, ModelConfigError> {
    let collision = registry
        .providers
        .get(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?
        .endpoint_order
        .iter()
        .filter_map(|id| registry.endpoints.get(id))
        .any(|endpoint| endpoint.slug.as_str() == stem);
    let slug = if collision {
        suffix_slug_for_collision(stem, &endpoint_id.ulid().to_string())
    } else {
        stem.to_owned()
    };
    slug.parse()
        .map_err(|_| ModelConfigError::InternalInvariant("generated endpoint slug is invalid"))
}

pub fn reset_endpoint_compatibility(
    registry: &mut ModelRegistryConfig,
    endpoint_id: EndpointId,
    updated_at: UtcTimestamp,
) -> Result<Option<EndpointCompatibilityOverrides>, ModelConfigError> {
    let endpoint = registry
        .endpoints
        .get_mut(&endpoint_id)
        .ok_or(ModelConfigError::EndpointIdNotFound(endpoint_id))?;
    let previous = endpoint.compatibility.take();
    if previous.is_some() {
        endpoint.updated_at = updated_at;
    }
    Ok(previous)
}

pub fn set_model_subagent_availability(
    registry: &mut ModelRegistryConfig,
    model_profile_id: ModelProfileId,
    available: bool,
    updated_at: UtcTimestamp,
) -> Result<(), ModelConfigError> {
    let model = registry
        .models
        .get_mut(&model_profile_id)
        .ok_or(ModelConfigError::ProfileNotFound(model_profile_id))?;
    if available && model.effective_max_output_tokens().is_none_or(|value| value == 0) {
        return Err(ModelConfigError::OutputLimitConfigurationRequired(model_profile_id));
    }
    model.available_for_subagents = available;
    model.updated_at = updated_at;
    Ok(())
}

/// What a provider-wide change of sub-agent use did: the models it changed, and the models it
/// left as they were because a sub-agent's model needs an output limit they do not have.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProviderSubagentChange {
    pub changed: Vec<ModelProfileId>,
    pub skipped: Vec<ModelProfileId>,
}

pub fn set_provider_current_models_subagent_availability(
    registry: &mut ModelRegistryConfig,
    provider_id: ProviderId,
    available: bool,
    updated_at: UtcTimestamp,
) -> Result<ProviderSubagentChange, ModelConfigError> {
    let endpoint_ids = registry
        .providers
        .get(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?
        .endpoint_order
        .clone();
    let model_ids = endpoint_ids
        .iter()
        .map(|endpoint_id| {
            registry
                .endpoints
                .get(endpoint_id)
                .ok_or(ModelConfigError::EndpointIdNotFound(*endpoint_id))
                .map(|endpoint| endpoint.model_order.clone())
        })
        .collect::<Result<Vec<_>, _>>()?
        .into_iter()
        .flatten()
        .collect::<Vec<_>>();
    let mut done = ProviderSubagentChange::default();
    for model_id in model_ids {
        let model = registry
            .models
            .get_mut(&model_id)
            .ok_or(ModelConfigError::ProfileNotFound(model_id))?;
        if model.available_for_subagents == available {
            continue;
        }
        // Allowing the whole provider skips a model without an output limit, which the
        // single-model change refuses; the others still change.
        if available && model.effective_max_output_tokens().is_none_or(|value| value == 0) {
            done.skipped.push(model_id);
            continue;
        }
        model.available_for_subagents = available;
        model.updated_at = updated_at;
        done.changed.push(model_id);
    }
    done.changed.sort_unstable();
    done.skipped.sort_unstable();
    Ok(done)
}

pub fn delete_model_profile(
    registry: &mut ModelRegistryConfig,
    model_profile_id: ModelProfileId,
) -> Result<DeleteModelConfigResult, ModelConfigError> {
    let model = registry
        .models
        .remove(&model_profile_id)
        .ok_or(ModelConfigError::ProfileNotFound(model_profile_id))?;
    registry
        .endpoints
        .get_mut(&model.endpoint_id)
        .ok_or(ModelConfigError::EndpointIdNotFound(model.endpoint_id))?
        .model_order
        .retain(|id| *id != model_profile_id);
    Ok(DeleteModelConfigResult {
        deleted_provider_ids: Vec::new(),
        deleted_endpoint_ids: Vec::new(),
        deleted_model_profile_ids: vec![model_profile_id],
    })
}

pub fn delete_endpoint(
    registry: &mut ModelRegistryConfig,
    endpoint_id: EndpointId,
) -> Result<DeleteModelConfigResult, ModelConfigError> {
    let endpoint = registry
        .endpoints
        .remove(&endpoint_id)
        .ok_or(ModelConfigError::EndpointIdNotFound(endpoint_id))?;
    let provider = registry
        .providers
        .get_mut(&endpoint.provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(endpoint.provider_id))?;
    provider.endpoint_order.retain(|id| *id != endpoint_id);
    // A deleted connection is no one's default or backup.
    if provider.default_endpoint_id == Some(endpoint_id) {
        provider.default_endpoint_id = None;
    }
    provider.backup_endpoint_ids.retain(|id| *id != endpoint_id);
    for model_id in &endpoint.model_order {
        registry.models.remove(model_id);
    }
    Ok(DeleteModelConfigResult {
        deleted_provider_ids: Vec::new(),
        deleted_endpoint_ids: vec![endpoint_id],
        deleted_model_profile_ids: endpoint.model_order,
    })
}

pub fn delete_provider(
    registry: &mut ModelRegistryConfig,
    provider_id: ProviderId,
) -> Result<DeleteModelConfigResult, ModelConfigError> {
    let provider = registry
        .providers
        .remove(&provider_id)
        .ok_or(ModelConfigError::ProviderNotFoundById(provider_id))?;
    registry.provider_order.retain(|id| *id != provider_id);
    let mut deleted_model_profile_ids = Vec::new();
    for endpoint_id in &provider.endpoint_order {
        let endpoint = registry
            .endpoints
            .remove(endpoint_id)
            .ok_or(ModelConfigError::EndpointIdNotFound(*endpoint_id))?;
        for model_id in &endpoint.model_order {
            registry.models.remove(model_id);
        }
        deleted_model_profile_ids.extend(endpoint.model_order);
    }
    Ok(DeleteModelConfigResult {
        deleted_provider_ids: vec![provider_id],
        deleted_endpoint_ids: provider.endpoint_order,
        deleted_model_profile_ids,
    })
}

#[cfg(test)]
mod upload_limit_tests {
    use super::*;
    use aura_model_domain::{
        DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE, ModelProviderConfig, ModelProviderSource,
    };

    #[test]
    fn provider_upload_limit_defaults_to_128_persists_independently_and_validates_range() {
        let now = UtcTimestamp::now();
        let mut registry = ModelRegistryConfig::default();
        let p1 = create_provider(
            &mut registry,
            CreateModelProviderInput {
                display_name: "DeepSeek".to_owned(),
                source: ModelProviderSource::Custom { catalog_provider_id: None },
            },
            now,
        )
        .expect("p1");
        let p2 = create_provider(
            &mut registry,
            CreateModelProviderInput {
                display_name: "OpenAI".to_owned(),
                source: ModelProviderSource::Custom { catalog_provider_id: None },
            },
            now,
        )
        .expect("p2");

        assert_eq!(
            registry.providers[&p1].upload_limit_mib_per_minute,
            DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE
        );
        assert_eq!(
            registry.providers[&p2].upload_limit_mib_per_minute,
            DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE
        );

        set_provider_upload_limit(&mut registry, p1, 256, now).expect("update p1");
        assert_eq!(registry.providers[&p1].upload_limit_mib_per_minute, 256);
        assert_eq!(registry.providers[&p2].upload_limit_mib_per_minute, 128);

        assert!(matches!(
            set_provider_upload_limit(&mut registry, p1, 8, now),
            Err(ModelConfigError::InvalidProviderUploadLimit { value: 8, .. })
        ));
        assert!(matches!(
            set_provider_upload_limit(&mut registry, p1, 8192, now),
            Err(ModelConfigError::InvalidProviderUploadLimit { value: 8192, .. })
        ));

        // Legacy serialized provider JSON without upload_limit_mib_per_minute deserializes to 128.
        let mut value = serde_json::to_value(&registry.providers[&p2]).expect("serialize p2");
        assert!(value.get("upload_limit_mib_per_minute").is_none());
        let decoded: ModelProviderConfig =
            serde_json::from_value(value.take()).expect("deserialize legacy");
        assert_eq!(decoded.upload_limit_mib_per_minute, 128);
    }
}

#[cfg(test)]
mod compaction_and_output_cap_tests {
    use super::*;
    use aura_model_domain::{
        DEFAULT_COMPACTION_THRESHOLD_PERCENT, EndpointAuthScheme, ModelContextWindowConfig,
        ModelDiscoveryMode, ModelEndpointTimeouts, ModelProfileConfig, ModelProfileOrigin,
        ModelProviderSource,
    };

    fn fixture_registry(
        window: u64,
        max_output: Option<u64>,
    ) -> (ModelRegistryConfig, ModelProfileId) {
        let now = UtcTimestamp::now();
        let mut registry = ModelRegistryConfig::default();
        let provider_id = create_provider(
            &mut registry,
            CreateModelProviderInput {
                display_name: "Test".to_owned(),
                source: ModelProviderSource::Custom { catalog_provider_id: None },
            },
            now,
        )
        .expect("provider");
        let endpoint_id = create_endpoint(
            &mut registry,
            CreateModelEndpointInput {
                provider_id,
                display_name: "Primary".to_owned(),
                api_format: ModelApiFormat::OpenAiResponses,
                base_url: "https://example.invalid/v1".to_owned(),
                discovery_mode: ModelDiscoveryMode::Disabled,
                chat_output_token_field: None,
                chat_instruction_role: None,
                auth_scheme: EndpointAuthScheme::OpenAiBearerApiKey,
                openai_organization_id: None,
                openai_project_id: None,
                anthropic_workspace_id: None,
                timeouts: ModelEndpointTimeouts {
                    connect_ms: 10_000,
                    first_event_ms: 30_000,
                    stream_idle_ms: 30_000,
                    total_ms: Some(120_000),
                },
                max_parallel_model_requests: 1,
            },
            now,
        )
        .expect("endpoint");
        let profile_id = ModelProfileId::new();
        registry.endpoints.get_mut(&endpoint_id).expect("ep").model_order.push(profile_id);
        registry.models.insert(
            profile_id,
            ModelProfileConfig {
                id: profile_id,
                revision: Revision::INITIAL,
                endpoint_id,
                provider_model_name: "test-model".to_owned(),
                display_name: "Test Model".to_owned(),
                origin: ModelProfileOrigin::Manual,
                notes: None,
                enabled: true,
                available_for_subagents: false,
                catalog: None,
                request_defaults: ModelRequestDefaults {
                    max_output_tokens: max_output,
                    ..Default::default()
                },
                context: ModelContextWindowConfig {
                    catalog_window_tokens: Some(window),
                    user_override_window_tokens: None,
                    user_override_revision: 0,
                    runtime_corrected_window_tokens: None,
                    runtime_correction_basis: None,
                    runtime_effective_window_tokens: window,
                    historical_snapshot_max_tokens: 1_024,
                    summary_length_mode: None,
                    compaction_threshold_percent: None,
                },
                created_at: now,
                updated_at: now,
            },
        );
        (registry, profile_id)
    }

    #[test]
    fn update_and_window_shrink_reject_max_output_above_eighty_percent() {
        let now = UtcTimestamp::now();
        let (mut registry, profile_id) = fixture_registry(100_000, Some(64_000));
        let err = update_model_profile(
            &mut registry,
            UpdateModelProfileInput {
                model_profile_id: profile_id,
                display_name: "Test Model".to_owned(),
                notes: None,
                enabled: true,
                request_defaults: ModelRequestDefaults {
                    max_output_tokens: Some(80_001),
                    ..Default::default()
                },
                historical_snapshot_max_tokens: 1_024,
                summary_length_mode: None,
                compaction_threshold_percent: None,
            },
            now,
        )
        .expect_err("over 80% must fail");
        assert!(matches!(
            err,
            ModelConfigError::OutputLimitExceedsWindowShare {
                max_output_tokens: 80_001,
                window_tokens: 100_000,
                limit_tokens: 80_000,
            }
        ));

        let shrink_err =
            crate::set_user_context_window(&mut registry, profile_id, Some(70_000), now)
                .expect_err("shrink below max_output/0.8 must fail");
        assert!(matches!(
            shrink_err,
            ModelConfigError::OutputLimitExceedsWindowShare {
                max_output_tokens: 64_000,
                window_tokens: 70_000,
                limit_tokens: 56_000,
            }
        ));
    }

    #[test]
    fn compaction_threshold_validates_bounds_and_defaults_to_85() {
        let now = UtcTimestamp::now();
        let (mut registry, profile_id) = fixture_registry(100_000, Some(32_000));
        assert_eq!(
            registry.models[&profile_id].context.effective_compaction_threshold_percent(),
            DEFAULT_COMPACTION_THRESHOLD_PERCENT
        );
        for bad in [24_u8, 96_u8] {
            let err = update_model_profile(
                &mut registry,
                UpdateModelProfileInput {
                    model_profile_id: profile_id,
                    display_name: "Test Model".to_owned(),
                    notes: None,
                    enabled: true,
                    request_defaults: ModelRequestDefaults {
                        max_output_tokens: Some(32_000),
                        ..Default::default()
                    },
                    historical_snapshot_max_tokens: 1_024,
                    summary_length_mode: None,
                    compaction_threshold_percent: Some(bad),
                },
                now,
            )
            .expect_err("out-of-range threshold must fail");
            assert!(matches!(
                err,
                ModelConfigError::InvalidCompactionThreshold { percent } if percent == bad
            ));
        }

        for good in [25_u8, 90_u8] {
            update_model_profile(
                &mut registry,
                UpdateModelProfileInput {
                    model_profile_id: profile_id,
                    display_name: "Test Model".to_owned(),
                    notes: None,
                    enabled: true,
                    request_defaults: ModelRequestDefaults {
                        max_output_tokens: Some(32_000),
                        ..Default::default()
                    },
                    historical_snapshot_max_tokens: 1_024,
                    summary_length_mode: None,
                    compaction_threshold_percent: Some(good),
                },
                now,
            )
            .expect("valid threshold");
            assert_eq!(
                registry.models[&profile_id].context.effective_compaction_threshold_percent(),
                good
            );
        }
    }

    #[test]
    fn legacy_registry_with_max_output_above_eighty_percent_still_loads() {
        let (registry, _) = fixture_registry(100_000, Some(95_000));
        crate::validate_model_registry(&registry).expect("legacy models.json must still load");
    }
}

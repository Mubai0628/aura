use std::collections::BTreeSet;

use aura_domain_common::{
    CommandInvocationId, ContentHash, ContentHashAlgorithm, CorrelationId, CredentialId,
    CredentialRevision, EndpointId, IpcChannelId, ModelAvailabilityTestId, ModelDiscoveryRunId,
    ModelProfileId, NetworkRequestId, Revision, RuntimeInstanceId, TransportAttemptId,
    UtcTimestamp, canonical_json_v1, canonical_json_v1_sha256,
};
use aura_model_domain::{CredentialBindingFingerprint, TransportOperationContext};
use aura_permission_domain::{
    CoreRequestGrant, NetworkByteLimits, NetworkDestinationPolicy, NetworkProtocolClass,
    NormalizedOrigin, RedirectPolicy,
};
use aura_security_contract::{InvocationIdentity, NetworkCallerKind, NetworkDestinationClass};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use thiserror::Error;

pub const CONFIGURATION_MANIFEST_SCHEMA_VERSION: u16 = 1;
pub const CONFIGURATION_REDIRECT_MAX_HOPS: u8 = 3;
pub const PROVIDER_TRANSPORT_GRANT_TTL_SECONDS: i64 = 30;

#[derive(Serialize)]
struct CanonicalHeaderEntry<'a> {
    name: String,
    value: &'a str,
}

pub fn canonical_non_secret_headers_hash(
    headers: &[(String, String)],
) -> Result<ContentHash, ProviderGrantContractError> {
    let mut entries = Vec::with_capacity(headers.len());
    for (name, value) in headers {
        let name = name.to_ascii_lowercase();
        if name.is_empty()
            || !name
                .bytes()
                .all(|byte| byte.is_ascii_lowercase() || byte.is_ascii_digit() || byte == b'-')
            || matches!(
                name.as_str(),
                "authorization" | "proxy-authorization" | "x-api-key" | "cookie" | "set-cookie"
            )
            || value.bytes().any(|byte| matches!(byte, b'\r' | b'\n'))
        {
            return Err(ProviderGrantContractError::Headers);
        }
        entries.push(CanonicalHeaderEntry { name, value });
    }
    entries.sort_unstable_by(|left, right| {
        left.name.cmp(&right.name).then_with(|| left.value.cmp(right.value))
    });
    canonical_json_v1_sha256(&entries).map_err(|_| ProviderGrantContractError::CanonicalJson)
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationOperationKind {
    ModelDiscovery,
    ModelAvailabilityTest,
    MemoryEmbedding,
    MemoryImport,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UserConfigurationActor {
    User,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum UserConfigurationSource {
    UserInterface,
    SavedEmbeddingSelection,
}

/// Trusted identity constructed by the Core settings command handler from an
/// authenticated Main channel. It intentionally cannot be deserialized.
#[derive(Clone, Debug, Eq, PartialEq, Serialize)]
pub struct UserConfigurationOperationIdentity {
    command_invocation_id: CommandInvocationId,
    correlation_id: CorrelationId,
    core_runtime_instance_id: RuntimeInstanceId,
    #[serde(skip_serializing_if = "Option::is_none")]
    authenticated_main_runtime_instance_id: Option<RuntimeInstanceId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    authenticated_channel_id: Option<IpcChannelId>,
    #[serde(skip_serializing_if = "Option::is_none")]
    embedding_selection_revision: Option<Revision>,
    actor: UserConfigurationActor,
    source: UserConfigurationSource,
    operation_kind: ConfigurationOperationKind,
    target_endpoint_id: EndpointId,
    config_revision: Revision,
    created_at: UtcTimestamp,
}

/// The trusted Core-side authority for one Provider transport request.
///
/// This type is intentionally Rust-only and cannot cross IPC or be synthesized
/// from Renderer-controlled JSON. Agent requests carry the P08-owned
/// `InvocationIdentity`; settings requests carry the identity that Core built
/// from the authenticated Main channel.
#[derive(Clone, Debug, PartialEq)]
pub enum ProviderTransportRequestAuthority {
    AgentModel(InvocationIdentity),
    UserConfiguration(UserConfigurationOperationIdentity),
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct AuthenticatedConfigurationChannelIdentity {
    pub core_runtime_instance_id: RuntimeInstanceId,
    pub authenticated_main_runtime_instance_id: RuntimeInstanceId,
    pub authenticated_channel_id: IpcChannelId,
}

impl UserConfigurationOperationIdentity {
    #[must_use]
    pub const fn from_authenticated_settings_command(
        command_invocation_id: CommandInvocationId,
        correlation_id: CorrelationId,
        channel: AuthenticatedConfigurationChannelIdentity,
        operation_kind: ConfigurationOperationKind,
        target_endpoint_id: EndpointId,
        config_revision: Revision,
        created_at: UtcTimestamp,
    ) -> Self {
        Self {
            command_invocation_id,
            correlation_id,
            core_runtime_instance_id: channel.core_runtime_instance_id,
            authenticated_main_runtime_instance_id: Some(
                channel.authenticated_main_runtime_instance_id,
            ),
            authenticated_channel_id: Some(channel.authenticated_channel_id),
            embedding_selection_revision: None,
            actor: UserConfigurationActor::User,
            source: UserConfigurationSource::UserInterface,
            operation_kind,
            target_endpoint_id,
            config_revision,
            created_at,
        }
    }

    /// A background embed request is authorized by the currently selected settings revision.
    pub fn from_saved_embedding_selection(
        correlation_id: CorrelationId,
        core_runtime_instance_id: RuntimeInstanceId,
        target_endpoint_id: EndpointId,
        config_revision: Revision,
        selection_revision: Revision,
    ) -> Self {
        Self {
            command_invocation_id: CommandInvocationId::new(),
            correlation_id,
            core_runtime_instance_id,
            authenticated_main_runtime_instance_id: None,
            authenticated_channel_id: None,
            embedding_selection_revision: Some(selection_revision),
            actor: UserConfigurationActor::User,
            source: UserConfigurationSource::SavedEmbeddingSelection,
            operation_kind: ConfigurationOperationKind::MemoryEmbedding,
            target_endpoint_id,
            config_revision,
            created_at: UtcTimestamp::now(),
        }
    }

    #[must_use]
    pub const fn command_invocation_id(&self) -> CommandInvocationId {
        self.command_invocation_id
    }

    #[must_use]
    pub const fn correlation_id(&self) -> CorrelationId {
        self.correlation_id
    }

    #[must_use]
    pub const fn operation_kind(&self) -> ConfigurationOperationKind {
        self.operation_kind
    }

    #[must_use]
    pub const fn target_endpoint_id(&self) -> EndpointId {
        self.target_endpoint_id
    }

    #[must_use]
    pub const fn config_revision(&self) -> Revision {
        self.config_revision
    }

    pub fn binding_hash(&self) -> Result<ContentHash, ProviderGrantContractError> {
        canonical_json_v1_sha256(self).map_err(|_| ProviderGrantContractError::CanonicalJson)
    }
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ConfigurationRequestPurpose {
    ModelDiscovery {
        model_discovery_run_id: ModelDiscoveryRunId,
    },
    ModelAvailabilityProbe {
        model_availability_test_id: ModelAvailabilityTestId,
        model_profile_id: ModelProfileId,
    },
    MemoryEmbedding {
        model_profile_id: ModelProfileId,
    },
    MemoryEmbeddingTarget {
        model: String,
    },
    MemoryImport {
        model_profile_id: ModelProfileId,
    },
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ConfigurationTransportLimitsV1 {
    pub max_request_body_bytes: u64,
    pub max_response_wire_bytes: u64,
    pub max_response_decompressed_bytes: u64,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub struct ModelDiscoveryOperationLimitsV1 {
    pub max_pages: u16,
    pub max_models: u32,
    pub max_aggregate_decompressed_bytes: u64,
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct ConfigurationTransportPolicyV1;

impl ConfigurationTransportPolicyV1 {
    const KIB: u64 = 1_024;
    const MIB: u64 = 1_024 * Self::KIB;

    pub const MODEL_DISCOVERY: ConfigurationTransportLimitsV1 = ConfigurationTransportLimitsV1 {
        max_request_body_bytes: 4 * Self::KIB,
        max_response_wire_bytes: 8 * Self::MIB,
        max_response_decompressed_bytes: 16 * Self::MIB,
    };
    pub const MODEL_AVAILABILITY_PROBE: ConfigurationTransportLimitsV1 =
        ConfigurationTransportLimitsV1 {
            max_request_body_bytes: 64 * Self::KIB,
            max_response_wire_bytes: Self::MIB,
            max_response_decompressed_bytes: 2 * Self::MIB,
        };
    pub const MEMORY_EMBEDDING: ConfigurationTransportLimitsV1 = ConfigurationTransportLimitsV1 {
        max_request_body_bytes: 64 * Self::KIB,
        max_response_wire_bytes: Self::MIB,
        max_response_decompressed_bytes: Self::MIB,
    };
    pub const MEMORY_IMPORT: ConfigurationTransportLimitsV1 = ConfigurationTransportLimitsV1 {
        max_request_body_bytes: 512 * Self::KIB,
        max_response_wire_bytes: 4 * Self::MIB,
        max_response_decompressed_bytes: 4 * Self::MIB,
    };

    pub const MODEL_DISCOVERY_OPERATION: ModelDiscoveryOperationLimitsV1 =
        ModelDiscoveryOperationLimitsV1 {
            max_pages: 16,
            max_models: 10_000,
            max_aggregate_decompressed_bytes: 32 * Self::MIB,
        };

    #[must_use]
    pub const fn limits_for(
        purpose: &ConfigurationRequestPurpose,
    ) -> ConfigurationTransportLimitsV1 {
        match purpose {
            ConfigurationRequestPurpose::ModelDiscovery { .. } => Self::MODEL_DISCOVERY,
            ConfigurationRequestPurpose::MemoryEmbedding { .. }
            | ConfigurationRequestPurpose::MemoryEmbeddingTarget { .. } => Self::MEMORY_EMBEDDING,
            ConfigurationRequestPurpose::MemoryImport { .. } => Self::MEMORY_IMPORT,
            ConfigurationRequestPurpose::ModelAvailabilityProbe { .. } => {
                Self::MODEL_AVAILABILITY_PROBE
            }
        }
    }

    #[must_use]
    pub const fn agent_model_response_limit_bytes(effective_max_output_tokens: u64) -> Option<u64> {
        if effective_max_output_tokens == 0 {
            return None;
        }
        let calculated =
            (8 * Self::MIB).saturating_add(effective_max_output_tokens.saturating_mul(256));
        let minimum = 32 * Self::MIB;
        let maximum = 128 * Self::MIB;
        Some(if calculated < minimum {
            minimum
        } else if calculated > maximum {
            maximum
        } else {
            calculated
        })
    }
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationRequestTargetV1 {
    pub method: String,
    pub origin: NormalizedOrigin,
    pub path_and_query: String,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationRequestCredentialBindingV1 {
    pub credential_id: CredentialId,
    pub credential_revision: CredentialRevision,
    pub credential_binding_fingerprint: CredentialBindingFingerprint,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationResponseMediaPolicyV1 {
    pub accepted_media_types: BTreeSet<String>,
    pub require_content_type: bool,
}

#[derive(Clone, Copy, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum ConfigurationRequestDataClass {
    ProtocolMetadata,
    SelectedMemoryText,
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ConfigurationOperationRequestManifestV1 {
    pub schema_version: u16,
    pub command_invocation_id: CommandInvocationId,
    pub correlation_id: CorrelationId,
    pub user_configuration_operation_identity_binding_hash: ContentHash,
    pub purpose: ConfigurationRequestPurpose,
    pub transport_attempt_id: TransportAttemptId,
    pub endpoint_id: EndpointId,
    pub models_config_revision: Revision,
    pub endpoint_security_fingerprint: ContentHash,
    pub target: ConfigurationRequestTargetV1,
    pub non_secret_headers_hash: ContentHash,
    pub request_body_hash: ContentHash,
    pub request_body_length: u64,
    pub credential_binding: Option<ConfigurationRequestCredentialBindingV1>,
    pub max_request_bytes: u64,
    pub max_response_bytes: u64,
    pub max_decompressed_response_bytes: u64,
    pub redirect_policy: RedirectPolicy,
    pub response_media_policy: ConfigurationResponseMediaPolicyV1,
    pub data_class: ConfigurationRequestDataClass,
}

impl ConfigurationOperationRequestManifestV1 {
    pub fn validate(
        &self,
        identity: &UserConfigurationOperationIdentity,
        operation_context: &TransportOperationContext,
    ) -> Result<(), ProviderGrantContractError> {
        if self.schema_version != CONFIGURATION_MANIFEST_SCHEMA_VERSION {
            return Err(ProviderGrantContractError::ManifestVersion);
        }
        if self.command_invocation_id != identity.command_invocation_id()
            || self.correlation_id != identity.correlation_id()
            || self.endpoint_id != identity.target_endpoint_id()
            || self.models_config_revision != identity.config_revision()
            || self.user_configuration_operation_identity_binding_hash != identity.binding_hash()?
        {
            return Err(ProviderGrantContractError::IdentityBinding);
        }
        validate_purpose(identity.operation_kind(), &self.purpose, operation_context)?;
        let is_embedding = self.purpose.is_embedding();
        if let TransportOperationContext::MemoryEmbedding {
            selection_revision, correlation_id, ..
        } = operation_context
            && (Some(*selection_revision) != identity.embedding_selection_revision
                || identity.source != UserConfigurationSource::SavedEmbeddingSelection
                || *correlation_id != identity.correlation_id())
        {
            return Err(ProviderGrantContractError::IdentityBinding);
        }
        if let TransportOperationContext::MemoryEmbeddingTarget {
            endpoint_id,
            model,
            selection_revision,
            correlation_id,
        } = operation_context
        {
            let source = if selection_revision.is_some() {
                UserConfigurationSource::SavedEmbeddingSelection
            } else {
                UserConfigurationSource::UserInterface
            };
            if *endpoint_id != self.endpoint_id
                || *selection_revision != identity.embedding_selection_revision
                || identity.source != source
                || *correlation_id != identity.correlation_id()
                || model.trim() != model
                || model.is_empty()
                || model.len() > 256
                || model.chars().any(char::is_control)
            {
                return Err(ProviderGrantContractError::IdentityBinding);
            }
        }
        if let TransportOperationContext::MemoryImport { correlation_id, .. } = operation_context
            && (identity.source != UserConfigurationSource::UserInterface
                || *correlation_id != identity.correlation_id())
        {
            return Err(ProviderGrantContractError::IdentityBinding);
        }
        if self.purpose.uses_selected_memory_text()
            != (self.data_class == ConfigurationRequestDataClass::SelectedMemoryText)
            || (is_embedding
                && (self.target.method != "POST"
                    || !self.target.path_and_query.ends_with("/embeddings")))
            || (self.purpose.is_memory_import() && self.target.method != "POST")
        {
            return Err(ProviderGrantContractError::PurposeContext);
        }
        validate_sha256(&self.user_configuration_operation_identity_binding_hash)?;
        validate_sha256(&self.non_secret_headers_hash)?;
        validate_sha256(&self.request_body_hash)?;
        if let Some(binding) = &self.credential_binding {
            validate_sha256(&binding.credential_binding_fingerprint.0)?;
        }
        self.target.validate()?;
        self.response_media_policy.validate()?;
        let required_limits = ConfigurationTransportPolicyV1::limits_for(&self.purpose);
        if self.max_request_bytes == 0
            || self.max_response_bytes == 0
            || self.max_decompressed_response_bytes == 0
            || self.request_body_length > self.max_request_bytes
            || self.max_request_bytes != required_limits.max_request_body_bytes
            || self.max_response_bytes != required_limits.max_response_wire_bytes
            || self.max_decompressed_response_bytes
                != required_limits.max_response_decompressed_bytes
        {
            return Err(ProviderGrantContractError::ByteLimits);
        }
        if self.redirect_policy != configuration_redirect_policy(identity.operation_kind()) {
            return Err(ProviderGrantContractError::RedirectPolicy);
        }
        Ok(())
    }

    pub fn canonical_bytes(&self) -> Result<Vec<u8>, ProviderGrantContractError> {
        canonical_json_v1(self).map_err(|_| ProviderGrantContractError::CanonicalJson)
    }

    pub fn manifest_hash(&self) -> Result<ContentHash, ProviderGrantContractError> {
        canonical_json_v1_sha256(self).map_err(|_| ProviderGrantContractError::CanonicalJson)
    }
}

impl ConfigurationRequestTargetV1 {
    fn validate(&self) -> Result<(), ProviderGrantContractError> {
        if self.method.is_empty()
            || self.method.len() > 16
            || !self.method.bytes().all(|byte| byte.is_ascii_uppercase() || byte == b'-')
        {
            return Err(ProviderGrantContractError::Target);
        }
        if !matches!(self.origin.scheme.as_str(), "http" | "https")
            || self.origin.host.trim().is_empty()
            || self.origin.host.contains(['/', '@', '#', '?'])
            || self.path_and_query.is_empty()
            || !self.path_and_query.starts_with('/')
            || self.path_and_query.contains('#')
            || self.path_and_query.bytes().any(|byte| matches!(byte, b'\r' | b'\n'))
        {
            return Err(ProviderGrantContractError::Target);
        }
        Ok(())
    }
}

impl ConfigurationResponseMediaPolicyV1 {
    fn validate(&self) -> Result<(), ProviderGrantContractError> {
        if self.accepted_media_types.iter().any(|media_type| {
            let Some((kind, subtype)) = media_type.split_once('/') else {
                return true;
            };
            kind.is_empty()
                || subtype.is_empty()
                || media_type.contains(';')
                || !media_type.bytes().all(|byte| {
                    byte.is_ascii_lowercase()
                        || byte.is_ascii_digit()
                        || matches!(byte, b'/' | b'.' | b'+' | b'-')
                })
        }) {
            return Err(ProviderGrantContractError::ResponseMediaPolicy);
        }
        Ok(())
    }
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(tag = "type", rename_all = "snake_case", deny_unknown_fields)]
pub enum ProviderTransportAuthorizationBinding {
    AgentModel {
        invocation_identity_binding_hash: ContentHash,
        model_egress_manifest_hash: ContentHash,
    },
    UserConfiguration {
        operation_kind: ConfigurationOperationKind,
        identity_binding_hash: ContentHash,
        models_config_revision: Revision,
    },
}

#[derive(Clone, Debug, Deserialize, Eq, JsonSchema, PartialEq, Serialize)]
#[serde(deny_unknown_fields)]
pub struct ProviderTransportAttemptGrant {
    pub transport_attempt_id: TransportAttemptId,
    pub operation_context: TransportOperationContext,
    pub endpoint_id: EndpointId,
    pub endpoint_security_fingerprint: ContentHash,
    pub request_manifest_hash: ContentHash,
    pub non_secret_headers_hash: ContentHash,
    pub request_body_hash: ContentHash,
    pub request_body_length: u64,
    pub target: ConfigurationRequestTargetV1,
    pub credential_binding: Option<ConfigurationRequestCredentialBindingV1>,
    pub byte_limits: NetworkByteLimits,
    pub redirect_policy: RedirectPolicy,
    pub response_media_policy: ConfigurationResponseMediaPolicyV1,
    pub authorization: ProviderTransportAuthorizationBinding,
}

impl ProviderTransportAttemptGrant {
    pub fn from_configuration_manifest(
        identity: &UserConfigurationOperationIdentity,
        operation_context: TransportOperationContext,
        manifest: &ConfigurationOperationRequestManifestV1,
    ) -> Result<Self, ProviderGrantContractError> {
        manifest.validate(identity, &operation_context)?;
        let grant = Self {
            transport_attempt_id: manifest.transport_attempt_id,
            operation_context,
            endpoint_id: manifest.endpoint_id,
            endpoint_security_fingerprint: manifest.endpoint_security_fingerprint.clone(),
            request_manifest_hash: manifest.manifest_hash()?,
            non_secret_headers_hash: manifest.non_secret_headers_hash.clone(),
            request_body_hash: manifest.request_body_hash.clone(),
            request_body_length: manifest.request_body_length,
            target: manifest.target.clone(),
            credential_binding: manifest.credential_binding.clone(),
            byte_limits: NetworkByteLimits {
                max_upload_bytes: manifest.max_request_bytes,
                max_download_bytes: manifest.max_response_bytes,
                max_decompressed_bytes: manifest.max_decompressed_response_bytes,
            },
            redirect_policy: manifest.redirect_policy,
            response_media_policy: manifest.response_media_policy.clone(),
            authorization: ProviderTransportAuthorizationBinding::UserConfiguration {
                operation_kind: identity.operation_kind(),
                identity_binding_hash: identity.binding_hash()?,
                models_config_revision: identity.config_revision(),
            },
        };
        grant.validate_intrinsic()?;
        Ok(grant)
    }

    pub fn validate_intrinsic(&self) -> Result<(), ProviderGrantContractError> {
        validate_sha256(&self.request_manifest_hash)?;
        validate_sha256(&self.non_secret_headers_hash)?;
        validate_sha256(&self.request_body_hash)?;
        self.target.validate()?;
        self.response_media_policy.validate()?;
        if self.byte_limits.max_upload_bytes == 0
            || self.byte_limits.max_download_bytes == 0
            || self.byte_limits.max_decompressed_bytes == 0
            || self.request_body_length > self.byte_limits.max_upload_bytes
        {
            return Err(ProviderGrantContractError::ByteLimits);
        }
        if let Some(binding) = &self.credential_binding {
            validate_sha256(&binding.credential_binding_fingerprint.0)?;
        }
        match (&self.operation_context, &self.authorization) {
            (
                TransportOperationContext::AgentModelAttempt { .. },
                ProviderTransportAuthorizationBinding::AgentModel {
                    invocation_identity_binding_hash,
                    model_egress_manifest_hash,
                },
            ) => {
                validate_sha256(invocation_identity_binding_hash)?;
                validate_sha256(model_egress_manifest_hash)?;
            }
            (
                TransportOperationContext::ModelDiscovery { .. }
                | TransportOperationContext::ModelAvailabilityTest { .. }
                | TransportOperationContext::MemoryEmbedding { .. }
                | TransportOperationContext::MemoryEmbeddingTarget { .. }
                | TransportOperationContext::MemoryImport { .. },
                ProviderTransportAuthorizationBinding::UserConfiguration {
                    identity_binding_hash,
                    operation_kind,
                    ..
                },
            ) => {
                validate_sha256(identity_binding_hash)?;
                if self.redirect_policy != configuration_redirect_policy(*operation_kind) {
                    return Err(ProviderGrantContractError::RedirectPolicy);
                }
            }
            _ => return Err(ProviderGrantContractError::AuthorizationContext),
        }
        Ok(())
    }

    pub fn validate_configuration_copy(
        &self,
        identity: &UserConfigurationOperationIdentity,
        manifest: &ConfigurationOperationRequestManifestV1,
    ) -> Result<(), ProviderGrantContractError> {
        let expected =
            Self::from_configuration_manifest(identity, self.operation_context.clone(), manifest)?;
        if *self != expected {
            return Err(ProviderGrantContractError::ManifestCopyMismatch);
        }
        Ok(())
    }
}

pub fn issue_configuration_provider_transport_grant(
    identity: &UserConfigurationOperationIdentity,
    operation_context: TransportOperationContext,
    manifest: &ConfigurationOperationRequestManifestV1,
    logical_request_id: NetworkRequestId,
    issued_at: UtcTimestamp,
) -> Result<CoreRequestGrant<ProviderTransportAttemptGrant>, ProviderGrantContractError> {
    let purpose = ProviderTransportAttemptGrant::from_configuration_manifest(
        identity,
        operation_context,
        manifest,
    )?;
    Ok(CoreRequestGrant {
        logical_request_id,
        caller: NetworkCallerKind::ModelTransport,
        destination_policy: NetworkDestinationPolicy {
            protocol: NetworkProtocolClass::Http,
            host: purpose.target.origin.host.clone(),
            port: purpose.target.origin.port,
            allowed_destination_classes: vec![
                NetworkDestinationClass::Public,
                NetworkDestinationClass::Private,
                NetworkDestinationClass::Loopback,
            ],
        },
        methods: vec![purpose.target.method.clone()],
        redirect_policy: purpose.redirect_policy,
        data_classes: Vec::new(),
        byte_limits: purpose.byte_limits.clone(),
        expires_at: UtcTimestamp::from_value(
            issued_at.value() + time::Duration::seconds(PROVIDER_TRANSPORT_GRANT_TTL_SECONDS),
        ),
        purpose,
    })
}

#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StandardNetworkRequestGrant;

#[derive(Clone, Debug, Error, Eq, PartialEq)]
pub enum ProviderGrantContractError {
    #[error("configuration manifest schema version must be 1")]
    ManifestVersion,
    #[error("configuration operation identity binding mismatch")]
    IdentityBinding,
    #[error("configuration purpose and transport operation context mismatch")]
    PurposeContext,
    #[error("provider grant authorization and transport operation context mismatch")]
    AuthorizationContext,
    #[error("configuration request target is invalid")]
    Target,
    #[error("configuration request headers are invalid or contain credential material")]
    Headers,
    #[error("configuration request hash must use SHA-256")]
    HashAlgorithm,
    #[error("configuration request byte limits are invalid")]
    ByteLimits,
    #[error("configuration request redirect policy must be same-origin with three hops")]
    RedirectPolicy,
    #[error("configuration response media policy is invalid")]
    ResponseMediaPolicy,
    #[error("canonical JSON v1 serialization failed")]
    CanonicalJson,
    #[error("provider grant copied fields do not match the configuration manifest")]
    ManifestCopyMismatch,
}

fn validate_sha256(hash: &ContentHash) -> Result<(), ProviderGrantContractError> {
    if hash.algorithm == ContentHashAlgorithm::Sha256 {
        Ok(())
    } else {
        Err(ProviderGrantContractError::HashAlgorithm)
    }
}

impl ConfigurationRequestPurpose {
    pub const fn is_embedding(&self) -> bool {
        matches!(self, Self::MemoryEmbedding { .. } | Self::MemoryEmbeddingTarget { .. })
    }

    pub const fn is_memory_import(&self) -> bool {
        matches!(self, Self::MemoryImport { .. })
    }

    pub const fn uses_selected_memory_text(&self) -> bool {
        self.is_embedding() || self.is_memory_import()
    }
}

pub const fn configuration_redirect_policy(kind: ConfigurationOperationKind) -> RedirectPolicy {
    match kind {
        ConfigurationOperationKind::MemoryEmbedding | ConfigurationOperationKind::MemoryImport => {
            RedirectPolicy::Deny
        }
        _ => RedirectPolicy::SameOrigin { max_hops: CONFIGURATION_REDIRECT_MAX_HOPS },
    }
}

fn validate_purpose(
    operation_kind: ConfigurationOperationKind,
    purpose: &ConfigurationRequestPurpose,
    operation_context: &TransportOperationContext,
) -> Result<(), ProviderGrantContractError> {
    let matches_kind = matches!(
        (operation_kind, purpose),
        (
            ConfigurationOperationKind::ModelDiscovery,
            ConfigurationRequestPurpose::ModelDiscovery { .. },
        ) | (
            ConfigurationOperationKind::MemoryEmbedding,
            ConfigurationRequestPurpose::MemoryEmbedding { .. }
                | ConfigurationRequestPurpose::MemoryEmbeddingTarget { .. },
        ) | (
            ConfigurationOperationKind::MemoryImport,
            ConfigurationRequestPurpose::MemoryImport { .. },
        ) | (
            ConfigurationOperationKind::ModelAvailabilityTest,
            ConfigurationRequestPurpose::ModelAvailabilityProbe { .. },
        )
    );
    let matches_context = match (purpose, operation_context) {
        (
            ConfigurationRequestPurpose::ModelDiscovery { model_discovery_run_id },
            TransportOperationContext::ModelDiscovery { discovery_run_id },
        ) => model_discovery_run_id == discovery_run_id,
        (
            ConfigurationRequestPurpose::ModelAvailabilityProbe {
                model_availability_test_id,
                model_profile_id,
            },
            TransportOperationContext::ModelAvailabilityTest {
                model_availability_test_id: context_test_id,
                model_profile_id: context_profile_id,
            },
        ) => {
            model_availability_test_id == context_test_id && model_profile_id == context_profile_id
        }
        (
            ConfigurationRequestPurpose::MemoryEmbedding { model_profile_id },
            TransportOperationContext::MemoryEmbedding { model_profile_id: selected, .. },
        ) => model_profile_id == selected,
        (
            ConfigurationRequestPurpose::MemoryEmbeddingTarget { model },
            TransportOperationContext::MemoryEmbeddingTarget { model: selected, .. },
        ) => model == selected,
        (
            ConfigurationRequestPurpose::MemoryImport { model_profile_id },
            TransportOperationContext::MemoryImport { model_profile_id: selected, .. },
        ) => model_profile_id == selected,
        _ => false,
    };
    if matches_kind && matches_context {
        Ok(())
    } else {
        Err(ProviderGrantContractError::PurposeContext)
    }
}

pub fn invocation_identity_binding_hash(
    identity: &InvocationIdentity,
) -> Result<ContentHash, ProviderGrantContractError> {
    canonical_json_v1_sha256(identity).map_err(|_| ProviderGrantContractError::CanonicalJson)
}

#[cfg(test)]
mod tests;

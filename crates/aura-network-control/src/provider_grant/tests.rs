use std::{collections::BTreeSet, str::FromStr};

use aura_domain_common::{
    ContentHash, CredentialRevision, EndpointId, ModelDiscoveryRunId, Revision, UtcTimestamp,
};
use aura_model_domain::{CredentialBindingFingerprint, TransportOperationContext};
use aura_permission_domain::{NormalizedOrigin, RedirectPolicy};

use super::{
    AuthenticatedConfigurationChannelIdentity, CONFIGURATION_MANIFEST_SCHEMA_VERSION,
    CONFIGURATION_REDIRECT_MAX_HOPS, ConfigurationOperationKind,
    ConfigurationOperationRequestManifestV1, ConfigurationRequestCredentialBindingV1,
    ConfigurationRequestDataClass, ConfigurationRequestPurpose, ConfigurationRequestTargetV1,
    ConfigurationResponseMediaPolicyV1, ConfigurationTransportPolicyV1, ProviderGrantContractError,
    ProviderTransportAttemptGrant, UserConfigurationOperationIdentity,
    issue_configuration_provider_transport_grant,
};

fn fixed<T>(value: &str) -> T
where
    T: FromStr,
    T::Err: std::fmt::Debug,
{
    value.parse().expect("fixed typed ID")
}

fn identity(endpoint_id: EndpointId) -> UserConfigurationOperationIdentity {
    UserConfigurationOperationIdentity::from_authenticated_settings_command(
        fixed("civ_01ARZ3NDEKTSV4RRFFQ69G5FAV"),
        fixed("cor_01ARZ3NDEKTSV4RRFFQ69G5FAW"),
        AuthenticatedConfigurationChannelIdentity {
            core_runtime_instance_id: fixed("run_01ARZ3NDEKTSV4RRFFQ69G5FAX"),
            authenticated_main_runtime_instance_id: fixed("run_01ARZ3NDEKTSV4RRFFQ69G5FAY"),
            authenticated_channel_id: fixed("chn_01ARZ3NDEKTSV4RRFFQ69G5FAZ"),
        },
        ConfigurationOperationKind::ModelDiscovery,
        endpoint_id,
        Revision::new(7),
        "2026-08-31T00:00:00Z".parse::<UtcTimestamp>().expect("timestamp"),
    )
}

fn manifest(
    identity: &UserConfigurationOperationIdentity,
    discovery_run_id: ModelDiscoveryRunId,
) -> ConfigurationOperationRequestManifestV1 {
    ConfigurationOperationRequestManifestV1 {
        schema_version: CONFIGURATION_MANIFEST_SCHEMA_VERSION,
        command_invocation_id: identity.command_invocation_id(),
        correlation_id: identity.correlation_id(),
        user_configuration_operation_identity_binding_hash: identity
            .binding_hash()
            .expect("identity hash"),
        purpose: ConfigurationRequestPurpose::ModelDiscovery {
            model_discovery_run_id: discovery_run_id,
        },
        transport_attempt_id: fixed("tat_01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        endpoint_id: identity.target_endpoint_id(),
        models_config_revision: identity.config_revision(),
        endpoint_security_fingerprint: ContentHash::blake3(b"endpoint security"),
        target: ConfigurationRequestTargetV1 {
            method: "GET".to_owned(),
            origin: NormalizedOrigin {
                scheme: "https".to_owned(),
                host: "api.example.test".to_owned(),
                port: 443,
            },
            path_and_query: "/v1/models?limit=100".to_owned(),
        },
        non_secret_headers_hash: ContentHash::sha256(b"headers"),
        request_body_hash: ContentHash::sha256(b""),
        request_body_length: 0,
        credential_binding: Some(ConfigurationRequestCredentialBindingV1 {
            credential_id: fixed("crd_01ARZ3NDEKTSV4RRFFQ69G5FB1"),
            credential_revision: CredentialRevision::new(Revision::new(2))
                .expect("credential revision"),
            credential_binding_fingerprint: CredentialBindingFingerprint(ContentHash::sha256(
                b"credential binding",
            )),
        }),
        max_request_bytes: ConfigurationTransportPolicyV1::MODEL_DISCOVERY.max_request_body_bytes,
        max_response_bytes: ConfigurationTransportPolicyV1::MODEL_DISCOVERY.max_response_wire_bytes,
        max_decompressed_response_bytes: ConfigurationTransportPolicyV1::MODEL_DISCOVERY
            .max_response_decompressed_bytes,
        redirect_policy: RedirectPolicy::SameOrigin { max_hops: CONFIGURATION_REDIRECT_MAX_HOPS },
        response_media_policy: ConfigurationResponseMediaPolicyV1 {
            accepted_media_types: BTreeSet::from(["application/json".to_owned()]),
            require_content_type: true,
        },
        data_class: ConfigurationRequestDataClass::ProtocolMetadata,
    }
}

#[test]
fn canonical_manifest_golden_vector_is_stable() {
    let endpoint_id: EndpointId = fixed("end_01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let discovery_run_id: ModelDiscoveryRunId = fixed("mdr_01ARZ3NDEKTSV4RRFFQ69G5FB3");
    let identity = identity(endpoint_id);
    let manifest = manifest(&identity, discovery_run_id);
    let context = TransportOperationContext::ModelDiscovery { discovery_run_id };
    manifest.validate(&identity, &context).expect("valid manifest");
    let bytes = manifest.canonical_bytes().expect("canonical manifest");
    let golden = concat!(
        "{\"command_invocation_id\":\"civ_01ARZ3NDEKTSV4RRFFQ69G5FAV\",",
        "\"correlation_id\":\"cor_01ARZ3NDEKTSV4RRFFQ69G5FAW\",",
        "\"credential_binding\":{\"credential_binding_fingerprint\":{",
        "\"algorithm\":\"sha256\",\"hex\":\"02bf08b26b3c3a035df43a1e055633508f483526de87b2e1011af505c091fc9c\"},",
        "\"credential_id\":\"crd_01ARZ3NDEKTSV4RRFFQ69G5FB1\",\"credential_revision\":\"2\"},",
        "\"data_class\":\"protocol_metadata\",",
        "\"endpoint_id\":\"end_01ARZ3NDEKTSV4RRFFQ69G5FB2\",",
        "\"endpoint_security_fingerprint\":{\"algorithm\":\"blake3\",",
        "\"hex\":\"c31964a78ccd833977561fc5dc2bbfeb8dfa766680ec780b164521cdaedebcb5\"},",
        "\"max_decompressed_response_bytes\":16777216,\"max_request_bytes\":4096,",
        "\"max_response_bytes\":8388608,\"models_config_revision\":\"7\",",
        "\"non_secret_headers_hash\":{\"algorithm\":\"sha256\",",
        "\"hex\":\"378f37b1fb33fa4dafba6519a48e06447ecaa58af290729cc3d357bcadd9926c\"},",
        "\"purpose\":{\"model_discovery_run_id\":\"mdr_01ARZ3NDEKTSV4RRFFQ69G5FB3\",",
        "\"type\":\"model_discovery\"},\"redirect_policy\":{\"same_origin\":{\"max_hops\":3}},",
        "\"request_body_hash\":{\"algorithm\":\"sha256\",",
        "\"hex\":\"e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855\"},",
        "\"request_body_length\":0,\"response_media_policy\":{",
        "\"accepted_media_types\":[\"application/json\"],\"require_content_type\":true},",
        "\"schema_version\":1,\"target\":{\"method\":\"GET\",\"origin\":{",
        "\"host\":\"api.example.test\",\"port\":443,\"scheme\":\"https\"},",
        "\"path_and_query\":\"/v1/models?limit=100\"},",
        "\"transport_attempt_id\":\"tat_01ARZ3NDEKTSV4RRFFQ69G5FB0\",",
        "\"user_configuration_operation_identity_binding_hash\":{\"algorithm\":\"sha256\",",
        "\"hex\":\"01c2729fa37ea026477097d10797d460cec09ea3a24924844193373a5dd5acd0\"}}"
    );
    assert_eq!(bytes, golden.as_bytes());
    let value: serde_json::Value = serde_json::from_slice(&bytes).expect("canonical JSON");
    assert_eq!(value["credential_binding"]["credential_id"], "crd_01ARZ3NDEKTSV4RRFFQ69G5FB1");
    assert_eq!(manifest.manifest_hash().expect("hash"), ContentHash::sha256(&bytes));
    assert!(!bytes.contains(&b'\n'));
    assert!(!bytes.starts_with(&[0xef, 0xbb, 0xbf]));
}

#[test]
fn grant_is_an_exact_copy_of_the_validated_manifest() {
    let endpoint_id: EndpointId = fixed("end_01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let discovery_run_id: ModelDiscoveryRunId = fixed("mdr_01ARZ3NDEKTSV4RRFFQ69G5FB3");
    let identity = identity(endpoint_id);
    let manifest = manifest(&identity, discovery_run_id);
    let context = TransportOperationContext::ModelDiscovery { discovery_run_id };
    let grant =
        ProviderTransportAttemptGrant::from_configuration_manifest(&identity, context, &manifest)
            .expect("grant");
    grant.validate_configuration_copy(&identity, &manifest).expect("copy");

    let issued_at = UtcTimestamp::now();
    let envelope = issue_configuration_provider_transport_grant(
        &identity,
        grant.operation_context.clone(),
        &manifest,
        fixed("nwr_01ARZ3NDEKTSV4RRFFQ69G5FB4"),
        issued_at,
    )
    .expect("core grant");
    assert_eq!(envelope.purpose, grant);
    assert_eq!(envelope.expires_at.value(), issued_at.value() + time::Duration::seconds(30));
}

#[test]
fn configuration_transport_policy_v1_uses_the_frozen_limits() {
    let kib = 1_024_u64;
    let mib = 1_024 * kib;

    assert_eq!(ConfigurationTransportPolicyV1::MODEL_DISCOVERY.max_request_body_bytes, 4 * kib);
    assert_eq!(ConfigurationTransportPolicyV1::MODEL_DISCOVERY.max_response_wire_bytes, 8 * mib);
    assert_eq!(
        ConfigurationTransportPolicyV1::MODEL_DISCOVERY.max_response_decompressed_bytes,
        16 * mib
    );
    assert_eq!(
        ConfigurationTransportPolicyV1::MODEL_AVAILABILITY_PROBE.max_request_body_bytes,
        64 * kib
    );
    assert_eq!(
        ConfigurationTransportPolicyV1::MODEL_AVAILABILITY_PROBE.max_response_wire_bytes,
        mib
    );
    assert_eq!(
        ConfigurationTransportPolicyV1::MODEL_AVAILABILITY_PROBE.max_response_decompressed_bytes,
        2 * mib
    );
    assert_eq!(ConfigurationTransportPolicyV1::MODEL_DISCOVERY_OPERATION.max_pages, 16);
    assert_eq!(ConfigurationTransportPolicyV1::MODEL_DISCOVERY_OPERATION.max_models, 10_000);
    assert_eq!(
        ConfigurationTransportPolicyV1::MODEL_DISCOVERY_OPERATION.max_aggregate_decompressed_bytes,
        32 * mib
    );
}

#[test]
fn agent_response_limit_is_nonzero_checked_and_clamped() {
    let mib = 1_024_u64 * 1_024;

    assert_eq!(ConfigurationTransportPolicyV1::agent_model_response_limit_bytes(0), None);
    assert_eq!(ConfigurationTransportPolicyV1::agent_model_response_limit_bytes(1), Some(32 * mib));
    assert_eq!(
        ConfigurationTransportPolicyV1::agent_model_response_limit_bytes(100_000),
        Some(8 * mib + 100_000 * 256)
    );
    assert_eq!(
        ConfigurationTransportPolicyV1::agent_model_response_limit_bytes(u64::MAX),
        Some(128 * mib)
    );
}

#[test]
fn purpose_context_and_redirect_mismatches_fail_closed() {
    let endpoint_id: EndpointId = fixed("end_01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let discovery_run_id: ModelDiscoveryRunId = fixed("mdr_01ARZ3NDEKTSV4RRFFQ69G5FB3");
    let identity = identity(endpoint_id);
    let mut manifest = manifest(&identity, discovery_run_id);
    let wrong_context =
        TransportOperationContext::ModelDiscovery { discovery_run_id: ModelDiscoveryRunId::new() };
    assert_eq!(
        manifest.validate(&identity, &wrong_context),
        Err(ProviderGrantContractError::PurposeContext)
    );
    manifest.redirect_policy = RedirectPolicy::SameOrigin { max_hops: 2 };
    let context = TransportOperationContext::ModelDiscovery { discovery_run_id };
    assert_eq!(
        manifest.validate(&identity, &context),
        Err(ProviderGrantContractError::RedirectPolicy)
    );
}

#[test]
fn memory_import_manifest_enforces_purpose_method_and_data_class() {
    let endpoint_id: EndpointId = fixed("end_01ARZ3NDEKTSV4RRFFQ69G5FB2");
    let profile_id = fixed("mdl_01ARZ3NDEKTSV4RRFFQ69G5FB4");
    let import_identity = UserConfigurationOperationIdentity::from_authenticated_settings_command(
        fixed("civ_01ARZ3NDEKTSV4RRFFQ69G5FAV"),
        fixed("cor_01ARZ3NDEKTSV4RRFFQ69G5FAW"),
        AuthenticatedConfigurationChannelIdentity {
            core_runtime_instance_id: fixed("run_01ARZ3NDEKTSV4RRFFQ69G5FAX"),
            authenticated_main_runtime_instance_id: fixed("run_01ARZ3NDEKTSV4RRFFQ69G5FAY"),
            authenticated_channel_id: fixed("chn_01ARZ3NDEKTSV4RRFFQ69G5FAZ"),
        },
        ConfigurationOperationKind::MemoryImport,
        endpoint_id,
        Revision::new(7),
        "2026-08-31T00:00:00Z".parse::<UtcTimestamp>().expect("timestamp"),
    );
    let context = TransportOperationContext::MemoryImport {
        model_profile_id: profile_id,
        correlation_id: import_identity.correlation_id(),
    };
    let mut m = ConfigurationOperationRequestManifestV1 {
        schema_version: CONFIGURATION_MANIFEST_SCHEMA_VERSION,
        command_invocation_id: import_identity.command_invocation_id(),
        correlation_id: import_identity.correlation_id(),
        user_configuration_operation_identity_binding_hash: import_identity
            .binding_hash()
            .expect("binding hash"),
        purpose: ConfigurationRequestPurpose::MemoryImport { model_profile_id: profile_id },
        transport_attempt_id: fixed("tat_01ARZ3NDEKTSV4RRFFQ69G5FB0"),
        endpoint_id,
        models_config_revision: import_identity.config_revision(),
        endpoint_security_fingerprint: ContentHash::blake3(b"endpoint security"),
        target: ConfigurationRequestTargetV1 {
            method: "POST".to_owned(),
            origin: NormalizedOrigin {
                scheme: "https".to_owned(),
                host: "api.example.test".to_owned(),
                port: 443,
            },
            path_and_query: "/v1/chat/completions".to_owned(),
        },
        non_secret_headers_hash: ContentHash::sha256(b"headers"),
        request_body_hash: ContentHash::sha256(b"{}"),
        request_body_length: 2,
        credential_binding: None,
        max_request_bytes: ConfigurationTransportPolicyV1::MEMORY_IMPORT.max_request_body_bytes,
        max_response_bytes: ConfigurationTransportPolicyV1::MEMORY_IMPORT.max_response_wire_bytes,
        max_decompressed_response_bytes: ConfigurationTransportPolicyV1::MEMORY_IMPORT
            .max_response_decompressed_bytes,
        redirect_policy: RedirectPolicy::Deny,
        response_media_policy: ConfigurationResponseMediaPolicyV1 {
            accepted_media_types: BTreeSet::from(["application/json".to_owned()]),
            require_content_type: true,
        },
        data_class: ConfigurationRequestDataClass::SelectedMemoryText,
    };
    m.validate(&import_identity, &context).expect("valid memory import manifest");

    m.data_class = ConfigurationRequestDataClass::ProtocolMetadata;
    assert_eq!(
        m.validate(&import_identity, &context),
        Err(ProviderGrantContractError::PurposeContext)
    );
    m.data_class = ConfigurationRequestDataClass::SelectedMemoryText;
    m.target.method = "GET".to_owned();
    assert_eq!(
        m.validate(&import_identity, &context),
        Err(ProviderGrantContractError::PurposeContext)
    );
    m.target.method = "POST".to_owned();
    m.redirect_policy = RedirectPolicy::SameOrigin { max_hops: 1 };
    assert_eq!(
        m.validate(&import_identity, &context),
        Err(ProviderGrantContractError::RedirectPolicy)
    );
}

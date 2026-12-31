//! Provider upload limits freeze into `ModelExecutionSnapshot` at step creation time,
//! independent of subsequent mutable config changes, and legacy snapshots deserialize to 128 MiB.
use std::{collections::BTreeMap, sync::Arc};

use aura_config::{AuraPaths, ConfigModule, ModuleConfigValidator, SettingsFacade};
use aura_domain_common::{
    ContentHash, ContextProjectionSnapshotId, ModelStepId, PromptBundleSnapshotId, UtcTimestamp,
};
use aura_model_config::{
    CreateModelExecutionSnapshot, ModelConfigService, ModelConfigValidator,
    create_model_from_catalog, set_provider_upload_limit,
};
use aura_model_domain::{
    DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE, ModelApiFormat, ModelExecutionSnapshot,
};

use crate::support;

const OPENAI: &str = "https://api.openai.com/v1";

#[test]
fn execution_snapshot_freezes_provider_upload_limit_and_compatibly_decodes_legacy_json() {
    let directory = tempfile::tempdir().expect("temp root");
    let paths = AuraPaths::from_roots(
        directory.path().join("roaming/Aura"),
        directory.path().join("local/Aura"),
    );
    let validators = BTreeMap::<ConfigModule, Arc<dyn ModuleConfigValidator>>::from([(
        ConfigModule::Models,
        Arc::new(ModelConfigValidator) as Arc<dyn ModuleConfigValidator>,
    )]);
    let service = ModelConfigService::new(
        SettingsFacade::open_with_validators(paths, validators).expect("model settings"),
    );

    let model = support::catalog_model("gpt-fixture", None);
    let catalog = support::catalog("openai", Some(OPENAI), vec![model]);
    let (mut registry, endpoints) =
        support::registry("openai", &[(OPENAI, ModelApiFormat::OpenAiResponses)]);
    let provider_id = registry.provider_order[0];
    let entry = &catalog.providers["openai"].models["gpt-fixture"];
    let hash = ContentHash::blake3(&serde_json::to_vec(entry).expect("model JSON"));
    let now = UtcTimestamp::now();
    let model_id = create_model_from_catalog(
        &mut registry,
        endpoints[0],
        &catalog,
        "openai",
        "gpt-fixture",
        &hash,
        now,
    )
    .expect("model");
    set_provider_upload_limit(&mut registry, provider_id, 256, now).expect("set 256 MiB");

    service
        .update(1, |candidate| {
            *candidate = registry.clone();
            Ok(())
        })
        .expect("persist initial limit");

    let frozen = service
        .create_execution_snapshot(CreateModelExecutionSnapshot {
            model_step_id: ModelStepId::new(),
            model_profile_id: model_id,
            context_snapshot_id: ContextProjectionSnapshotId::new(),
            prompt_bundle_snapshot_id: PromptBundleSnapshotId::new(),
            historical_tool_call_wire_bindings: Vec::new(),
            credential_binding: None,
            endpoint_id: None,
        })
        .expect("freeze execution snapshot");
    assert_eq!(frozen.upload_limit_bytes_per_minute, 256 * 1024 * 1024);

    // Mutating the provider limit afterward never alters the already-frozen snapshot.
    service
        .update(2, |candidate| {
            set_provider_upload_limit(candidate, provider_id, 64, UtcTimestamp::now())
        })
        .expect("update limit to 64 MiB");
    assert_eq!(frozen.upload_limit_bytes_per_minute, 256 * 1024 * 1024);

    let next_frozen = service
        .create_execution_snapshot(CreateModelExecutionSnapshot {
            model_step_id: ModelStepId::new(),
            model_profile_id: model_id,
            context_snapshot_id: ContextProjectionSnapshotId::new(),
            prompt_bundle_snapshot_id: PromptBundleSnapshotId::new(),
            historical_tool_call_wire_bindings: Vec::new(),
            credential_binding: None,
            endpoint_id: None,
        })
        .expect("freeze next snapshot");
    assert_eq!(next_frozen.upload_limit_bytes_per_minute, 64 * 1024 * 1024);

    // Legacy snapshot JSON without `upload_limit_bytes_per_minute` defaults to 128 MiB.
    let mut legacy = serde_json::to_value(&frozen).expect("serialize snapshot");
    legacy.as_object_mut().expect("object").remove("upload_limit_bytes_per_minute");
    let decoded: ModelExecutionSnapshot =
        serde_json::from_value(legacy).expect("deserialize legacy snapshot");
    assert_eq!(
        decoded.upload_limit_bytes_per_minute,
        u64::from(DEFAULT_PROVIDER_UPLOAD_LIMIT_MIB_PER_MINUTE) * 1024 * 1024
    );
}

//! A provider's independent per-60-second upload ceiling (MiB), saved at the expected revision.
use std::collections::BTreeMap;

use aura_domain_common::{CommandInvocationId, CorrelationId, Revision, UtcTimestamp};
use aura_model_config::{ModelConfigError, set_provider_upload_limit};
use aura_model_domain::{
    ModelProviderMutationResult, ModelProviderUploadLimitChangedPayload,
    ModelProviderUploadLimitRequest,
};
use aura_persistence::ModelProjectionDraft;
use aura_runtime_contract::IpcErrorEnvelope;
use serde_json::Value;

use crate::p05::{
    P05Services,
    config_journal::{ModelConfigCommandPlan, ModelConfigJournalError},
};

use super::{
    P05CommandDispatch, decode, journal_error, prepared_snapshot, require_command_id, user_event,
};

impl P05Services {
    pub(super) fn dispatch_provider_upload_limit(
        &self,
        params: &Value,
        command_invocation_id: Option<CommandInvocationId>,
        correlation_id: CorrelationId,
    ) -> Result<P05CommandDispatch, IpcErrorEnvelope> {
        let request: ModelProviderUploadLimitRequest = decode(params, correlation_id)?;
        let command_invocation_id = require_command_id(command_invocation_id, correlation_id)?;
        let completion = self
            .config_journal
            .execute(command_invocation_id, correlation_id, |journal_id| {
                let prepared = self.model_config.prepare_update(
                    journal_id.to_string(),
                    request.expected_revision.value(),
                    |registry| {
                        set_provider_upload_limit(
                            registry,
                            request.provider_id,
                            request.upload_limit_mib_per_minute,
                            UtcTimestamp::now(),
                        )
                    },
                )?;
                let previous = prepared
                    .previous
                    .registry
                    .providers
                    .get(&request.provider_id)
                    .cloned()
                    .ok_or(ModelConfigError::ProviderNotFoundById(request.provider_id))?;
                let provider = prepared
                    .candidate_registry
                    .providers
                    .get(&request.provider_id)
                    .cloned()
                    .ok_or(ModelConfigError::ProviderNotFoundById(request.provider_id))?;
                let result = ModelProviderMutationResult {
                    changed: prepared.changed,
                    revision: prepared.candidate_revision,
                    value: provider.clone(),
                };
                if !prepared.changed {
                    return Ok(ModelConfigCommandPlan::NoChange {
                        success_result: serde_json::to_value(result)?,
                    });
                }
                let model_settings = self
                    .projections
                    .model_settings(&prepared_snapshot(&prepared), &BTreeMap::new())
                    .map_err(ModelConfigJournalError::from)?;
                let prepared_bundle =
                    prepared.prepared_bundle.ok_or(ModelConfigError::InternalInvariant(
                        "changed Provider mutation lacks a prepared bundle",
                    ))?;
                Ok(ModelConfigCommandPlan::Publish {
                    prepared_bundle: Box::new(prepared_bundle),
                    expected_models_revision: Revision::new(prepared.previous.revision),
                    reserved_models_revision: Some(prepared.candidate_revision),
                    expected_aura_revision: None,
                    reserved_aura_revision: None,
                    credential_slot_creations: Vec::new(),
                    session_binding_clears: Vec::new(),
                    metadata_events: vec![user_event(
                        "ModelProviderUploadLimitChanged",
                        correlation_id,
                        None,
                        &ModelProviderUploadLimitChangedPayload {
                            provider_id: request.provider_id,
                            previous_upload_limit_mib_per_minute: previous
                                .upload_limit_mib_per_minute,
                            upload_limit_mib_per_minute: provider.upload_limit_mib_per_minute,
                            models_revision: prepared.candidate_revision,
                        },
                    )?],
                    projection_drafts: vec![ModelProjectionDraft::ModelSettings(model_settings)],
                    success_result: serde_json::to_value(result)?,
                })
            })
            .map_err(|error| journal_error(error, correlation_id))?;
        Ok(P05CommandDispatch {
            value: completion.success_result,
            projection_changes: completion.projection_changes,
        })
    }
}

#[cfg(test)]
mod tests {
    use std::{collections::BTreeMap, sync::Arc};

    use aura_config::{AuraPaths, ConfigModule, ModuleConfigValidator, SettingsFacade};
    use aura_domain_common::{
        CommandInvocationId, CorrelationId, ExpectedRevision, IpcChannelId, RuntimeInstanceId,
    };
    use aura_model_config::ModelConfigValidator;
    use aura_model_domain::{
        CreateModelProviderInput, ModelProviderCreateRequest, ModelProviderMutationResult,
        ModelProviderSource, ModelProviderUploadLimitRequest, model_ipc_method,
    };
    use aura_network_control::AuthenticatedConfigurationChannelIdentity;
    use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
    use aura_runtime_contract::BundleNamespace;

    use crate::p05::P05Services;

    fn open_services() -> (tempfile::TempDir, P05Services) {
        let directory = tempfile::tempdir().expect("temp root");
        let paths = AuraPaths::from_roots(
            directory.path().join("roaming/Aura"),
            directory.path().join("local/Aura"),
        );
        let validators = BTreeMap::<ConfigModule, Arc<dyn ModuleConfigValidator>>::from([(
            ConfigModule::Models,
            Arc::new(ModelConfigValidator) as Arc<dyn ModuleConfigValidator>,
        )]);
        let settings =
            SettingsFacade::open_with_validators(paths, validators).expect("settings facade");
        let persistence = match PersistenceCoordinator::start(PersistenceOptions::new(
            directory.path().join("data/aura.db"),
            directory.path().join("data/artifacts"),
            RuntimeInstanceId::new(),
        ))
        .expect("start persistence")
        {
            PersistenceStartup::Ready(coordinator) => Arc::new(coordinator),
            PersistenceStartup::RecoveryRequired(recovery) => {
                panic!("unexpected persistence recovery: {}", recovery.reason)
            }
        };
        let namespace: BundleNamespace =
            "aura.desktop.test.p05-upload-limit".parse().expect("bundle namespace");
        let services = P05Services::open(
            persistence,
            settings,
            namespace,
            aura_core_base::sync_boundary::SyncBoundary::open(),
        )
        .expect("open P05 services");
        (directory, services)
    }

    fn channel() -> AuthenticatedConfigurationChannelIdentity {
        AuthenticatedConfigurationChannelIdentity {
            core_runtime_instance_id: RuntimeInstanceId::new(),
            authenticated_main_runtime_instance_id: RuntimeInstanceId::new(),
            authenticated_channel_id: IpcChannelId::new(),
        }
    }

    #[tokio::test]
    async fn set_upload_limit_persists_per_provider_refreshes_projection_and_validates_bounds() {
        let (_dir, services) = open_services();
        let initial = services.projections.current_model_settings().expect("initial snapshot");

        let p1: ModelProviderMutationResult = serde_json::from_value(
            services
                .dispatch_main_command(
                    model_ipc_method::PROVIDER_CREATE,
                    &serde_json::to_value(ModelProviderCreateRequest {
                        expected_revision: ExpectedRevision::new(initial.models_revision.value()),
                        input: CreateModelProviderInput {
                            display_name: "Provider A".to_owned(),
                            source: ModelProviderSource::Custom { catalog_provider_id: None },
                        },
                    })
                    .expect("encode p1"),
                    Some(CommandInvocationId::new()),
                    CorrelationId::new(),
                    channel(),
                )
                .await
                .expect("handled p1")
                .expect("create p1")
                .value,
        )
        .expect("decode p1");

        let p2: ModelProviderMutationResult = serde_json::from_value(
            services
                .dispatch_main_command(
                    model_ipc_method::PROVIDER_CREATE,
                    &serde_json::to_value(ModelProviderCreateRequest {
                        expected_revision: ExpectedRevision::new(p1.revision.value()),
                        input: CreateModelProviderInput {
                            display_name: "Provider B".to_owned(),
                            source: ModelProviderSource::Custom { catalog_provider_id: None },
                        },
                    })
                    .expect("encode p2"),
                    Some(CommandInvocationId::new()),
                    CorrelationId::new(),
                    channel(),
                )
                .await
                .expect("handled p2")
                .expect("create p2")
                .value,
        )
        .expect("decode p2");

        // Update Provider A to 512 MiB; Provider B stays at default 128 MiB.
        let dispatch = services
            .dispatch_main_command(
                model_ipc_method::PROVIDER_SET_UPLOAD_LIMIT,
                &serde_json::to_value(ModelProviderUploadLimitRequest {
                    expected_revision: ExpectedRevision::new(p2.revision.value()),
                    provider_id: p1.value.id,
                    upload_limit_mib_per_minute: 512,
                })
                .expect("encode upload limit"),
                Some(CommandInvocationId::new()),
                CorrelationId::new(),
                channel(),
            )
            .await
            .expect("handled upload limit")
            .expect("update upload limit");
        assert!(
            !dispatch.projection_changes.is_empty(),
            "model_settings projection change must be emitted"
        );
        let updated: ModelProviderMutationResult =
            serde_json::from_value(dispatch.value).expect("decode updated");
        assert!(updated.changed);
        assert_eq!(updated.value.upload_limit_mib_per_minute, 512);

        let projection = services.projections.current_model_settings().expect("updated snapshot");
        assert_eq!(projection.registry.providers[&p1.value.id].upload_limit_mib_per_minute, 512);
        assert_eq!(projection.registry.providers[&p2.value.id].upload_limit_mib_per_minute, 128);

        // Out-of-range limit fails with models.provider.invalid_upload_limit.
        let out_of_range = services
            .dispatch_main_command(
                model_ipc_method::PROVIDER_SET_UPLOAD_LIMIT,
                &serde_json::to_value(ModelProviderUploadLimitRequest {
                    expected_revision: ExpectedRevision::new(updated.revision.value()),
                    provider_id: p1.value.id,
                    upload_limit_mib_per_minute: 8,
                })
                .expect("encode invalid"),
                Some(CommandInvocationId::new()),
                CorrelationId::new(),
                channel(),
            )
            .await
            .expect("handled invalid")
            .err()
            .expect("reject < 16 MiB");
        assert_eq!(out_of_range.code.as_str(), "models.provider.invalid_upload_limit");

        // Stale revision fails cleanly.
        let stale = services
            .dispatch_main_command(
                model_ipc_method::PROVIDER_SET_UPLOAD_LIMIT,
                &serde_json::to_value(ModelProviderUploadLimitRequest {
                    expected_revision: ExpectedRevision::new(p2.revision.value()),
                    provider_id: p2.value.id,
                    upload_limit_mib_per_minute: 256,
                })
                .expect("encode stale"),
                Some(CommandInvocationId::new()),
                CorrelationId::new(),
                channel(),
            )
            .await
            .expect("handled stale")
            .err()
            .expect("reject stale revision");
        assert_eq!(stale.code.as_str(), "models.configuration.revision_conflict");
    }
}

//! Desktop commands use fixed installation and Vault roots provided by Core.
use aura_config::SettingsFacade;
use aura_core_base::route_failures as failure;
use aura_domain_common::{CommandInvocationId, WorkspaceId};
use aura_network_control::AuthenticatedConfigurationChannelIdentity;
mod canvas;
#[cfg(test)]
mod canvas_place_tests;
pub mod errors;
mod import;
#[cfg(test)]
mod import_tests;
#[cfg(test)]
mod rebuild_tests;
mod vector_model;

pub struct RequestAuthority {
    pub authority: AuthenticatedConfigurationChannelIdentity,
    pub command: Option<CommandInvocationId>,
}
use aura_memory::*;
use serde_json::Value;

fn workspace(
    runtime: Option<&aura_workspace::WorkspaceRuntime>,
    id: Option<WorkspaceId>,
) -> anyhow::Result<Option<MemoryWorkspace>> {
    id.map(|workspace_id| {
        let runtime =
            runtime.ok_or_else(|| anyhow::anyhow!(failure::MEMORY_WORKSPACE_UNAVAILABLE))?;
        let resolver = runtime.resolver(workspace_id)?;
        resolver.verify_root_identity()?;
        Ok(MemoryWorkspace { workspace_id, root: resolver.canonical_root().to_path_buf() })
    })
    .transpose()
}
fn forget_vault(
    memory: &MemoryService,
    runtime: Option<&aura_workspace::WorkspaceRuntime>,
    request: &MemoryVaultRequest,
) -> anyhow::Result<std::sync::Arc<Vault>> {
    let project = if request.scope == MemoryScope::Project {
        workspace(runtime, request.workspace_id)?
    } else {
        None
    };
    Ok(memory.desktop_vault(request.scope, project.as_ref())?)
}

pub fn resolve_vault(
    memory: &MemoryService,
    runtime: Option<&aura_workspace::WorkspaceRuntime>,
    request: &MemoryVaultRequest,
) -> anyhow::Result<std::sync::Arc<Vault>> {
    forget_vault(memory, runtime, request)
}

fn decode<T: serde::de::DeserializeOwned>(params: Value) -> anyhow::Result<T> {
    Ok(serde_json::from_value(params)?)
}
pub fn run(
    memory: &MemoryService,
    settings: &SettingsFacade,
    runtime_workspace: Option<&aura_workspace::WorkspaceRuntime>,
    authority: RequestAuthority,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    #[cfg(feature = "memory-test-profile")]
    if aura_core_base::memory_test_profile::is_embed_method(method) {
        return Ok(serde_json::to_value(
            memory.embedding_controls()?.record_online(decode(params)?)?,
        )?);
    }
    #[cfg(feature = "memory-test-profile")]
    if aura_core_base::memory_test_profile::is_association_method(method) {
        return Ok(serde_json::to_value((memory.embedding_controls()?.association_recording)(
            decode(params)?,
        )?)?);
    }
    if method.starts_with("memory.canvas.") {
        return canvas::run(memory, runtime_workspace, &authority, method, params);
    }
    if method.starts_with("memory.vector_model.") {
        return vector_model::run(memory, settings, &authority, method, params);
    }
    if method.starts_with("memory.import.") {
        return import::run(memory, runtime_workspace, method, params);
    }
    let actor = WriteActor { kind: "settings_repair".into(), ..Default::default() };
    let result = match method {
        "memory.instructions.get" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(aura_personal_instructions::view(
                &settings.paths().locations.data_root,
            ))?
        }
        "memory.instructions.save" => serde_json::to_value(aura_personal_instructions::save(
            &settings.paths().locations.data_root,
            decode(params)?,
        )?)?,
        "memory.instructions.restore" => {
            serde_json::to_value(aura_personal_instructions::restore(
                &settings.paths().locations.data_root,
                decode(params)?,
            )?)?
        }
        "memory.vault.forget" | "memory.vault.restore" => {
            let input: MemoryForgetRequest = decode(params)?;
            let vault = forget_vault(memory, runtime_workspace, &input.vault)?;
            let action = if method == "memory.vault.forget" {
                MemoryForgetAction::Forget
            } else {
                MemoryForgetAction::Restore
            };
            let actor = WriteActor { kind: "user".into(), ..Default::default() };
            let (hash, status) =
                vault.change_forgotten(input.id, &input.expected_hash, action, &actor)?;
            let inverse = match action {
                MemoryForgetAction::Forget => MemoryForgetAction::Restore,
                MemoryForgetAction::Restore => MemoryForgetAction::Forget,
            };
            serde_json::to_value(MemoryForgetResult {
                id: input.id,
                status,
                hash: hash.clone(),
                undo: MemoryForgetUndo {
                    action: inverse,
                    request: MemoryForgetRequest { expected_hash: hash, ..input },
                },
            })?
        }
        "memory.vault.forgotten" => {
            let input: MemoryForgottenListRequest = decode(params)?;
            let vault = forget_vault(memory, runtime_workspace, &input.vault)?;
            serde_json::to_value(vault.forgotten_page(input.after.as_ref())?)?
        }
        "memory.vault.standing.list" => {
            let input: MemoryStandingListRequest = decode(params)?;
            let workspace = workspace(runtime_workspace, input.vault.workspace_id)?;
            serde_json::to_value(
                memory
                    .desktop_vault(input.vault.scope, workspace.as_ref())?
                    .standing_page(input.after.as_ref())?,
            )?
        }
        "memory.vault.standing.set" => {
            let input: MemoryStandingSetRequest = decode(params)?;
            let workspace = workspace(runtime_workspace, input.vault.workspace_id)?;
            let updated = memory
                .desktop_vault(input.vault.scope, workspace.as_ref())?
                .set_standing(input.id, &input.expected_hash, input.enabled)?;
            let _ = memory.sync_canvas_metadata_only();
            serde_json::to_value(updated)?
        }
        "memory.settings.get" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(settings.memory_settings())?
        }
        "memory.semantic.models" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(memory.embedding_controls()?.choices())?
        }
        "memory.semantic.retry" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            let controls = memory.embedding_controls()?;
            memory.retry_semantic();
            serde_json::to_value(controls.status())?
        }
        "memory.semantic.local.status" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(memory.embedding_controls()?.status())?
        }
        "memory.semantic.local.install" => {
            let input: MemoryLocalEmbeddingRequest = decode(params)?;
            serde_json::to_value(memory.embedding_controls()?.local.start(&input.model_id)?)?
        }
        "memory.semantic.local.cancel" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(memory.embedding_controls()?.local.cancel())?
        }
        "memory.semantic.local.uninstall" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            let outcome = memory.embedding_controls()?.local.uninstall()?;
            let current = settings.memory_settings();
            if current.settings.semantic_mode == aura_config::MemorySemanticMode::Local {
                let mut replacement = current.settings;
                replacement.semantic_mode = aura_config::MemorySemanticMode::Off;
                if replacement.semantic_model.is_some() {
                    replacement.semantic_model = Some(aura_config::MemorySemanticModel::Off);
                }
                replacement.semantic_endpoint_binding = None;
                settings.update_memory_settings(
                    current
                        .revision
                        .ok_or_else(|| anyhow::anyhow!("memory.settings_unavailable"))?,
                    &replacement,
                )?;
                memory.semantic_settings_changed();
            }
            serde_json::to_value(outcome)?
        }
        "memory.settings.update" => {
            let mut input: aura_config::MemorySettingsUpdate = decode(params)?;
            let previous = settings.memory_settings().settings;
            if let Some(canonical) = &previous.semantic_model
                && input.settings.semantic_model.as_ref() == Some(canonical)
                && input.settings.semantic_mode != canonical.mode()
            {
                // Legacy callers can still turn off a migrated selection.
                input.settings.semantic_model = match input.settings.semantic_mode {
                    aura_config::MemorySemanticMode::Off => {
                        Some(aura_config::MemorySemanticModel::Off)
                    }
                    aura_config::MemorySemanticMode::Local => {
                        Some(aura_config::MemorySemanticModel::Local)
                    }
                    aura_config::MemorySemanticMode::Online => None,
                };
            }
            if let Some(selection) = &input.settings.semantic_model {
                input.settings.semantic_mode = selection.mode();
                input.settings.semantic_online_model = None;
                input.settings.semantic_endpoint_binding =
                    if previous.semantic_model.as_ref() == Some(selection) {
                        previous.semantic_endpoint_binding.clone()
                    } else {
                        memory.embedding_controls()?.vector_model.binding(selection)?
                    };
            } else {
                input.settings.semantic_endpoint_binding = None;
            }
            if input.settings.semantic_model.is_none()
                && input.settings.semantic_mode == aura_config::MemorySemanticMode::Online
            {
                let selection = input
                    .settings
                    .semantic_online_model
                    .as_ref()
                    .ok_or_else(|| anyhow::anyhow!("memory.embedding_selection_required"))?;
                anyhow::ensure!(
                    memory.embedding_controls()?.choices().online.iter().any(|choice| {
                        choice.profile_id == selection.profile_id
                            && choice.binding == selection.binding
                    }),
                    "memory.embedding_selection_changed",
                );
            }
            settings.update_memory_settings(input.expected_revision, &input.settings)?;
            if previous.semantic_mode != input.settings.semantic_mode
                || previous.semantic_online_model != input.settings.semantic_online_model
                || previous.semantic_model != input.settings.semantic_model
            {
                memory.semantic_settings_changed();
            }
            serde_json::to_value(settings.memory_settings())?
        }
        "memory.vaults.get" => {
            let input: MemoryDesktopRequest = decode(params)?;
            let workspace = workspace(runtime_workspace, input.workspace_id)?;
            serde_json::to_value(memory.desktop_snapshot(workspace.as_ref())?)?
        }
        "memory.export.entry" => serde_json::to_value(memory.export_entry(&decode(params)?)?)?,
        "memory.export.chunk" => serde_json::to_value(memory.export_chunk(&decode(params)?)?)?,
        "memory.export.close" => serde_json::to_value(memory.close_export(&decode(params)?))?,
        "memory.vault.timeline" => {
            let input: MemoryTimelineRequest = decode(params)?;
            let w = workspace(runtime_workspace, input.vault.workspace_id)?;
            serde_json::to_value(
                memory.desktop_vault(input.vault.scope, w.as_ref())?.timeline(&input.query)?,
            )?
        }
        "memory.vault.read_many" => {
            let input: MemoryBatchReadRequest = decode(params)?;
            let w = workspace(runtime_workspace, input.vault.workspace_id)?;
            serde_json::to_value(
                memory.desktop_vault(input.vault.scope, w.as_ref())?.read_many(&input.ids)?,
            )?
        }
        "memory.vault.repair.apply" => {
            let input: MemoryDesktopRepairApply = decode(params)?;
            let workspace = workspace(runtime_workspace, input.vault.workspace_id)?;
            let vault = memory.desktop_vault(input.vault.scope, workspace.as_ref())?;
            serde_json::to_value(MemoryRepairResult {
                preview: vault.apply_repair(&input.preview_id, &actor)?,
                applied: true,
            })?
        }
        _ => {
            let input: MemoryVaultRequest = decode(params)?;
            let workspace = workspace(runtime_workspace, input.workspace_id)?;
            let vault = memory.desktop_vault(input.scope, workspace.as_ref())?;
            match method {
                "memory.vault.vectors.get" => serde_json::to_value(vault.vector_coverage())?,
                "memory.vault.vectors.rebuild" => {
                    serde_json::to_value(vault.request_vector_rebuild()?)?
                }
                "memory.vault.validate" => serde_json::to_value(vault.validation_report()?)?,
                "memory.vault.rebuild" => {
                    vault.rebuild()?;
                    serde_json::to_value(memory.desktop_status(&vault)?)?
                }
                "memory.vault.repair.preview" => {
                    serde_json::to_value(vault.preview_desktop_repair(&actor)?)?
                }
                "memory.export.prepare" => serde_json::to_value(memory.prepare_export(&vault)?)?,
                _ => anyhow::bail!(failure::ROUTE_UNHANDLED),
            }
        }
    };
    if serde_json::to_vec(&result)?.len() > 2 * 1024 * 1024 {
        anyhow::bail!(failure::MEMORY_RESPONSE_TOO_LARGE);
    }
    Ok(result)
}

use super::{decode, forget_vault};
use aura_memory::*;
use aura_workspace::WorkspaceRuntime;
use serde_json::Value;

pub(super) fn run(
    memory: &MemoryService,
    runtime: Option<&WorkspaceRuntime>,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let vault = |request| forget_vault(memory, runtime, request);
    let snapshot = match method {
        "memory.import.projects" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            let projects = runtime
                .map(WorkspaceRuntime::canvas_workspaces)
                .transpose()?
                .unwrap_or_default()
                .into_iter()
                .filter(|project| project.online_root.is_some())
                .map(|project| MemoryImportProject { workspace_id: project.id, name: project.name })
                .collect();
            return Ok(serde_json::to_value(MemoryImportProjects {
                projects,
                default_model: None,
            })?);
        }
        "memory.import.prepare" => {
            let input: MemoryImportPrepare = decode(params)?;
            memory.prepare_import(vault(&input.vault)?.as_ref(), &input)?
        }
        "memory.import.switch_mode" => {
            let input: MemoryImportSwitchMode = decode(params)?;
            memory.switch_import_mode(vault(&input.vault)?.as_ref(), &input)?
        }
        "memory.import.get" => {
            let input: MemoryImportQuery = decode(params)?;
            vault(&input.vault)?.import_status(input.after)?
        }
        "memory.import.confirm" => {
            let input: MemoryImportConfirm = decode(params)?;
            vault(&input.vault)?.confirm_import(&input)?
        }
        "memory.import.advance" | "memory.import.cancel" => {
            let input: MemoryImportTaskRequest = decode(params)?;
            let vault = vault(&input.vault)?;
            if method == "memory.import.advance" {
                if let Some(after) = input.scan_after {
                    memory.scan_import(&vault, input.task_id, after)?
                } else {
                    memory.advance_import(&vault, input.task_id)?
                }
            } else {
                vault.cancel_import(input.task_id)?
            }
        }
        _ => anyhow::bail!(aura_core_base::route_failures::ROUTE_UNHANDLED),
    };
    Ok(serde_json::to_value(snapshot)?)
}

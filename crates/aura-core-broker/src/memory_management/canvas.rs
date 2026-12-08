use super::*;
use aura_workspace::WorkspaceRuntime;

pub(super) fn run(
    memory: &MemoryService,
    workspace: Option<&WorkspaceRuntime>,
    authority: &RequestAuthority,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let projects = workspace.map(projects).transpose()?.unwrap_or_default();
    let channel = authority.authority.authenticated_channel_id;
    let result = match method {
        "memory.canvas.open" => {
            serde_json::to_value(memory.canvas_open(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.pull" => {
            serde_json::to_value(memory.canvas_pull(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.list" => {
            serde_json::to_value(memory.canvas_list(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.neighbors" => {
            serde_json::to_value(memory.canvas_neighbors(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.explain" => {
            serde_json::to_value(memory.canvas_explain(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.details" => {
            serde_json::to_value(memory.canvas_details(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.fit" => {
            serde_json::to_value(memory.canvas_fit(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.place" => {
            let input = serde_json::from_value(params).map_err(|_| {
                aura_memory::MemoryError::Invalid("invalid canvas placement request")
            })?;
            serde_json::to_value(memory.canvas_stream_place(channel, input, &projects)?)?
        }
        "memory.canvas.hidden" => {
            serde_json::to_value(memory.canvas_hidden(decode(params)?, &projects)?)?
        }
        "memory.canvas.visibility" => {
            serde_json::to_value(memory.canvas_visibility(decode(params)?, &projects)?)?
        }
        "memory.canvas.wiki" => {
            serde_json::to_value(memory.canvas_wiki(channel, decode(params)?, &projects)?)?
        }
        "memory.canvas.tags" => {
            serde_json::to_value(memory.canvas_tags(channel, decode(params)?, &projects)?)?
        }
        _ => anyhow::bail!(failure::ROUTE_UNHANDLED),
    };
    anyhow::ensure!(
        serde_json::to_vec(&result)?.len() <= 2 * 1024 * 1024,
        failure::MEMORY_RESPONSE_TOO_LARGE
    );
    Ok(result)
}

fn projects(runtime: &WorkspaceRuntime) -> anyhow::Result<Vec<aura_memory::canvas::CanvasProject>> {
    Ok(runtime
        .canvas_workspaces()?
        .into_iter()
        .map(|workspace| {
            let online = workspace
                .online_root
                .map(|root| MemoryWorkspace { workspace_id: workspace.id, root });
            aura_memory::canvas::CanvasProject {
                id: workspace.id,
                name: workspace.name,
                online,
                epoch: workspace.epoch,
            }
        })
        .collect())
}

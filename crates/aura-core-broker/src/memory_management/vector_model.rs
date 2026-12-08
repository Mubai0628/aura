use super::*;

pub(super) fn run(
    memory: &MemoryService,
    settings: &SettingsFacade,
    authority: &RequestAuthority,
    method: &str,
    params: Value,
) -> anyhow::Result<Value> {
    let controls = memory.embedding_controls()?;
    let online = &controls.vector_model;
    Ok(match method {
        "memory.vector_model.get" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(online.selection())?
        }
        "memory.vector_model.update" => {
            let input: aura_config::VectorModelSettingsUpdate = decode(params)?;
            let current = settings.memory_settings();
            if let Some(actual) = current.revision
                && actual != input.expected_revision
            {
                return Err(aura_config::SettingsFacadeError::RevisionConflict {
                    module: aura_config::ConfigModule::Memory,
                    expected: input.expected_revision,
                    actual,
                }
                .into());
            }
            let mut replacement = current.settings;
            replacement.semantic_mode = input.semantic_model.mode();
            replacement.semantic_online_model = None;
            replacement.semantic_endpoint_binding = online.binding(&input.semantic_model)?;
            replacement.semantic_model = Some(input.semantic_model);
            settings.update_memory_settings(input.expected_revision, &replacement)?;
            memory.semantic_settings_changed();
            serde_json::to_value(online.selection())?
        }
        "memory.vector_model.endpoints" => {
            let _: aura_agent_domain::EmptyToolInput = decode(params)?;
            serde_json::to_value(online.endpoints())?
        }
        "memory.vector_model.models" => serde_json::to_value(online.models(decode(params)?)?)?,
        "memory.vector_model.probe" => serde_json::to_value(online.probe(
            decode(params)?,
            authority.command.ok_or_else(|| anyhow::anyhow!("no command id"))?,
            authority.authority,
        )?)?,
        _ => anyhow::bail!(failure::ROUTE_UNHANDLED),
    })
}

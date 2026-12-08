use super::*;

pub fn build_embedding_request_plan(
    endpoint: &ModelEndpointConfig,
    resolved_url: &str,
    context: &TransportOperationContext,
    body: Vec<u8>,
) -> Result<ProviderRequestPlan, ModelAdapterError> {
    let mut headers = [("accept", "application/json"), ("content-type", "application/json")]
        .into_iter()
        .map(|(name, value)| NonSecretProviderHeader {
            name: name.to_owned(),
            value: value.to_owned(),
            class: ProviderRequestHeaderClass::ProtocolFixed,
        })
        .collect::<Vec<_>>();
    for (name, value) in [
        ("openai-organization", &endpoint.openai_organization_id),
        ("openai-project", &endpoint.openai_project_id),
    ] {
        if let Some(value) = value {
            headers.push(NonSecretProviderHeader {
                name: name.to_owned(),
                value: value.clone(),
                class: ProviderRequestHeaderClass::SemanticRouting,
            });
        }
    }
    build_provider_request_plan_for_target(ProviderRequestPlanParts {
        method: "POST",
        resolved_request_url: resolved_url,
        auth_scheme: endpoint.auth_scheme,
        api_format: ModelApiFormat::OpenAiChatCompletions,
        operation_context: context,
        compatibility_removals: BTreeSet::new(),
        applied_output_token_field_alias: None,
        body,
        headers,
        tool_registry_snapshot_ref: None,
        tool_name_bindings: Vec::new(),
        historical_tool_call_wire_bindings: Vec::new(),
        session_id: None,
    })
}

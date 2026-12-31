use aura_model_adapter_openai_chat::OpenAiChatCompletionsAdapter;
use aura_model_domain::{ModelApiFormat, ModelFailureCategory, TransportAttemptKind};
use aura_model_fixtures::ModelProviderScenario;
use aura_model_transport::TransportRunTerminal;

use crate::gateway_protocols::{FixtureRequestShape, execute_fixture_with_shape};

#[tokio::test]
async fn unsupported_optional_parameter_is_not_removed_retried_or_learned() {
    let run = execute_fixture_with_shape(
        vec![ModelProviderScenario::UnsupportedOptionalParameter.response()],
        1,
        ModelApiFormat::OpenAiChatCompletions,
        "/v1/chat/completions",
        &OpenAiChatCompletionsAdapter,
        FixtureRequestShape::OptionalStreamOptions,
    )
    .await;

    let attempts = match &run.terminal {
        TransportRunTerminal::Failed { failure, attempts, .. } => {
            assert_eq!(failure.failure.category, ModelFailureCategory::UnsupportedParameter);
            assert_eq!(failure.failure.code, "unsupported_parameter");
            attempts
        }
        TransportRunTerminal::Completed { .. } => {
            panic!("unsupported optional parameter must not be silently removed")
        }
        TransportRunTerminal::Cancelled { .. } => {
            panic!("unsupported optional parameter unexpectedly cancelled")
        }
    };
    assert_eq!(attempts.len(), 1);
    assert_eq!(attempts[0].attempt_kind, TransportAttemptKind::Initial);
    assert!(attempts[0].request_evidence.compatibility_removals.is_empty());

    let first_body =
        serde_json::from_slice::<serde_json::Value>(&run.requests[0].body).expect("first body");
    assert_eq!(
        first_body,
        serde_json::json!({
            "model": "fixture-model",
            "stream": true,
            "stream_options": {"include_usage": true}
        })
    );
    assert!(attempts[0].request_evidence.canonical_body_artifact_id.is_none());
}

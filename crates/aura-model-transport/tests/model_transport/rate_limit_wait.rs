use std::{
    collections::{BTreeMap, BTreeSet, VecDeque},
    sync::{Arc, Mutex},
    time::{Duration, Instant},
};

use aura_domain_common::{
    ArtifactId, ContentHash, ContextProjectionSnapshotId, EndpointId, ModelContentBlockId,
    ModelExecutionSnapshotId, ModelProfileId, ModelStepId, NetworkRequestId,
    PromptBundleSnapshotId, ProviderId, Revision, ToolRegistrySnapshotId, TransportAttemptId,
    UtcTimestamp, jcs::CanonicalHashV1,
};
use aura_model_domain::{
    ChatInstructionRole, ChatOutputTokenField, EndpointAuthScheme, ModelAdapterIdentity,
    ModelApiFormat, ModelEndpointTimeouts, ModelExecutionSnapshot, ModelFailureCategory,
    ModelRequestPriority, ModelRetryClass, ModelRuntimeCapabilityFacts, ModelStreamEvent,
    NormalizedModelFailure, NormalizedModelOutput, NormalizedStopReason, PartialModelUsage,
    PersistedModelFailure, ProviderProtocolReference, ProviderRequestEvidence,
    ProviderRequestHeaderClass, ProviderRequestHeaderMetadata, ProviderRequestTargetMetadata,
    ResolvedModelRequestOptions, TransportAttemptKind, TransportAttemptRecord,
    TransportOperationContext,
};
use aura_model_transport::{
    EndpointGate, ModelAdapterError, ModelCancellationToken, ModelNetworkExecutor,
    ModelProtocolDecoder, ModelStreamDecoder, ModelTransport, ModelTransportError,
    ModelTransportExecution, NormalizedOutputBuilder, ProviderContinuationArtifact,
    ProviderErrorResponse, ProviderRequestFactory, ProviderRequestPlan, ProviderStreamFrame,
    RawStreamWriter, SseLimits, TransportEventChannel, TransportHttpBody, TransportHttpResponse,
    TransportRetryPolicy, TransportRunTerminal, TransportStore,
};
use aura_network_control::{NetworkControlError, RateLimitExceeded, RateLimitKind};
use aura_permission_domain::NormalizedOrigin;
use aura_tool_contract::ToolRegistrySnapshotRef;
use serde_json::Value;

enum ScriptedResponse {
    Error(ModelTransportError),
    Success,
}

struct FakeBody {
    chunks: VecDeque<Vec<u8>>,
}

impl TransportHttpBody for FakeBody {
    async fn next_chunk(&mut self) -> Result<Option<Vec<u8>>, ModelTransportError> {
        Ok(self.chunks.pop_front())
    }
}

#[derive(Clone)]
struct ScriptedNetwork {
    responses: Arc<Mutex<VecDeque<ScriptedResponse>>>,
    calls: Arc<Mutex<u32>>,
}

impl ScriptedNetwork {
    fn new(items: Vec<ScriptedResponse>) -> Self {
        Self { responses: Arc::new(Mutex::new(items.into())), calls: Arc::new(Mutex::new(0)) }
    }

    fn call_count(&self) -> u32 {
        *self.calls.lock().expect("call count")
    }
}

impl ModelNetworkExecutor for ScriptedNetwork {
    type Body = FakeBody;

    async fn open(
        &self,
        _snapshot: &ModelExecutionSnapshot,
        _request_plan: &ProviderRequestPlan,
        _attempt_id: TransportAttemptId,
        _client_request_id: NetworkRequestId,
        _fresh_connection: bool,
    ) -> Result<TransportHttpResponse<Self::Body>, ModelTransportError> {
        *self.calls.lock().expect("calls") += 1;
        match self.responses.lock().expect("responses").pop_front() {
            Some(ScriptedResponse::Error(error)) => Err(error),
            Some(ScriptedResponse::Success) => Ok(TransportHttpResponse {
                status: 200,
                headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
                body: FakeBody {
                    chunks: VecDeque::from(vec![
                        b"data: {\"type\":\"delta\",\"text\":\"recovered\"}\n\n".to_vec(),
                        b"data: {\"type\":\"complete\"}\n\n".to_vec(),
                    ]),
                },
            }),
            None => Err(ModelTransportError::Network(NetworkControlError::Transport(
                "unexpected extra attempt".to_owned(),
            ))),
        }
    }
}

#[derive(Default)]
struct StoreState {
    failures: Vec<PersistedModelFailure>,
    attempts: BTreeMap<TransportAttemptId, TransportAttemptRecord>,
}

#[derive(Clone, Default)]
struct MemoryStore {
    state: Arc<Mutex<StoreState>>,
}

#[derive(Default)]
struct MemoryWriter {
    bytes: Vec<u8>,
}

impl RawStreamWriter for MemoryWriter {
    fn append(&mut self, bytes: &[u8]) -> Result<(), ModelTransportError> {
        self.bytes.extend_from_slice(bytes);
        Ok(())
    }

    async fn finalize(self) -> Result<ArtifactId, ModelTransportError> {
        Ok(ArtifactId::new())
    }
}

impl TransportStore for MemoryStore {
    type Writer = MemoryWriter;

    async fn record_execution_snapshot(
        &self,
        _snapshot: &ModelExecutionSnapshot,
    ) -> Result<(), ModelTransportError> {
        Ok(())
    }

    async fn canonical_request_body_artifact(
        &self,
        _attempt_id: TransportAttemptId,
        _attempt_kind: TransportAttemptKind,
        _request_plan: &ProviderRequestPlan,
    ) -> Result<Option<ArtifactId>, ModelTransportError> {
        Ok(None)
    }

    async fn begin_raw_stream(
        &self,
        _attempt_id: TransportAttemptId,
    ) -> Result<Self::Writer, ModelTransportError> {
        Ok(MemoryWriter::default())
    }

    async fn provider_continuation_artifact(
        &self,
        _attempt_id: TransportAttemptId,
        _continuation: &ProviderContinuationArtifact,
    ) -> Result<ArtifactId, ModelTransportError> {
        Ok(ArtifactId::new())
    }

    async fn record_attempt(
        &self,
        attempt: &TransportAttemptRecord,
    ) -> Result<(), ModelTransportError> {
        self.state.lock().expect("state").attempts.insert(attempt.id, attempt.clone());
        Ok(())
    }

    async fn record_failure(
        &self,
        failure: &PersistedModelFailure,
    ) -> Result<(), ModelTransportError> {
        self.state.lock().expect("state").failures.push(failure.clone());
        Ok(())
    }

    async fn record_output(
        &self,
        _snapshot: &ModelExecutionSnapshot,
        _attempt_id: TransportAttemptId,
        _output: &NormalizedModelOutput,
    ) -> Result<(), ModelTransportError> {
        Ok(())
    }
}

struct StaticRequestFactory {
    endpoint_fingerprint: ContentHash,
    request_url: String,
}

impl ProviderRequestFactory for StaticRequestFactory {
    fn build_request(
        &self,
        operation_context: &TransportOperationContext,
        applied_compatibility_overrides: &BTreeSet<String>,
    ) -> Result<ProviderRequestPlan, ModelAdapterError> {
        let body = br#"{"stream":true}"#.to_vec();
        let url = url::Url::parse(&self.request_url).expect("fixture URL");
        Ok(ProviderRequestPlan {
            method: "POST".to_owned(),
            request_url: self.request_url.clone(),
            headers: vec![("content-type".to_owned(), "application/json".to_owned())],
            request_evidence: ProviderRequestEvidence {
                body_sha256: ContentHash::sha256(&body),
                body_byte_length: body.len() as u64,
                target: ProviderRequestTargetMetadata {
                    method: "POST".to_owned(),
                    origin: NormalizedOrigin {
                        scheme: url.scheme().to_owned(),
                        host: url.host_str().expect("host").to_owned(),
                        port: url.port_or_known_default().expect("port"),
                    },
                    path: url.path().to_owned(),
                    query_parameter_names: BTreeSet::new(),
                },
                headers: vec![ProviderRequestHeaderMetadata {
                    name: "content-type".to_owned(),
                    class: ProviderRequestHeaderClass::ContentMetadata,
                    non_secret_value: Some("application/json".to_owned()),
                }],
                compatibility_removals: applied_compatibility_overrides.clone(),
                applied_output_token_field_alias: None,
                adapter: ModelAdapterIdentity::v1(ModelApiFormat::OpenAiChatCompletions),
                operation_context: operation_context.clone(),
                tool_registry_snapshot_ref: Some(ToolRegistrySnapshotRef {
                    tool_registry_snapshot_id: ToolRegistrySnapshotId::new(),
                    registry_revision: Revision::INITIAL,
                    content_hash: CanonicalHashV1::sha256(b"rate-limit-reg"),
                }),
                tool_name_bindings: Vec::new(),
                historical_tool_call_wire_bindings: Vec::new(),
                canonical_body_artifact_id: None,
            },
            body,
            safe_optional_parameters: BTreeSet::new(),
        })
    }

    fn current_endpoint_fingerprint(&self) -> Result<ContentHash, ModelTransportError> {
        Ok(self.endpoint_fingerprint.clone())
    }
}

struct FixtureAdapter;

struct FixtureDecoder {
    output: NormalizedOutputBuilder,
    assistant_block: Option<ModelContentBlockId>,
}

impl ModelProtocolDecoder for FixtureAdapter {
    fn api_format(&self) -> ModelApiFormat {
        ModelApiFormat::OpenAiChatCompletions
    }

    fn create_stream_decoder(
        &self,
        snapshot: &ModelExecutionSnapshot,
    ) -> Box<dyn ModelStreamDecoder> {
        Box::new(FixtureDecoder {
            output: NormalizedOutputBuilder::new(snapshot.model_step_id),
            assistant_block: None,
        })
    }

    fn classify_http_error(&self, response: &ProviderErrorResponse) -> NormalizedModelFailure {
        NormalizedModelFailure {
            category: ModelFailureCategory::Transport,
            code: format!("fixture_http_{}", response.status),
            message: "fixture HTTP failure".to_owned(),
            retry_class: ModelRetryClass::NotRetryable,
            provider_status: Some(response.status),
            provider_request_id: response.provider_request_id.clone(),
            provider_error_ref: response.raw_error_artifact_id,
            partial_output_ref: None,
            transport_attempt_id: None,
        }
    }

    fn runtime_capability_facts(
        &self,
        _request_plan: &ProviderRequestPlan,
    ) -> ModelRuntimeCapabilityFacts {
        ModelRuntimeCapabilityFacts {
            api_format: ModelApiFormat::OpenAiChatCompletions,
            native_tool_channel_exposed: false,
            native_attachment_parts_present: false,
            reasoning_channel_observed: false,
            native_capability_names: Vec::new(),
        }
    }
}

impl ModelStreamDecoder for FixtureDecoder {
    fn push_frame(
        &mut self,
        frame: ProviderStreamFrame,
    ) -> Result<Vec<ModelStreamEvent>, ModelAdapterError> {
        let value: Value = serde_json::from_str(&frame.data).map_err(|_| {
            ModelAdapterError::protocol("fixture_json_invalid", "fixture event is invalid JSON")
        })?;
        match value.get("type").and_then(Value::as_str) {
            Some("delta") => {
                let text = value.get("text").and_then(Value::as_str).unwrap_or_default();
                let mut events = Vec::new();
                let block_id = if let Some(block_id) = self.assistant_block {
                    block_id
                } else {
                    let block_id =
                        self.output.start_assistant_block(Some(ProviderProtocolReference {
                            item_id: Some("item-1".to_owned()),
                            block_id: None,
                            index: Some(0),
                        }));
                    self.assistant_block = Some(block_id);
                    events.push(ModelStreamEvent::AssistantTextStarted { block_id });
                    block_id
                };
                self.output.append_assistant(block_id, text)?;
                events
                    .push(ModelStreamEvent::AssistantTextDelta { block_id, text: text.to_owned() });
                Ok(events)
            }
            Some("complete") => {
                let usage = PartialModelUsage {
                    input_tokens: Some(1),
                    output_tokens: Some(1),
                    total_tokens: Some(2),
                    reasoning_tokens: None,
                    cached_input_tokens: None,
                    cache_write_tokens: None,
                };
                self.output.update_usage(usage.clone());
                self.output.complete_response(NormalizedStopReason::EndTurn)?;
                Ok(vec![
                    ModelStreamEvent::UsageUpdated { usage },
                    ModelStreamEvent::ResponseCompleted {
                        stop_reason: NormalizedStopReason::EndTurn,
                    },
                ])
            }
            _ => Err(ModelAdapterError::protocol("fixture_unknown", "unknown event")),
        }
    }

    fn finish(&mut self) -> Result<NormalizedModelOutput, ModelAdapterError> {
        self.output.finish()
    }
}

fn test_snapshot() -> ModelExecutionSnapshot {
    ModelExecutionSnapshot {
        id: ModelExecutionSnapshotId::new(),
        model_step_id: ModelStepId::new(),
        provider_id: ProviderId::new(),
        endpoint_id: EndpointId::new(),
        model_profile_id: ModelProfileId::new(),
        provider_display_name: "Test".to_owned(),
        endpoint_display_name: "Test".to_owned(),
        model_name: "test-model".to_owned(),
        readable_ref: "test/test/test-model".to_owned(),
        api_format: ModelApiFormat::OpenAiChatCompletions,
        chat_output_token_field: Some(ChatOutputTokenField::MaxTokens),
        chat_instruction_role: Some(ChatInstructionRole::System),
        auth_scheme: EndpointAuthScheme::None,
        base_url: "https://api.example.test/v1".to_owned(),
        resolved_request_url: "https://api.example.test/v1/chat/completions".to_owned(),
        openai_organization_id: None,
        openai_project_id: None,
        anthropic_workspace_id: None,
        endpoint_config_revision: 1,
        model_config_revision: 1,
        runtime_effective_window_tokens: 128_000,
        historical_snapshot_max_tokens: 1_024,
        compaction_threshold_percent: None,
        request_options: ResolvedModelRequestOptions::output_only(128),
        historical_tool_call_wire_bindings: Vec::new(),
        credential_id: None,
        credential_revision: None,
        credential_binding_fingerprint: None,
        context_snapshot_id: ContextProjectionSnapshotId::new(),
        prompt_bundle_snapshot_id: PromptBundleSnapshotId::new(),
        endpoint_fingerprint: ContentHash::blake3(b"rate-limit-endpoint"),
        upload_limit_bytes_per_minute: 128 * 1024 * 1024,
        created_at: UtcTimestamp::now(),
    }
}

fn timeouts() -> ModelEndpointTimeouts {
    ModelEndpointTimeouts {
        connect_ms: 1_000,
        first_event_ms: 1_000,
        stream_idle_ms: 1_000,
        total_ms: Some(10_000),
    }
}

async fn run_scripted(
    responses: Vec<ScriptedResponse>,
    cancellation: &ModelCancellationToken,
) -> (TransportRunTerminal, u32, Vec<PersistedModelFailure>) {
    let snapshot = test_snapshot();
    let network = ScriptedNetwork::new(responses);
    let store = MemoryStore::default();
    let transport = ModelTransport::new(
        network.clone(),
        store.clone(),
        TransportRetryPolicy::new(
            Duration::from_millis(10),
            Duration::from_millis(50),
            Duration::from_secs(65),
        ),
        SseLimits::default(),
    );
    let gate = EndpointGate::new(snapshot.endpoint_id, 1).expect("gate");
    let (events, _rx) = TransportEventChannel::bounded(32);
    let factory = StaticRequestFactory {
        endpoint_fingerprint: snapshot.endpoint_fingerprint.clone(),
        request_url: snapshot.resolved_request_url.clone(),
    };
    let terminal = transport
        .execute(ModelTransportExecution {
            snapshot: &snapshot,
            endpoint_timeouts: &timeouts(),
            gate: &gate,
            priority: ModelRequestPriority::InteractiveParent,
            request_factory: &factory,
            adapter: &FixtureAdapter,
            initial_compatibility_overrides: BTreeSet::new(),
            cancellation,
            events: &events,
            retry_observer: None,
        })
        .await
        .expect("transport execution");
    let failures = store.state.lock().expect("state").failures.clone();
    (terminal, network.call_count(), failures)
}

#[tokio::test]
async fn upload_rate_limit_waits_for_retry_after_and_recovers_on_next_attempt() {
    let started = Instant::now();
    let (terminal, calls, failures) = run_scripted(
        vec![
            ScriptedResponse::Error(ModelTransportError::Network(
                NetworkControlError::RateLimited(RateLimitExceeded {
                    kind: RateLimitKind::PerOriginUploadBytes,
                    retry_after_ms: Some(120),
                }),
            )),
            ScriptedResponse::Success,
        ],
        &ModelCancellationToken::default(),
    )
    .await;

    assert!(started.elapsed() >= Duration::from_millis(100));
    assert_eq!(calls, 2);
    match terminal {
        TransportRunTerminal::Completed { attempts, .. } => {
            assert_eq!(attempts.len(), 2);
            assert_eq!(attempts[0].attempt_kind, TransportAttemptKind::Initial);
            assert_eq!(attempts[1].attempt_kind, TransportAttemptKind::TransparentRetry);
        }
        other => panic!("expected recovery after rate limit wait, got {other:?}"),
    }
    assert_eq!(failures.len(), 1);
    assert_eq!(failures[0].failure.code, "network.upload_rate_limited");
    assert_eq!(failures[0].failure.category, ModelFailureCategory::RateLimit);
}

#[tokio::test]
async fn cancellation_interrupts_long_rate_limit_wait_immediately() {
    let cancel = ModelCancellationToken::default();
    let cancel_trigger = cancel.clone();
    tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(80)).await;
        cancel_trigger.cancel();
    });

    let started = Instant::now();
    let (terminal, calls, _) = run_scripted(
        vec![ScriptedResponse::Error(ModelTransportError::Network(
            NetworkControlError::RateLimited(RateLimitExceeded {
                kind: RateLimitKind::PerOriginUploadBytes,
                retry_after_ms: Some(60_000),
            }),
        ))],
        &cancel,
    )
    .await;

    assert!(started.elapsed() < Duration::from_secs(2), "wait should cancel promptly");
    assert_eq!(calls, 1);
    assert!(matches!(terminal, TransportRunTerminal::Cancelled { .. }));
}

#[tokio::test]
async fn single_request_upload_overflow_fails_immediately_without_retry() {
    let (terminal, calls, _) = run_scripted(
        vec![ScriptedResponse::Error(ModelTransportError::Network(
            NetworkControlError::UploadLimitExceeded,
        ))],
        &ModelCancellationToken::default(),
    )
    .await;

    assert_eq!(calls, 1);
    match terminal {
        TransportRunTerminal::Failed { failure, attempts, .. } => {
            assert_eq!(attempts.len(), 1);
            assert_eq!(failure.failure.code, "transport.request_too_large");
        }
        other => panic!("expected non-retryable failure, got {other:?}"),
    }
}

#[tokio::test]
async fn transport_retries_use_fresh_connections_and_emit_waiting_then_connecting() {
    #[derive(Clone)]
    struct RecordingNetwork {
        fresh_flags: Arc<Mutex<Vec<bool>>>,
        remaining_failures: Arc<Mutex<u32>>,
    }
    impl ModelNetworkExecutor for RecordingNetwork {
        type Body = FakeBody;
        async fn open(
            &self,
            _snapshot: &ModelExecutionSnapshot,
            _request_plan: &ProviderRequestPlan,
            _attempt_id: TransportAttemptId,
            _client_request_id: NetworkRequestId,
            fresh_connection: bool,
        ) -> Result<TransportHttpResponse<Self::Body>, ModelTransportError> {
            self.fresh_flags.lock().expect("flags").push(fresh_connection);
            let mut rem = self.remaining_failures.lock().expect("rem");
            if *rem > 0 {
                *rem -= 1;
                return Err(ModelTransportError::Network(NetworkControlError::Transport(
                    aura_network_control::connect_failure::TLS_EOF.to_owned(),
                )));
            }
            Ok(TransportHttpResponse {
                status: 200,
                headers: vec![("content-type".to_owned(), "text/event-stream".to_owned())],
                body: FakeBody {
                    chunks: VecDeque::from(vec![
                        b"data: {\"type\":\"delta\",\"text\":\"ok\"}\n\n".to_vec(),
                        b"data: {\"type\":\"complete\"}\n\n".to_vec(),
                    ]),
                },
            })
        }
    }

    let snapshot = test_snapshot();
    let store = MemoryStore::default();
    let network = RecordingNetwork {
        fresh_flags: Arc::new(Mutex::new(Vec::new())),
        remaining_failures: Arc::new(Mutex::new(2)),
    };
    let observed_network = network.clone();
    let transport = ModelTransport::new(
        network,
        store,
        TransportRetryPolicy::new(
            Duration::from_millis(1),
            Duration::from_millis(5),
            Duration::from_secs(60),
        ),
        SseLimits::default(),
    );
    let gate = EndpointGate::new(snapshot.endpoint_id, 1).expect("gate");
    let (events, _receiver) = TransportEventChannel::bounded(32);
    let factory = StaticRequestFactory {
        endpoint_fingerprint: snapshot.endpoint_fingerprint.clone(),
        request_url: snapshot.resolved_request_url.clone(),
    };
    let retry_events = Arc::new(Mutex::new(Vec::new()));
    let sink = Arc::clone(&retry_events);
    let observer = move |event: aura_model_transport::TransportRetryEvent| {
        sink.lock().expect("events").push(match event {
            aura_model_transport::TransportRetryEvent::Waiting {
                next_attempt,
                max_attempts,
                ..
            } => format!("waiting:{next_attempt}/{max_attempts}"),
            aura_model_transport::TransportRetryEvent::Connecting { attempt, max_attempts } => {
                format!("connecting:{attempt}/{max_attempts}")
            }
        });
    };
    let terminal = transport
        .execute(ModelTransportExecution {
            snapshot: &snapshot,
            endpoint_timeouts: &timeouts(),
            gate: &gate,
            priority: ModelRequestPriority::InteractiveParent,
            request_factory: &factory,
            adapter: &FixtureAdapter,
            initial_compatibility_overrides: BTreeSet::new(),
            cancellation: &ModelCancellationToken::default(),
            events: &events,
            retry_observer: Some(&observer),
        })
        .await
        .expect("transport execution");
    assert!(matches!(terminal, TransportRunTerminal::Completed { .. }));
    assert_eq!(*observed_network.fresh_flags.lock().expect("flags"), vec![false, true, true]);
    assert_eq!(
        *retry_events.lock().expect("events"),
        vec!["waiting:2/3", "connecting:2/3", "waiting:3/3", "connecting:3/3"]
    );
}

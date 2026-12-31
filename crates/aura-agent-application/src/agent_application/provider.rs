//! The Model channel is derived from the actual configured Endpoint and the
//! prepared context. Tool mode and model-supplied channel flags are absent.
use super::*;
use aura_context_domain::*;
use aura_context_runtime::*;
use aura_core_broker::agent_store;
use aura_model_service::{model_channel, p05::P05Services};
use aura_model_transport::*;
use aura_persistence_v2::agent::stream;
use aura_security_contract::*;
use std::collections::BTreeSet;

#[derive(Clone)]
pub(super) struct Request {
    pub p05: P05Services,
    pub endpoint: ModelEndpointConfig,
    /// The one Store owner, so the read this authorizer performs runs on the same bounded section
    /// as every other Agent step instead of on whatever task the transport drives it from.
    pub store: Arc<agent_store::AgentStore>,
    pub identity: InvocationIdentity,
    pub logical: LogicalModelRequest,
    pub snapshot: ModelExecutionSnapshot,
    pub manifest: ModelEgressManifestV1,
    /// The bytes of the request's attachments (the browser's screenshots), in its order.
    pub attachments: Arc<[aura_model_domain::ResolvedModelAttachment]>,
    /// Another of the provider's connections is still untried in this run, so a temporary
    /// failure goes there instead of being retried on this one.
    pub single_attempt: bool,
    pub step_retry_streak: u32,
    pub backup_waiting: bool,
    /// The step asks again after the provider went silent in the middle of the answer of the
    /// step before it, so it waits longer for the provider's next bytes.
    pub idle_retry: bool,
}

/// The note at the end of a step's request that asks again after the provider went silent in the
/// middle of the answer of the step before it. Nothing before it changes, so the provider's cache
/// of the cut-off request still serves the rest.
pub(super) const IDLE_RETRY_NOTE: &str = "The previous attempt at this step was cut off: after the answer began, the provider sent nothing for too long, and none of it was kept. This can happen while one very large tool call is sent in a single piece; splitting large content into several smaller calls may help. This attempt waits longer.";

/// The note after an attempt stopped because its reasoning kept coming back to one passage before
/// any answer began.
const REASONING_RETRY_NOTE: &str = "The previous attempt at this step was stopped: its reasoning kept returning to the same passage without starting an answer, and none of it was kept. Decide the next step early and keep this response's reasoning short; that usually avoids it.";

/// The note after an attempt cut off because its answer ran past the connection's total time.
const TOTAL_RETRY_NOTE: &str = "The previous attempt at this step was cut off: the answer took longer than the connection allows, and none of it was kept. A shorter response may finish in time; large content can be split into several smaller calls.";

/// The note after an attempt leaked raw tool-call protocol markup into assistant text.
const LEAKED_TOOL_MARKUP_RETRY_NOTE: &str = "The previous attempt at this step was stopped: it wrote raw tool-call markup into plain text instead of calling tools through the tool interface, and none of it was kept. Issue each tool call through the structured tool interface with the exact declared tool names, and never emit XML or DSML tool tags in assistant text.";

/// The note that ends the request of a step asked again after the provider failed the step before
/// it with `code`, when that failure tells the model something it can act on. It is the last
/// message, after everything the cut-off request sent, so the provider's cache of that request
/// still serves the rest.
pub(super) fn retry_note(code: &str) -> Option<&'static str> {
    match code {
        aura_persistence_v2::model::transient_retry::STREAM_IDLE => Some(IDLE_RETRY_NOTE),
        "model_reasoning_loop" => Some(REASONING_RETRY_NOTE),
        "model_transport_total_timeout" => Some(TOTAL_RETRY_NOTE),
        aura_model_transport::LEAKED_TOOL_MARKUP => Some(LEAKED_TOOL_MARKUP_RETRY_NOTE),
        _ => None,
    }
}

/// The least a step that asks again after a silent stream waits for the provider's next bytes.
const IDLE_RETRY_MS: u64 = 600_000;

/// The connection's own timeouts, except that a step asking again after a silent stream waits
/// twice the connection's idle time for the next bytes, and ten minutes at least.
fn timeouts(endpoint: &ModelEndpointTimeouts, idle_retry: bool) -> ModelEndpointTimeouts {
    let mut timeouts = endpoint.clone();
    if idle_retry {
        timeouts.stream_idle_ms = timeouts.stream_idle_ms.saturating_mul(2).max(IDLE_RETRY_MS);
    }
    timeouts
}

/// The order an endpoint's queue serves a request in: a conversation's main agent first, its
/// sub-agents after it, a memory pass last.
fn priority(maintenance: bool, sub_agent: bool) -> ModelRequestPriority {
    if maintenance {
        ModelRequestPriority::Maintenance
    } else if sub_agent {
        ModelRequestPriority::ChildAgent
    } else {
        ModelRequestPriority::InteractiveParent
    }
}
impl Request {
    fn endpoint(&self) -> anyhow::Result<ModelEndpointConfig> {
        let endpoint = self.endpoint.clone();
        anyhow::ensure!(
            endpoint.id == self.snapshot.endpoint_id
                && aura_model_config::endpoint_fingerprint(&endpoint)?
                    == self.snapshot.endpoint_fingerprint,
            "model.endpoint_snapshot_mismatch"
        );
        let binding = self.p05.configuration_credential_preflight(&endpoint)?.credential_binding;
        anyhow::ensure!(
            binding.as_ref().map(|v| (
                v.credential_id,
                v.credential_revision,
                &v.credential_binding_fingerprint
            )) == self
                .snapshot
                .credential_id
                .zip(self.snapshot.credential_revision)
                .zip(self.snapshot.credential_binding_fingerprint.as_ref())
                .map(|((id, revision), hash)| (id, revision, hash)),
            "model.credential_changed"
        );
        Ok(endpoint)
    }
}
impl ProviderRequestFactory for Request {
    fn build_request(
        &self,
        operation: &TransportOperationContext,
        removed: &BTreeSet<String>,
    ) -> Result<ProviderRequestPlan, ModelAdapterError> {
        let input = ModelRequestCompilationInput {
            request: &self.logical,
            snapshot: &self.snapshot,
            resolved_attachments: &self.attachments,
            operation_context: operation,
            compatibility_removals: removed,
            applied_output_token_field_alias: None,
            session_id: self.identity.session_id,
        };
        match self.snapshot.api_format {
            ModelApiFormat::OpenAiChatCompletions => {
                aura_model_adapter_openai_chat::OpenAiChatCompletionsAdapter.compile_request(input)
            }
            ModelApiFormat::OpenAiResponses => {
                aura_model_adapter_openai_responses::OpenAiResponsesAdapter.compile_request(input)
            }
            ModelApiFormat::AnthropicMessages => {
                aura_model_adapter_anthropic::AnthropicMessagesAdapter.compile_request(input)
            }
        }
    }
    fn current_endpoint_fingerprint(&self) -> Result<ContentHash, ModelTransportError> {
        aura_model_config::endpoint_fingerprint(&self.endpoint().map_err(error)?).map_err(error)
    }
}
struct Facts<'a> {
    request: &'a Request,
}
impl ModelEgressAuthorizationFacts for Facts<'_> {
    fn session_model_channel_is_authorized(
        &self,
        session: SessionId,
        profile: ModelProfileId,
    ) -> bool {
        self.request.identity.session_id == Some(session)
            && profile == self.request.snapshot.model_profile_id
    }
    async fn persisted_event(
        &self,
        id: EventId,
    ) -> Result<Option<PersistedContextEventAuthorizationFact>, ModelEgressAuthorizationError> {
        // This fact is a real journal read on the egress verification chain, and the chain
        // is now awaitable from `authorize_model_request` down. It runs on the one Store owner's
        // bounded section, so a slow or unreachable journal is answered as a store fact
        // (`agent.store_refused` / `agent.store_unknown` / `agent.store_unavailable`) inside the
        // budget instead of parking a reactor worker on the shared journal mutex.
        let request = self.request;
        let session =
            request.identity.session_id.ok_or(ModelEgressAuthorizationError::FactStore)?;
        let step = match request.identity.agent_run_id {
            Some(run) => StoreStep::run(run, "agent.provider.persisted_event"),
            None => StoreStep::operation("agent.provider.persisted_event"),
        };
        // A user message a branch carried is checked against the text it carried.
        let user = request
            .store
            .read(step, move |db| {
                aura_persistence_v2::agent::model_context::egress_user_text(db, session, id)
            })
            .await
            .map_err(|_| ModelEgressAuthorizationError::FactStore)?;
        Ok(user.map(|text| PersistedContextEventAuthorizationFact {
            event_id: id,
            session_id: session,
            actor: PersistedContextEventActor::User,
            content_hash: ContentHash::sha256(text.as_bytes()),
            byte_length: text.len() as u64,
            excerpt: aura_context_domain::user_event_excerpt(id, &text)
                .map(|view| (ContentHash::sha256(view.as_bytes()), view.len() as u64)),
            model_visible: true,
            explicitly_user_authored: true,
        }))
    }
    fn source_grant_binding_is_valid(
        &self,
        _: SessionId,
        _: &ContextSourceRef,
        _: ModelEgressSourceKind,
        _: NetworkDataClass,
        _: &SourceAuthorizationBinding,
    ) -> Result<bool, ModelEgressAuthorizationError> {
        // External attachments and Browser shares are not acquired by this
        // minimal Core path. Never silently bless an unimplemented source.
        Ok(false)
    }
    /// A picture the user sent with a message of this conversation.
    async fn user_attachment(
        &self,
        session: SessionId,
        artifact: ArtifactId,
    ) -> Result<Option<(ContentHash, u64)>, ModelEgressAuthorizationError> {
        let request = self.request;
        if request.identity.session_id != Some(session) {
            return Ok(None);
        }
        let step = match request.identity.agent_run_id {
            Some(run) => StoreStep::run(run, "agent.provider.user_attachment"),
            None => StoreStep::operation("agent.provider.user_attachment"),
        };
        request
            .store
            .read(step, move |db| {
                aura_persistence_v2::agent::attachments::sent_by_user(db, session, artifact)
            })
            .await
            .map_err(|_| ModelEgressAuthorizationError::FactStore)
    }
}
impl ModelRequestAuthorizer for Request {
    async fn authorize_model_request(
        &self,
        snapshot: &ModelExecutionSnapshot,
        plan: &ProviderRequestPlan,
        attempt: TransportAttemptId,
        request_id: NetworkRequestId,
        fresh_connection: bool,
    ) -> Result<aura_network_control::ProviderTransportGatewayRequest, ModelTransportError> {
        if *snapshot != self.snapshot {
            return Err(error("model.snapshot_changed"));
        }
        // Boundary: this read is the authorizer's own pre-flight and this method is already
        // `async`, so it runs on the one Store owner's bounded section like every other Agent step.
        // A store that cannot serve it inside the budget answers `agent.store_refused` /
        // `agent.store_unknown` / `agent.store_unavailable`, and the transport reports that as the
        // model step's failure - it is never answered from a direct lock on the shared journal.
        {
            let step = match self.identity.agent_run_id {
                Some(run) => StoreStep::run(run, "agent.provider.owning_step"),
                None => StoreStep::operation("agent.provider.owning_step"),
            };
            let model_step_id = snapshot.model_step_id;
            self.store
                .read(step, move |db| {
                    aura_persistence_v2::model::agent_transport::owning_step(db, model_step_id)
                        .map(|_| ())
                })
                .await
                .map_err(error)?;
        }
        model_channel::authorize_request(
            &self.identity,
            &self.endpoint().map_err(error)?,
            snapshot,
            &self.manifest,
            &Facts { request: self },
            plan,
            attempt,
            request_id,
            fresh_connection || self.step_retry_streak > 0,
            UtcTimestamp::now(),
        )
        .await
        .map_err(error)
    }
}
fn error(value: impl std::fmt::Display) -> ModelTransportError {
    ModelTransportError::Store(value.to_string())
}

pub(super) async fn execute(
    app: &AgentApplication,
    request: Request,
    cancel: &ModelCancellationToken,
) -> anyhow::Result<TransportRunTerminal> {
    let endpoint = request.endpoint()?;
    let gate = app.gates.register_or_update(endpoint.id, endpoint.max_parallel_model_requests)?;
    let snapshot = request.snapshot.clone();
    let model_step = snapshot.model_step_id;
    // The step's live tool input is forgotten when this stream ends, however it ends.
    let _live = super::tool_input::Forget(model_step);
    let session = request.identity.session_id;
    let turn_task_id = request.identity.turn_task_id;
    let backup_waiting = request.backup_waiting;
    let single_attempt = request.single_attempt;
    let step_retry_streak = request.step_retry_streak;
    let (maintenance, sub_agent) = app
        .store
        .read(StoreStep::operation("memory.model.priority"), move |db| {
            let maintenance =
                aura_persistence_v2::model::memory_maintenance::binding(db, model_step)?.is_some();
            let sub_agent = match session {
                Some(session) => super::team::member_of(db, session)?.is_some(),
                None => false,
            };
            Ok((maintenance, sub_agent))
        })
        .await?;
    let timeouts = timeouts(&endpoint.timeouts, request.idle_retry);
    let stream_run = request.identity.agent_run_id;
    // From the wait for the endpoint to the last event, the conversation's answer is under way:
    // the sub-agents' watchdog counts that as progress, however long the answer streams.
    let _answering =
        request.identity.session_id.map(|session| app.execution.team.answering(session));
    let store = super::model_store::AgentModelStore {
        store: Arc::clone(&app.store),
        run: stream_run,
        snapshot: snapshot.clone(),
        hold_completion: app.hold_completion(),
    };
    // One shared gateway retains the normal persistent Grant/Credential boundary.
    let factory = request.clone();
    let network = CoreGatewayModelNetwork::new(app.p05.model_gateway.clone(), request);
    // The compiler and authorizer share the same frozen request, never a model
    // supplied network mode. A second immutable value is not a second authority.
    let (events, mut receive) = TransportEventChannel::bounded(128);
    let (base_backoff, max_backoff) = if cfg!(any(test, feature = "test-hooks")) {
        (std::time::Duration::from_millis(25), std::time::Duration::from_millis(100))
    } else {
        (std::time::Duration::from_secs(1), std::time::Duration::from_secs(4))
    };
    let policy =
        TransportRetryPolicy::new(base_backoff, max_backoff, std::time::Duration::from_secs(65));
    let max_display_attempts = MAX_TRANSPORT_ATTEMPTS.saturating_add(super::transient::MAX_RETRIES);
    let _ = step_retry_streak;
    let last_reason = std::sync::Mutex::new(String::from("连接模型服务波动"));
    let retry_observer = |event: TransportRetryEvent| {
        if maintenance {
            return;
        }
        let Some(turn_id) = turn_task_id else {
            return;
        };
        let now = UtcTimestamp::now();
        match event {
            TransportRetryEvent::Waiting { next_attempt, max_attempts, delay, failure } => {
                let reason = super::transient::retry_reason_label(&failure).to_owned();
                *last_reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner) =
                    reason.clone();
                let wait_until = UtcTimestamp::from_value(
                    now.value()
                        + time::Duration::milliseconds(
                            i64::try_from(delay.as_millis()).unwrap_or(i64::MAX),
                        ),
                );
                let display_max = if backup_waiting || single_attempt {
                    max_attempts
                } else {
                    max_display_attempts
                };
                super::retry_status::set(
                    turn_id,
                    aura_projection_contract::AgentModelRetryingView {
                        phase: aura_projection_contract::AgentModelRetryPhase::Waiting,
                        attempt: next_attempt,
                        max_attempts: display_max,
                        reason,
                        since: now,
                        wait_until: Some(wait_until),
                    },
                );
            }
            TransportRetryEvent::Connecting { attempt, max_attempts } => {
                let reason =
                    last_reason.lock().unwrap_or_else(std::sync::PoisonError::into_inner).clone();
                let display_max = if backup_waiting || single_attempt {
                    max_attempts
                } else {
                    max_display_attempts
                };
                super::retry_status::set(
                    turn_id,
                    aura_projection_contract::AgentModelRetryingView {
                        phase: aura_projection_contract::AgentModelRetryPhase::Connecting,
                        attempt,
                        max_attempts: display_max,
                        reason,
                        since: now,
                        wait_until: None,
                    },
                );
            }
        }
    };
    let transport = ModelTransport::new(
        network,
        store,
        if factory.single_attempt {
            policy.single_request()
        } else if factory.backup_waiting {
            policy.without_temporary_retries()
        } else {
            policy
        },
        SseLimits::default(),
    );
    let decoder: &dyn ModelProtocolDecoder = match snapshot.api_format {
        ModelApiFormat::OpenAiChatCompletions => {
            &aura_model_adapter_openai_chat::OpenAiChatCompletionsAdapter
        }
        ModelApiFormat::OpenAiResponses => {
            &aura_model_adapter_openai_responses::OpenAiResponsesAdapter
        }
        ModelApiFormat::AnthropicMessages => {
            &aura_model_adapter_anthropic::AnthropicMessagesAdapter
        }
    };
    // Compaction polls the same transport beneath context preparation. Keep its streaming
    // state out of the enclosing future so those layers fit the runtime's worker stack.
    let mut execution = Box::pin(transport.execute(ModelTransportExecution {
        snapshot: &snapshot,
        endpoint_timeouts: &timeouts,
        gate: &gate,
        priority: priority(maintenance, sub_agent),
        request_factory: &factory,
        adapter: decoder,
        initial_compatibility_overrides: BTreeSet::new(),
        cancellation: cancel,
        events: &events,
        retry_observer: Some(&retry_observer),
    }));
    // The stream loop's event transaction is a real journal write, and it used to run
    // inline on this async task: a Provider that answered quickly could still park the reactor on
    // the shared journal mutex for as long as another writer held it. It is now one admitted,
    // receipted section on the same bounded Store owner as every other Agent step. A refusal means
    // the event provably was not persisted; an unknown answer means it may still commit under its
    // own permit. The two are neither merged nor retried.
    let stream_step = match stream_run {
        Some(run) => StoreStep::run(run, "agent.provider.stream_event"),
        None => StoreStep::operation("agent.provider.stream_event"),
    };
    // What arrives within `stream::BATCH` of the first event is stored in one transaction; only
    // one flush runs at a time so deltas stay strictly ordered without stalling the live stream.
    let (mut batch, mut due) = (Vec::new(), None);
    let mut in_flight: Option<
        std::pin::Pin<Box<dyn std::future::Future<Output = anyhow::Result<()>> + Send + '_>>,
    > = None;
    let result = loop {
        tokio::select! {
            result = &mut execution => {
                break result;
            }
            event = receive.recv() => {
                let event = event.ok_or_else(|| anyhow::anyhow!("model.event_channel_closed"))?;
                if let Some(session) = session {
                    app.execution.team.heard(session);
                }
                if let Some(turn_id) = turn_task_id
                    && matches!(
                        &event.event,
                        ModelStreamEvent::AssistantTextDelta { .. }
                            | ModelStreamEvent::ReasoningDelta { .. }
                            | ModelStreamEvent::ToolCallStarted { .. }
                            | ModelStreamEvent::ResponseCompleted { .. }
                    )
                {
                    super::retry_status::clear(turn_id);
                }
                // A tool call's growing input is only counted; nothing of it is stored.
                if !super::tool_input::observe(&event) {
                    batch.push(event);
                    due = due.or_else(|| Some(tokio::time::Instant::now() + stream::BATCH));
                }
            }
            res = async { in_flight.as_mut().expect("guarded").await }, if in_flight.is_some() => {
                in_flight = None;
                res?;
                if !batch.is_empty() {
                    due = Some(tokio::time::Instant::now());
                }
            }
            () = tokio::time::sleep_until(due.unwrap_or_else(tokio::time::Instant::now)),
                if due.is_some() && in_flight.is_none() => {
                due = None;
                let events = std::mem::take(&mut batch);
                if !events.is_empty() {
                    in_flight = Some(Box::pin(flush_stream_batch(
                        app,
                        stream_step,
                        stream_run,
                        events,
                        cancel,
                    )));
                }
            }
        }
    };
    if let Some(flush) = in_flight {
        flush.await?;
    }
    while let Ok(event) = receive.try_recv() {
        if !super::tool_input::observe(&event) {
            batch.push(event);
        }
    }
    flush_stream_batch(app, stream_step, stream_run, batch, cancel).await?;
    Ok(result?)
}

async fn flush_stream_batch(
    app: &AgentApplication,
    step: StoreStep,
    run: Option<AgentRunId>,
    events: Vec<aura_model_domain::ModelStreamEventEnvelope>,
    cancel: &ModelCancellationToken,
) -> anyhow::Result<()> {
    if events.is_empty() {
        return Ok(());
    }
    match app
        .store
        .write_retained(step, move |journal| {
            journal.database.unit_of_work(|tx| stream::append_all(tx, &events))
        })
        .await
    {
        Ok(_) => Ok(()),
        Err(agent_store::StoreError::Unknown { receipt: Some(receipt), operation, waited_ms }) => {
            if !cancel.is_cancelled()
                && app.follow_late_write(run, receipt, cancel).await == Some(true)
            {
                return Ok(());
            }
            Err(anyhow::Error::new(agent_store::StoreError::Unknown {
                operation,
                waited_ms,
                receipt: Some(receipt),
            }))
        }
        Err(error) => Err(anyhow::Error::new(error)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_sub_agents_request_queues_after_its_main_agents_and_a_memory_pass_after_both() {
        assert_eq!(priority(false, false), ModelRequestPriority::InteractiveParent);
        assert_eq!(priority(false, true), ModelRequestPriority::ChildAgent);
        assert_eq!(priority(true, false), ModelRequestPriority::Maintenance);
        assert_eq!(priority(true, true), ModelRequestPriority::Maintenance);
    }

    #[test]
    fn a_step_asking_again_after_a_silent_stream_waits_twice_as_long_and_ten_minutes_at_least() {
        let endpoint = ModelEndpointTimeouts {
            connect_ms: 15_000,
            first_event_ms: 120_000,
            stream_idle_ms: 300_000,
            total_ms: None,
        };
        assert_eq!(timeouts(&endpoint, false), endpoint, "a first attempt keeps the connection's");
        let retry = timeouts(&endpoint, true);
        assert_eq!(retry.stream_idle_ms, 600_000);
        assert_eq!(
            (retry.connect_ms, retry.first_event_ms, retry.total_ms),
            (15_000, 120_000, None)
        );
        let short = ModelEndpointTimeouts { stream_idle_ms: 120_000, ..endpoint.clone() };
        assert_eq!(timeouts(&short, true).stream_idle_ms, 600_000, "ten minutes at least");
        let long = ModelEndpointTimeouts { stream_idle_ms: 900_000, ..endpoint };
        assert_eq!(timeouts(&long, true).stream_idle_ms, 1_800_000, "twice a longer idle time");
    }

    #[test]
    fn each_retry_note_is_one_canonical_line() {
        let stream_idle = aura_persistence_v2::model::transient_retry::STREAM_IDLE;
        for code in [
            stream_idle,
            "model_reasoning_loop",
            "model_transport_total_timeout",
            aura_model_transport::LEAKED_TOOL_MARKUP,
        ] {
            let note = retry_note(code).expect(code);
            assert_eq!(note.lines().count(), 1, "{code}");
            assert!(!note.chars().any(char::is_control), "{code}");
            assert!(note.starts_with("The previous attempt at this step was "), "{code}");
        }
        assert!(IDLE_RETRY_NOTE.contains("cut off") && IDLE_RETRY_NOTE.contains("smaller calls"));
        assert!(REASONING_RETRY_NOTE.contains("Decide the next step early"));
        assert!(TOTAL_RETRY_NOTE.contains("longer than the connection allows"));
        assert!(LEAKED_TOOL_MARKUP_RETRY_NOTE.contains("raw tool-call markup"));
        assert_eq!(retry_note("server_is_overloaded"), None, "an overload says nothing to act on");
    }
}

use std::{collections::BTreeSet, time::Duration};

use aura_model_domain::{
    ModelEndpointTimeouts, ModelFailureCategory, ModelRequestPriority, ModelStreamEvent,
    TransportAttemptState,
};
use aura_model_transport::{
    EndpointGate, ModelCancellationToken, ModelTransport, ModelTransportExecution, SseLimits,
    TransportEventChannel, TransportRetryPolicy, TransportRunTerminal,
};

use crate::transport::{
    FixtureAdapter, MemoryStore, StallingMode, StallingNetwork, StaticRequestFactory,
    assert_terminal_failure_event, snapshot,
};

#[tokio::test]
async fn cancelling_after_a_valid_event_discards_partial_stream_without_retrying() {
    let snapshot = snapshot();
    let network = StallingNetwork::new(StallingMode::StreamIdle);
    let observed_network = network.clone();
    let store = MemoryStore::default();
    let observed_store = store.clone();
    let model_transport = ModelTransport::new(
        network,
        store,
        TransportRetryPolicy::new(Duration::ZERO, Duration::ZERO, Duration::ZERO),
        SseLimits::default(),
    );
    let gate = EndpointGate::new(snapshot.endpoint_id, 1).expect("gate");
    let task_gate = gate.clone();
    let factory = StaticRequestFactory {
        endpoint_fingerprint: snapshot.endpoint_fingerprint.clone(),
        request_url: snapshot.resolved_request_url.clone(),
    };
    let cancellation = ModelCancellationToken::default();
    let task_cancellation = cancellation.clone();
    let timeout_settings = ModelEndpointTimeouts {
        connect_ms: 5_000,
        first_event_ms: 5_000,
        stream_idle_ms: 5_000,
        total_ms: None,
    };
    let (events, mut receiver) = TransportEventChannel::bounded(32);
    let task = tokio::spawn(async move {
        model_transport
            .execute(ModelTransportExecution {
                snapshot: &snapshot,
                endpoint_timeouts: &timeout_settings,
                gate: &task_gate,
                priority: ModelRequestPriority::InteractiveParent,
                request_factory: &factory,
                adapter: &FixtureAdapter,
                initial_compatibility_overrides: BTreeSet::new(),
                cancellation: &task_cancellation,
                events: &events,
                retry_observer: None,
            })
            .await
    });

    let mut observed_events = Vec::new();
    tokio::time::timeout(Duration::from_secs(1), async {
        loop {
            let envelope = receiver.recv().await.expect("stream event");
            let received_delta =
                matches!(envelope.event, ModelStreamEvent::AssistantTextDelta { .. });
            observed_events.push(envelope.event);
            if received_delta {
                break;
            }
        }
    })
    .await
    .expect("valid model event");
    cancellation.cancel();

    let terminal = task.await.expect("transport task").expect("transport execution");
    match terminal {
        TransportRunTerminal::Cancelled { cancellation, attempts } => {
            assert_eq!(cancellation.category, ModelFailureCategory::Cancelled);
            assert_eq!(cancellation.code, "model_transport_cancelled");
            assert_eq!(attempts.len(), 1);
            assert_eq!(attempts[0].state, TransportAttemptState::Cancelled);
            assert!(attempts[0].failure_id.is_none());
            assert!(attempts[0].first_byte_at.is_some());
            assert!(attempts[0].first_model_event_at.is_some());
            assert!(attempts[0].raw_stream_artifact_id.is_none());
        }
        TransportRunTerminal::Failed { .. } => panic!("cancelled stream must not be failed"),
        TransportRunTerminal::Completed { .. } => panic!("cancelled stream must not complete"),
    }
    while let Ok(envelope) = receiver.try_recv() {
        observed_events.push(envelope.event);
    }
    assert_eq!(observed_network.requests.lock().expect("requests").len(), 1);
    assert!(observed_store.state.lock().expect("store state").raw_artifacts.is_empty());
    assert!(observed_store.state.lock().expect("store state").failures.is_empty());
    assert_eq!(gate.metrics().expect("gate metrics").active_requests, 0);
    assert_terminal_failure_event(&observed_events, "model_transport_cancelled");
}

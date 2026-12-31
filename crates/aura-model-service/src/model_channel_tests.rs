use crate::model_channel::authorize_request;
use aura_context_domain::*;
use aura_context_runtime::*;
use aura_domain_common::*;
use aura_network_control::{
    CoreHttpClientGateway, InMemoryNetworkGrantStore, NetworkControlOptions,
};
use aura_security_contract::*;
use std::sync::Arc;
use tokio::io::{AsyncReadExt, AsyncWriteExt};

struct Sources {
    session: SessionId,
    profile: ModelProfileId,
    readable: bool,
}
impl ModelEgressAuthorizationFacts for Sources {
    fn session_model_channel_is_authorized(
        &self,
        session: SessionId,
        profile: ModelProfileId,
    ) -> bool {
        session == self.session && profile == self.profile
    }
    async fn persisted_event(
        &self,
        _: EventId,
    ) -> Result<Option<PersistedContextEventAuthorizationFact>, ModelEgressAuthorizationError> {
        Ok(None)
    }
    fn source_grant_binding_is_valid(
        &self,
        _: SessionId,
        _: &ContextSourceRef,
        _: ModelEgressSourceKind,
        _: NetworkDataClass,
        _: &SourceAuthorizationBinding,
    ) -> Result<bool, ModelEgressAuthorizationError> {
        Ok(self.readable)
    }
}

#[tokio::test]
async fn configured_loopback_provider_uses_real_gateway_without_tls_or_network_override() {
    let fixture = aura_contract_schema::canonical_fixture().expect("fixture");
    let mut snapshot = fixture.models.execution_snapshot.expect("snapshot");
    let mut endpoint =
        fixture.models.registry.expect("registry").endpoints[&snapshot.endpoint_id].clone();
    let mut identity = aura_contract_schema::v2_kernel_fixture()
        .expect("identity")
        .dispatch
        .operation
        .content
        .identity;
    identity.actor = InvocationActor::ParentAgent;
    identity.agent_run_id = Some(AgentRunId::new());
    identity.turn_task_id = Some(TurnTaskId::new());
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("fixture peer");
    endpoint.base_url = format!("http://{}/v1", listener.local_addr().expect("address"));
    endpoint.auth_scheme = aura_model_domain::EndpointAuthScheme::None;
    snapshot.auth_scheme = endpoint.auth_scheme;
    snapshot.endpoint_config_revision = endpoint.revision.value();
    snapshot.base_url = endpoint.base_url.clone();
    snapshot.resolved_request_url =
        aura_model_config::resolve_api_url(&endpoint.base_url, endpoint.api_format)
            .expect("url")
            .to_string();
    snapshot.endpoint_fingerprint =
        aura_model_config::endpoint_fingerprint(&endpoint).expect("fingerprint");
    snapshot.credential_id = None;
    snapshot.credential_revision = None;
    snapshot.credential_binding_fingerprint = None;
    snapshot.upload_limit_bytes_per_minute = 256 * 1024 * 1024;
    let text = "synthetic user file: -----BEGIN PRIVATE KEY----- example only";
    let manifest = ModelEgressManifestV1::new(
        snapshot.context_snapshot_id,
        vec![ModelEgressItem {
            ordinal: 1,
            source_ref: ContextSourceRef::Event { event_id: EventId::new() },
            source_kind: ModelEgressSourceKind::ExternalFileText,
            data_class: NetworkDataClass::UserFileContent,
            content_hash: ContentHash::sha256(text.as_bytes()),
            byte_length: text.len() as u64,
            authorization_basis: ModelEgressAuthorizationBasis::SourceGrants {
                bindings: vec![SourceAuthorizationBinding {
                    authorization: SourceAuthorizationRef::ExternalGrant {
                        external_grant_id: ExternalGrantId::new(),
                    },
                    authorization_revision: Revision::INITIAL,
                    binding_fingerprint: ContentHash::sha256(b"authorized read"),
                }],
            },
        }],
    )
    .expect("read binding, no separate egress approval");
    let mut evidence = fixture.models.provider_request_evidence.expect("request evidence");
    evidence.operation_context = aura_model_domain::TransportOperationContext::AgentModelAttempt {
        model_step_id: snapshot.model_step_id,
        model_execution_snapshot_id: snapshot.id,
        context_snapshot_id: snapshot.context_snapshot_id,
        prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
    };
    let body = serde_json::to_vec(&serde_json::json!({"input":text})).expect("body");
    evidence.body_sha256 = ContentHash::sha256(&body);
    evidence.body_byte_length = body.len() as u64;
    let plan = aura_model_transport::ProviderRequestPlan {
        method: "POST".into(),
        request_url: snapshot.resolved_request_url.clone(),
        headers: vec![("content-type".into(), "application/json".into())],
        body,
        safe_optional_parameters: Default::default(),
        request_evidence: evidence,
    };
    let mut facts = Sources {
        session: identity.session_id.expect("session"),
        profile: snapshot.model_profile_id,
        readable: true,
    };
    let request = authorize_request(
        &identity,
        &endpoint,
        &snapshot,
        &manifest,
        &facts,
        &plan,
        TransportAttemptId::new(),
        NetworkRequestId::new(),
        false,
        UtcTimestamp::now(),
    )
    .await
    .expect("configured authority");
    assert_eq!(
        request.rate_limit_override,
        Some(aura_network_control::ProviderRateLimitOverride {
            provider_id: snapshot.provider_id,
            upload_bytes_per_window: 256 * 1024 * 1024,
        })
    );
    facts.readable = false;
    assert!(
        authorize_request(
            &identity,
            &endpoint,
            &snapshot,
            &manifest,
            &facts,
            &plan,
            TransportAttemptId::new(),
            NetworkRequestId::new(),
            false,
            UtcTimestamp::now()
        )
        .await
        .is_err(),
        "revoked read denied"
    );
    facts.readable = true;
    let mut changed = endpoint.clone();
    changed.revision = Revision::new(endpoint.revision.value() + 1);
    assert!(
        authorize_request(
            &identity,
            &changed,
            &snapshot,
            &manifest,
            &facts,
            &plan,
            TransportAttemptId::new(),
            NetworkRequestId::new(),
            false,
            UtcTimestamp::now()
        )
        .await
        .is_err(),
        "stale endpoint denied"
    );
    let expected = plan.body;
    let peer = tokio::spawn(async move {
        let (mut socket, _) = listener.accept().await.expect("connection");
        let mut bytes = Vec::new();
        let mut chunk = [0_u8; 4096];
        loop {
            let count = socket.read(&mut chunk).await.expect("request");
            assert!(count > 0);
            bytes.extend_from_slice(&chunk[..count]);
            if let Some(header_end) = bytes.windows(4).position(|v| v == b"\r\n\r\n")
                && bytes.len() >= header_end + 4 + expected.len()
            {
                assert_eq!(&bytes[header_end + 4..], &expected);
                break;
            }
            assert!(bytes.len() < 16_384);
        }
        socket.write_all(b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}").await.expect("response");
    });
    let gateway = CoreHttpClientGateway::new(
        Arc::new(InMemoryNetworkGrantStore::default()),
        None,
        NetworkControlOptions::default(),
    );
    let response = tokio::time::timeout(
        std::time::Duration::from_secs(10),
        gateway.execute_provider_transport(request),
    )
    .await
    .expect("bounded request")
    .expect("normal production gateway");
    assert_eq!(response.status, 200);
    assert_eq!(response.body, b"{\"ok\":true}");
    peer.await.expect("peer verified actual transmitted bytes");
}

#[tokio::test]
async fn two_providers_sharing_one_origin_enforce_independent_gateway_upload_buckets() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("shared origin peer");
    let addr = listener.local_addr().expect("addr");
    let base_url = format!("http://{addr}/v1");

    let peer = tokio::spawn(async move {
        // Expect exactly 2 HTTP requests to reach the wire (A1 and B1; A2 is rate-limited locally).
        for _ in 0..2 {
            let (mut socket, _) = listener.accept().await.expect("connection");
            let mut buf = Vec::new();
            let mut chunk = [0_u8; 4096];
            loop {
                let count = socket.read(&mut chunk).await.expect("read");
                if count == 0 {
                    break;
                }
                buf.extend_from_slice(&chunk[..count]);
                if let Some(end) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&buf[..end]);
                    let len = headers
                        .lines()
                        .find_map(|line| {
                            let (k, v) = line.split_once(':')?;
                            k.eq_ignore_ascii_case("content-length")
                                .then(|| v.trim().parse::<usize>().ok())
                                .flatten()
                        })
                        .unwrap_or(0);
                    if buf.len() >= end + 4 + len {
                        break;
                    }
                }
            }
            socket
                .write_all(
                    b"HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: 11\r\nConnection: close\r\n\r\n{\"ok\":true}",
                )
                .await
                .expect("write");
        }
    });

    let build_request = |provider_id: ProviderId, upload_limit: u64, body_bytes: Vec<u8>| {
        let base_url = base_url.clone();
        async move {
            let fixture = aura_contract_schema::canonical_fixture().expect("fixture");
            let mut snapshot = fixture.models.execution_snapshot.expect("snapshot");
            let mut endpoint =
                fixture.models.registry.expect("registry").endpoints[&snapshot.endpoint_id].clone();
            let mut identity = aura_contract_schema::v2_kernel_fixture()
                .expect("identity")
                .dispatch
                .operation
                .content
                .identity;
            identity.actor = InvocationActor::ParentAgent;
            identity.agent_run_id = Some(AgentRunId::new());
            identity.turn_task_id = Some(TurnTaskId::new());

            endpoint.provider_id = provider_id;
            endpoint.base_url = base_url;
            endpoint.auth_scheme = aura_model_domain::EndpointAuthScheme::None;
            snapshot.provider_id = provider_id;
            snapshot.auth_scheme = endpoint.auth_scheme;
            snapshot.endpoint_config_revision = endpoint.revision.value();
            snapshot.base_url = endpoint.base_url.clone();
            snapshot.resolved_request_url =
                aura_model_config::resolve_api_url(&endpoint.base_url, endpoint.api_format)
                    .expect("url")
                    .to_string();
            snapshot.endpoint_fingerprint =
                aura_model_config::endpoint_fingerprint(&endpoint).expect("fingerprint");
            snapshot.credential_id = None;
            snapshot.credential_revision = None;
            snapshot.credential_binding_fingerprint = None;
            snapshot.upload_limit_bytes_per_minute = upload_limit;

            let manifest = ModelEgressManifestV1::new(snapshot.context_snapshot_id, vec![])
                .expect("empty manifest");
            let mut evidence = fixture.models.provider_request_evidence.expect("evidence");
            evidence.operation_context =
                aura_model_domain::TransportOperationContext::AgentModelAttempt {
                    model_step_id: snapshot.model_step_id,
                    model_execution_snapshot_id: snapshot.id,
                    context_snapshot_id: snapshot.context_snapshot_id,
                    prompt_bundle_snapshot_id: snapshot.prompt_bundle_snapshot_id,
                };
            evidence.body_sha256 = ContentHash::sha256(&body_bytes);
            evidence.body_byte_length = body_bytes.len() as u64;
            let plan = aura_model_transport::ProviderRequestPlan {
                method: "POST".into(),
                request_url: snapshot.resolved_request_url.clone(),
                headers: vec![("content-type".into(), "application/json".into())],
                body: body_bytes,
                safe_optional_parameters: Default::default(),
                request_evidence: evidence,
            };
            let facts = Sources {
                session: identity.session_id.expect("session"),
                profile: snapshot.model_profile_id,
                readable: true,
            };
            authorize_request(
                &identity,
                &endpoint,
                &snapshot,
                &manifest,
                &facts,
                &plan,
                TransportAttemptId::new(),
                NetworkRequestId::new(),
                false,
                UtcTimestamp::now(),
            )
            .await
            .expect("authorized")
        }
    };

    let gateway = CoreHttpClientGateway::new(
        Arc::new(InMemoryNetworkGrantStore::default()),
        None,
        NetworkControlOptions::default(),
    );
    let provider_a = ProviderId::new();
    let provider_b = ProviderId::new();
    let payload =
        serde_json::to_vec(&serde_json::json!({ "input": "x".repeat(180) })).expect("body");
    assert!(payload.len() > 180 && payload.len() < 260);

    // Provider A (300-byte window): first request succeeds, second hits local upload rate limit.
    let req_a1 = build_request(provider_a, 300, payload.clone()).await;
    let res_a1 = gateway.execute_provider_transport(req_a1).await.expect("a1 ok");
    assert_eq!(res_a1.status, 200);

    let req_a2 = build_request(provider_a, 300, payload.clone()).await;
    let err_a2 = gateway.execute_provider_transport(req_a2).await.expect_err("a2 rate limited");
    match err_a2 {
        aura_network_control::NetworkControlError::RateLimited(exceeded) => {
            assert_eq!(exceeded.kind, aura_network_control::RateLimitKind::PerOriginUploadBytes);
            assert!(exceeded.retry_after_ms.is_some());
        }
        other => panic!("expected PerOriginUploadBytes rate limit, got {other:?}"),
    }

    // Provider B on the exact same origin has its own independent bucket and succeeds.
    let req_b1 = build_request(provider_b, 1_000, payload).await;
    let res_b1 = gateway.execute_provider_transport(req_b1).await.expect("b1 unaffected");
    assert_eq!(res_b1.status, 200);

    peer.await.expect("peer handled 2 requests");
}

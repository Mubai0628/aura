use super::*;
use aura_config::{AuraPaths, ConfigModule, ModuleConfigValidator};
use aura_domain_common::UtcTimestamp;
use aura_memory_domain::{MemoryTestEmbedKind, MemoryTestEmbedRequest};
use aura_memory_embedding::{EmbeddingInput, EmbeddingKind};
use aura_model_domain::{
    AddManualModelInput, CatalogMatchState, CreateModelEndpointInput, CreateModelProviderInput,
    EndpointAuthScheme, ModelCatalogMetadata, ModelDiscoveryMode, ModelEndpointTimeouts,
    ModelProviderSource,
};
use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
use serde_json::json;
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::{TcpListener, TcpStream},
    sync::mpsc,
    thread,
    time::Duration,
};

#[test]
fn selected_embedding_uses_the_gateway_audit_and_rescans_each_payload() {
    let temp = tempfile::tempdir().expect("isolated process data");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let validators: BTreeMap<_, Arc<dyn ModuleConfigValidator>> = BTreeMap::from([(
        ConfigModule::Models,
        Arc::new(aura_model_config::ModelConfigValidator) as Arc<dyn ModuleConfigValidator>,
    )]);
    let settings = SettingsFacade::open_with_validators(paths, validators).expect("test settings");
    let runtime = RuntimeInstanceId::new();
    let database = temp.path().join("data/aura.db");
    let PersistenceStartup::Ready(persistence) = PersistenceCoordinator::start(
        PersistenceOptions::new(database.clone(), temp.path().join("data/artifacts"), runtime),
    )
    .expect("persistence") else {
        panic!("ready disposable database")
    };
    let p05 = P05Services::open(
        Arc::new(persistence),
        settings.clone(),
        "aura.desktop.test.embedding".parse().expect("namespace"),
        aura_core_base::sync_boundary::SyncBoundary::open(),
    )
    .expect("P05");
    let listener = TcpListener::bind("127.0.0.1:0").expect("loopback endpoint");
    let url = format!("http://{}/v1", listener.local_addr().expect("fixture endpoint"));
    let (requests, received) = mpsc::channel();
    let changing_settings = settings.clone();
    thread::spawn(move || {
        for result in listener.incoming().take(3) {
            let request = respond(result.expect("loopback connection"), |body| {
                if body["input"] == json!(["change selection mid-batch"]) {
                    let current = changing_settings.memory_settings();
                    changing_settings
                        .update_memory_settings(2, &aura_config::MemorySettings::default())
                        .expect("disable during the request");
                    changing_settings
                        .update_memory_settings(3, &current.settings)
                        .expect("restore the same selection at a newer revision");
                }
            });
            requests.send(request).expect("capture exact sent body");
        }
    });

    let now = UtcTimestamp::now();
    let (snapshot, provider_id) = p05
        .model_config
        .create_provider(
            1,
            CreateModelProviderInput {
                display_name: "Synthetic Embedding Provider".into(),
                source: ModelProviderSource::Custom { catalog_provider_id: None },
            },
            now,
        )
        .expect("provider");
    let (snapshot, endpoint_id) = p05
        .model_config
        .create_endpoint(
            snapshot.revision,
            CreateModelEndpointInput {
                provider_id,
                display_name: "Loopback Embedding".into(),
                api_format: ModelApiFormat::OpenAiResponses,
                base_url: url.clone(),
                discovery_mode: ModelDiscoveryMode::Automatic,
                chat_output_token_field: None,
                chat_instruction_role: None,
                auth_scheme: EndpointAuthScheme::None,
                openai_organization_id: None,
                openai_project_id: None,
                anthropic_workspace_id: None,
                timeouts: ModelEndpointTimeouts {
                    connect_ms: 500,
                    first_event_ms: 1000,
                    stream_idle_ms: 1000,
                    total_ms: Some(5000),
                },
                max_parallel_model_requests: 1,
            },
            now,
        )
        .expect("endpoint");
    let (snapshot, model) = p05
        .model_config
        .create_manual_model(
            snapshot.revision,
            AddManualModelInput {
                endpoint_id,
                provider_model_name: "fixture-embed".into(),
                display_name: None,
                notes: None,
                context_window_tokens: Some(512),
            },
            now,
        )
        .expect("profile");
    let configured = ConfiguredOnlineEmbedding::new(p05.clone(), settings.clone(), runtime);
    assert!(
        configured.choices().is_empty(),
        "a profile without an embedding catalog type is ineligible"
    );
    let catalog = catalog();
    p05.model_config
        .update(snapshot.revision, |registry| {
            let profile =
                registry.models.get_mut(&model.model_profile_id).expect("fixture profile");
            profile.enabled = true;
            profile.catalog = Some(catalog);
            Ok(())
        })
        .expect("catalog model reference");
    let choice = configured.choices().remove(0);
    assert_eq!(choice.endpoint, format!("{url}/embeddings"));
    assert!(matches!(choice.catalog_match, MemoryEmbeddingCatalogMatch::Matched));
    assert!(choice.calibrated_dimensions.is_empty());
    let selection = MemoryOnlineEmbedding {
        profile_id: choice.profile_id,
        binding: choice.binding,
        dimensions: 2,
    };
    assert!(matches!(configured.selected(&selection), Err(EmbeddingError::SelectionChanged)));
    assert!(received.try_recv().is_err());

    settings
        .update_memory_settings(
            1,
            &aura_config::MemorySettings {
                semantic_mode: MemorySemanticMode::Online,
                semantic_online_model: Some(selection.clone()),
                ..Default::default()
            },
        )
        .expect("explicit user selection");
    assert!(matches!(configured.selection(selection.clone()), Err(EmbeddingError::Uncalibrated)));
    assert!(received.try_recv().is_err(), "uncalibrated embedding does not go out");
    // The release table is shared by every installation, so it cannot name this user's profile.
    let measured = json!({"minimum_cosine":0.72,"rrf_k":40,"aggregation":"maximum"});
    let calibrated = ConfiguredOnlineEmbedding::with_calibrations(
        p05.clone(),
        settings.clone(),
        runtime,
        &json!({"fixture/fixture-embed/2": measured}).to_string(),
    );
    assert_eq!(calibrated.choices()[0].calibrated_dimensions, [2]);
    let (_, profile) = calibrated
        .selection(selection.clone())
        .expect("calibration follows the catalog model and dimensions");
    assert_eq!(profile, serde_json::from_value(measured).expect("calibrated profile"));
    assert!(received.try_recv().is_err(), "the lookup sends nothing");
    let request = |kind, texts: Vec<&str>| MemoryTestEmbedRequest {
        kind,
        texts: texts.into_iter().map(str::to_owned).collect(),
        expected_revision: 2,
    };
    assert_eq!(
        configured.record_batch(request(MemoryTestEmbedKind::Query, vec!["not calibrated"])),
        Err(EmbeddingError::Uncalibrated)
    );
    let source = configured
        .source(selection.clone(), &configured.selected(&selection).expect("selected fixture"))
        .expect("transport fixture uses an explicit test profile");
    let secret_marker = ["-----BEGIN", "PRIVATE", "KEY-----"].join(" ");
    assert_eq!(
        source.encode(&[EmbeddingInput { text: &secret_marker, kind: EmbeddingKind::Note }]),
        Err(EmbeddingError::Credentials)
    );
    assert!(received.try_recv().is_err(), "refusal did not reach the Provider");
    assert_eq!(
        calibrated
            .record_batch(request(MemoryTestEmbedKind::Note, vec!["well formed", &secret_marker])),
        Err(EmbeddingError::Credentials)
    );
    assert!(received.try_recv().is_err(), "a rejected batch sends no inputs");
    for (text, kind) in [
        ("Synthetic note body", MemoryTestEmbedKind::Note),
        ("Synthetic query", MemoryTestEmbedKind::Query),
    ] {
        let captured =
            calibrated.record_batch(request(kind, vec![text])).expect("loopback capture");
        assert_eq!(captured.vectors, [vec![1.0, 0.0]]);
        assert_eq!(captured.identity.model, "fixture-embed");
        assert_eq!(captured.identity.dimensions, 2);
        assert_eq!(
            captured.identity.endpoint_fingerprint,
            endpoint_fingerprint(
                &configured.selected(&selection).expect("current selection").endpoint
            )
            .expect("endpoint fingerprint")
        );
        let body =
            received.recv_timeout(Duration::from_secs(2)).expect("selected request observed");
        assert_eq!(body["input"], json!([text]));
        assert_eq!(body["model"], "fixture-embed");
    }

    assert_eq!(
        calibrated.record_batch(request(
            MemoryTestEmbedKind::Query,
            vec!["change selection mid-batch", "must not be sent with a stale selection"]
        )),
        Err(EmbeddingError::SelectionChanged)
    );
    let body = received.recv_timeout(Duration::from_secs(2)).expect("first input was sent");
    assert_eq!(body["input"], json!(["change selection mid-batch"]));
    assert!(received.try_recv().is_err());

    let connection = rusqlite::Connection::open(database).expect("audit read");
    let mut query = connection
        .prepare("SELECT record_json FROM transport_attempts")
        .expect("model audit table");
    let attempts = query
        .query_map([], |row| row.get::<_, String>(0))
        .expect("model attempts")
        .collect::<Result<Vec<_>, _>>()
        .expect("complete audit records");
    assert_eq!(attempts.len(), 3, "only the authorized requests ran");
    for raw in attempts {
        let attempt: aura_model_domain::TransportAttemptRecord =
            serde_json::from_str(&raw).expect("typed model audit");
        assert_eq!(attempt.state, aura_model_domain::TransportAttemptState::Completed);
        assert!(matches!(
            attempt.request_evidence.operation_context,
            TransportOperationContext::MemoryEmbedding { .. }
        ));
        assert!(
            attempt.raw_stream_artifact_id.is_none()
                && attempt.request_evidence.canonical_body_artifact_id.is_none()
        );
        assert!(!raw.contains("Synthetic note body") && !raw.contains("Synthetic query"));
    }
    settings.update_memory_settings(4, &aura_config::MemorySettings::default()).expect("disable");
    assert_eq!(
        source.encode(&[EmbeddingInput { text: "after disable", kind: EmbeddingKind::Query }]),
        Err(EmbeddingError::SelectionChanged)
    );
    assert_eq!(
        calibrated.record_batch(request(MemoryTestEmbedKind::Query, vec!["after disable"])),
        Err(EmbeddingError::SelectionChanged)
    );
}

#[test]
fn calibration_needs_the_matched_catalog_model_at_the_calibrated_dimensions() {
    let table: BTreeMap<String, HybridProfile> = serde_json::from_value(json!({
        "fixture/fixture-embed/2": {"minimum_cosine":0.72,"rrf_k":40,"aggregation":"maximum"}
    }))
    .expect("calibration table");
    let mut metadata = catalog();
    assert_eq!(calibrated(&table, &metadata, 2).expect("calibrated").rrf_k, 40);
    assert!(matches!(calibrated(&table, &metadata, 3), Err(EmbeddingError::Uncalibrated)));
    metadata.match_state = CatalogMatchState::Unmatched;
    assert!(matches!(calibrated(&table, &metadata, 2), Err(EmbeddingError::Uncalibrated)));
}

fn catalog() -> ModelCatalogMetadata {
    let models = aura_model_catalog::parse_models_dev_catalog(&serde_json::to_vec(&json!({
        "fixture": {"id":"fixture", "name":"Fixture",
            "models":{"fixture-embed":{"id":"fixture-embed","name":"Fixture embedding","type":"embedding",
                "limit":{"context":512}}}}
    })).expect("catalog wire")).expect("synthetic catalog");
    ModelCatalogMetadata {
        catalog_provider_id: "fixture".into(),
        catalog_model_id: "fixture-embed".into(),
        catalog_revision: Revision::INITIAL,
        catalog_content_hash: ContentHash::sha256(b"fixture catalog"),
        catalog_object_hash: ContentHash::sha256(b"fixture model"),
        snapshot: models["fixture"].models["fixture-embed"].clone(),
        match_state: CatalogMatchState::Matched,
        matched_at: None,
    }
}

fn respond(
    mut stream: TcpStream,
    before_reply: impl FnOnce(&serde_json::Value),
) -> serde_json::Value {
    stream.set_read_timeout(Some(Duration::from_secs(4))).expect("loopback only");
    let mut reader = BufReader::new(&stream);
    let mut first = String::new();
    reader.read_line(&mut first).expect("read request");
    assert!(first.starts_with("POST /v1/embeddings "), "{first}");
    let mut length = 0;
    loop {
        let mut header = String::new();
        assert_ne!(reader.read_line(&mut header).expect("header"), 0);
        if header == "\r\n" {
            break;
        }
        if let Some(bytes) = header.to_ascii_lowercase().strip_prefix("content-length:") {
            length = bytes.trim().parse().expect("fixture length");
        }
        assert!(!header.to_ascii_lowercase().starts_with("authorization:"));
    }
    let mut body = vec![0; length];
    reader.read_exact(&mut body).expect("request payload");
    let body = serde_json::from_slice(&body).expect("sent JSON");
    before_reply(&body);
    let response = json!({"model":"fixture-embed","data":[{"index":0,"embedding":[1.0,0.0]}]});
    let response = response.to_string();
    write!(stream, "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{response}", response.len()).expect("fixture response");
    body
}

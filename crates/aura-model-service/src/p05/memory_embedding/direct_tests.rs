use super::*;
use aura_config::{AuraPaths, ConfigModule, MemorySemanticModel, ModuleConfigValidator};
use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryWrite, VaultRoots,
    WriteActor, semantic::SemanticEngine,
};
use aura_model_domain::{
    CreateModelEndpointInput, CreateModelProviderInput, EndpointAuthScheme, ModelDiscoveryMode,
    ModelEndpointTimeouts, ModelProviderSource,
};
use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
use serde_json::{Value, json};
use std::{
    io::{BufRead, BufReader, Read, Write},
    net::TcpListener,
    thread,
};

#[test]
fn openai_and_aliyun_endpoint_selections_backfill_and_recall_on_loopback() {
    for (provider, model, dimensions, chat_format) in [
        ("openai", "text-embedding-3-small", 2, ModelApiFormat::OpenAiResponses),
        ("alibaba-cn", "qwen3.7-text-embedding-flash", 1024, ModelApiFormat::OpenAiChatCompletions),
    ] {
        exercise_backfill(provider, model, dimensions, chat_format, Case::Catalog);
    }
}

#[test]
fn a_forgotten_note_is_not_sent_on_a_transparent_retry() {
    exercise_backfill(
        "openai",
        "text-embedding-3-small",
        2,
        ModelApiFormat::OpenAiResponses,
        Case::ForgetDuringRetry,
    );
}

#[test]
fn a_custom_endpoint_requires_its_own_calibration_and_an_explicit_selection() {
    exercise_backfill(
        "openai",
        "text-embedding-3-small",
        2,
        ModelApiFormat::OpenAiResponses,
        Case::Custom,
    );
}

#[derive(Clone, Copy, PartialEq, Eq)]
enum Case {
    Catalog,
    Custom,
    ForgetDuringRetry,
}

fn exercise_backfill(
    provider: &'static str,
    model: &'static str,
    dimensions: u16,
    chat_format: ModelApiFormat,
    case: Case,
) {
    let forget_before_retry = case == Case::ForgetDuringRetry;
    let temp = tempfile::tempdir().expect("isolated TEMP directory");
    let paths = AuraPaths::from_roots(temp.path().join("config"), temp.path().join("data"));
    let validators: BTreeMap<_, Arc<dyn ModuleConfigValidator>> = BTreeMap::from([(
        ConfigModule::Models,
        Arc::new(aura_model_config::ModelConfigValidator) as Arc<dyn ModuleConfigValidator>,
    )]);
    let settings =
        SettingsFacade::open_with_validators(paths, validators).expect("fixture operation");
    let runtime = RuntimeInstanceId::new();
    let PersistenceStartup::Ready(persistence) =
        PersistenceCoordinator::start(PersistenceOptions::new(
            temp.path().join("fixture.db"),
            temp.path().join("artifacts"),
            runtime,
        ))
        .expect("fixture operation")
    else {
        panic!("isolated store")
    };
    let p05 = P05Services::open(
        Arc::new(persistence),
        settings.clone(),
        "aura.desktop.test.embedding".parse().expect("fixture operation"),
        aura_core_base::sync_boundary::SyncBoundary::open(),
    )
    .expect("fixture operation");
    let endpoint = TcpListener::bind("127.0.0.1:0").expect("fixture operation");
    let base_url = format!("http://{}/v1", endpoint.local_addr().expect("fixture operation"));
    let now = UtcTimestamp::now();
    let (snapshot, provider_id) = p05
        .model_config
        .create_provider(
            1,
            CreateModelProviderInput {
                display_name: "Loopback vector fixture".into(),
                source: if case == Case::Custom {
                    ModelProviderSource::Custom { catalog_provider_id: Some(provider.into()) }
                } else {
                    ModelProviderSource::ModelsDev { catalog_provider_id: provider.into() }
                },
            },
            now,
        )
        .expect("fixture operation");
    let (settings_snapshot, endpoint_id) = p05
        .model_config
        .create_endpoint(
            snapshot.revision,
            CreateModelEndpointInput {
                provider_id,
                display_name: "Embedding endpoint".into(),
                base_url,
                api_format: chat_format,
                discovery_mode: ModelDiscoveryMode::Disabled,
                auth_scheme: EndpointAuthScheme::None,
                chat_output_token_field: (chat_format == ModelApiFormat::OpenAiChatCompletions)
                    .then_some(aura_model_domain::ChatOutputTokenField::MaxTokens),
                chat_instruction_role: (chat_format == ModelApiFormat::OpenAiChatCompletions)
                    .then_some(aura_model_domain::ChatInstructionRole::System),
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
        .expect("fixture operation");
    assert!(settings_snapshot.registry.models.is_empty());
    let calibration_source = if case == Case::Custom { "127.0.0.1" } else { provider };
    let profile = ConfiguredOnlineEmbedding::with_calibrations(p05, settings.clone(), runtime, &json!({
        format!("{calibration_source}/{model}/{dimensions}"): {"minimum_cosine":0.85,"rrf_k":60,"aggregation":"maximum"}
    }).to_string());
    let selection = MemorySemanticModel::Online { endpoint_id, model: model.into(), dimensions };
    let binding = profile.binding(&selection).expect("fixture operation");
    assert!(matches!(profile.direct_selection(&selection), Err(EmbeddingError::SelectionChanged)));
    settings
        .update_memory_settings(
            1,
            &aura_config::MemorySettings {
                semantic_mode: MemorySemanticMode::Online,
                semantic_model: Some(selection.clone()),
                semantic_endpoint_binding: binding,
                ..Default::default()
            },
        )
        .expect("fixture operation");
    if case == Case::Custom {
        let catalog_only = ConfiguredOnlineEmbedding::with_calibrations(profile.p05.clone(), settings.clone(), runtime,
            &json!({format!("{provider}/{model}/{dimensions}"): {"minimum_cosine":0.85,"rrf_k":60,"aggregation":"maximum"}}).to_string());
        assert!(matches!(
            catalog_only.direct_selection(&selection),
            Err(EmbeddingError::Uncalibrated)
        ));
    }
    assert_eq!(profile.vector_model_settings().semantic_model, selection);
    assert_eq!(profile.endpoints().endpoints[0].endpoint_id, endpoint_id);
    let choices = profile
        .target_choices(aura_memory_domain::VectorModelsRequest { endpoint_id, manual_model: None })
        .expect("fixture operation");
    assert!(
        choices
            .models
            .iter()
            .any(|item| item.model == model && item.calibrated_dimensions == [dimensions])
    );

    let done = Arc::new(std::sync::atomic::AtomicBool::new(false));
    let stop = done.clone();
    let note_path = temp.path().join("memory/rule.md");
    let capture = thread::spawn(move || {
        let mut received = Vec::new();
        endpoint.set_nonblocking(true).expect("poll loopback");
        let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
        while received.len() < 3 && !stop.load(std::sync::atomic::Ordering::Acquire) {
            let (mut socket, _) = match endpoint.accept() {
                Ok(socket) => socket,
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    assert!(std::time::Instant::now() < deadline, "loopback fixture timed out");
                    thread::sleep(std::time::Duration::from_millis(2));
                    continue;
                }
                Err(error) => panic!("loopback listener: {error}"),
            };
            socket.set_nonblocking(false).expect("blocking fixture stream");
            let attempt = received.len();
            socket
                .set_read_timeout(Some(std::time::Duration::from_secs(5)))
                .expect("fixture operation");
            let mut reader = BufReader::new(&mut socket);
            let mut request = String::new();
            reader.read_line(&mut request).expect("fixture operation");
            assert!(request.starts_with("POST /v1/embeddings HTTP/"));
            let mut length = None;
            loop {
                let mut header = String::new();
                reader.read_line(&mut header).expect("fixture operation");
                if header.trim().is_empty() {
                    break;
                }
                if let Some((name, value)) = header.split_once(':')
                    && name.eq_ignore_ascii_case("content-length")
                {
                    length = Some(value.trim().parse::<usize>().expect("fixture operation"));
                }
            }
            let mut body = vec![0; length.expect("fixture operation")];
            reader.read_exact(&mut body).expect("fixture operation");
            let request: Value = serde_json::from_slice(&body).expect("fixture operation");
            assert_eq!(request["model"], model);
            if dimensions == 2 {
                assert_eq!(request["dimensions"], 2);
            } else {
                assert!(request.get("dimensions").is_none());
            }
            let inputs = request["input"].as_array().expect("fixture array");
            let mut unit = vec![0.0; dimensions as usize];
            unit[0] = 1.0;
            let payload = json!({"model":model,"data":(0..inputs.len()).rev().map(|index| json!({"index":index,"embedding":unit})).collect::<Vec<_>>()});
            if forget_before_retry && attempt == 0 {
                let original = std::fs::read_to_string(&note_path).expect("current source");
                let forgotten =
                    aura_memory::replace_status(&original, aura_memory::MemoryStatus::Forgotten)
                        .expect("forget fixture");
                std::fs::write(&note_path, forgotten).expect("external status change");
            }
            let (status, headers, body) = if attempt == 0 {
                ("429 Too Many Requests", "Retry-After: 0\r\n", "{}".to_owned())
            } else {
                ("200 OK", "", payload.to_string())
            };
            write!(socket, "HTTP/1.1 {status}\r\nContent-Type: application/json\r\n{headers}Content-Length: {}\r\nConnection: close\r\n\r\n{body}", body.len()).expect("fixture operation");
            received.push(inputs.clone());
        }
        received
    });
    let memory =
        MemoryService::new(VaultRoots::new(temp.path().join("memory"), temp.path().join("cache")));
    let engine =
        SemanticEngine::manual_profiled(move || profile.direct_selection(&selection).map(Some));
    memory.install_semantic_engine(engine.clone());
    let vault = memory.global_vault().expect("fixture operation");
    for (name, body) in [
        ("rule.md", "Restart the quartz lighthouse."),
        ("record.md", "Inspect the boring spindle."),
    ] {
        vault
            .write(
                &[MemoryWrite {
                    path: WorkspacePath::parse(name).expect("fixture operation"),
                    expected_hash: None,
                    note: MemoryDocument {
                        metadata: MemoryMetadata::new(MemoryScope::Global, "fact".into()),
                        body: body.into(),
                    },
                }],
                &WriteActor::default(),
            )
            .expect("fixture operation");
    }
    let rebuilt = engine.reconcile_now(&vault);
    if forget_before_retry {
        done.store(true, std::sync::atomic::Ordering::Release);
        let batches = capture.join().expect("loopback server");
        assert!(batches[0].iter().any(|text| text == "Restart the quartz lighthouse."));
        assert!(
            batches.iter().skip(1).flatten().all(|text| text != "Restart the quartz lighthouse."),
            "a retry included an obsolete note"
        );
        return;
    }
    rebuilt.expect("fixture operation");
    assert_eq!(vault.vector_coverage().covered, 2);
    let recall = aura_memory::recall::search(
        &[&vault],
        &aura_memory::MemorySearch {
            query: "Alternative wording for servicing machinery".into(),
            limit: Some(8),
            ..Default::default()
        },
        &[],
        None,
    );
    assert_eq!(recall.hits.len(), 2);
    assert_eq!(
        capture.join().expect("loopback server completed").iter().map(Vec::len).collect::<Vec<_>>(),
        [2, 2, 1]
    );
}

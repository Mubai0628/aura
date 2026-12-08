#![cfg(windows)]

use crate::support::{Fixture, actor};
use aura_domain_common::ContentHash;
use aura_memory::{
    MemorySearch, recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource,
    local::{ModelPackage, fixture_worker},
};
use std::{
    fs,
    io::{BufRead, Write},
    net::TcpListener,
    time::{Duration, Instant},
};

#[test]
fn crashed_or_hung_inference_worker_falls_back_and_restarts_for_the_same_recall() {
    let fake_endpoint = TcpListener::bind("127.0.0.1:0").expect("loopback egress witness");
    fake_endpoint.set_nonblocking(true).expect("observe without waiting");
    let text = format!(
        "# Cobalt ledger\nCompare both copies.\nFixture reference: http://{}/\n",
        fake_endpoint.local_addr().expect("loopback address")
    );
    let fixture = Fixture::project();
    fixture.vault.write(&[fixture.write("rules/cobalt.md", &text)], &actor()).expect("note");
    let runtime = fixture.temp.path().join("engine");
    fs::create_dir(&runtime).expect("isolated worker directory");
    let binary_fixture = b"local-runtime-test-fixture";
    fs::write(runtime.join("onnxruntime.dll"), binary_fixture).expect("fixture payload");
    let package: ModelPackage = serde_json::from_value(serde_json::json!({
        "id":"fixture", "title":"Fixture", "version":"1", "memory":{"loaded_bytes":0,"peak_bytes":0},
        "files":[{"path":"onnxruntime.dll", "license":"fixture", "download":{"url":"http://127.0.0.1/payload"},
            "bytes":binary_fixture.len(), "sha256":ContentHash::sha256(binary_fixture)}],
        "runtime":"onnxruntime.dll", "model":"onnxruntime.dll", "tokenizer":"onnxruntime.dll",
        "max_tokens":128,"input_bytes":512,"dimensions":2,"query_prefix":"","note_prefix":"",
        "pooling":"mean","normalization":"l2","quantization":"f32","runtime_version":"fixture",
        "retrieval":{"minimum_cosine":0.8,"rrf_k":60,"aggregation":"maximum"}
    }))
    .expect("package-shaped fixture");
    let source = fixture_worker(
        runtime,
        package,
        std::env::current_exe().expect("test program"),
        [
            "--ignored",
            "--exact",
            "semantic_process_failure::fixture_entrypoint",
            "--nocapture",
            "--test-threads=1",
        ]
        .map(str::to_string)
        .to_vec(),
        Duration::from_secs(1),
    )
    .expect("worker source");
    let engine_source = source.clone();
    let engine =
        SemanticEngine::manual(move || Ok(Some(engine_source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    let request = MemorySearch { query: "Cobalt ledger".into(), ..Default::default() };
    let search = || recall::search(&[&fixture.vault], &request, &[], None);

    let cold = search();
    assert!(cold.incomplete && cold.vector_revision.is_none());
    assert_eq!(cold.failures[0].kind.code(), EmbeddingError::Pending.code());
    assert_eq!(cold.hits[0].semantic_similarity, None);
    assert_eq!(
        source
            .encode(&[EmbeddingInput { kind: EmbeddingKind::Query, text: "preheat" }])
            .expect_err("cold encode cannot wait for the worker"),
        EmbeddingError::Pending,
    );
    let start = fixture.temp.path().join("allow-warmup");
    fs::write(&start, b"loaded").expect("unblock the test worker");
    wait_ready(source.as_ref());
    engine.reconcile_now(&fixture.vault).expect("first process can encode a note");
    for error in [EmbeddingError::Load, EmbeddingError::Timeout, EmbeddingError::InvalidResponse] {
        let fallback = search();
        assert!(fallback.incomplete);
        assert_eq!(fallback.failures[0].kind.code(), error.code());
        assert_eq!(fallback.hits[0].note.path, "rules/cobalt.md");
        assert_eq!(fallback.hits[0].semantic_similarity, None);
        let warming = search();
        assert!(warming.incomplete && warming.vector_revision.is_none());
        assert_eq!(warming.failures[0].kind.code(), EmbeddingError::Pending.code());
        wait_ready(source.as_ref());
    }
    let recovered = search();
    assert!(
        !recovered.incomplete && recovered.hits[0].semantic_similarity.is_some(),
        "{recovered:?}"
    );
    assert_eq!(
        fs::read_to_string(fixture.temp.path().join("encounters.txt")).expect("four queries"),
        "4"
    );
    assert!(
        matches!(fake_endpoint.accept(), Err(error) if error.kind() == std::io::ErrorKind::WouldBlock),
        "the local worker did not fetch the URL from the note"
    );
}

fn wait_ready(source: &dyn EmbeddingSource) {
    let deadline = Instant::now() + Duration::from_secs(15);
    while let Err(error) = source.prepare() {
        assert_eq!(error, EmbeddingError::Pending);
        assert!(Instant::now() < deadline, "worker did not preheat");
        std::thread::sleep(Duration::from_millis(10));
    }
}

#[test]
#[ignore = "entry point used only by the child process fixture"]
fn fixture_entrypoint() {
    if std::env::var_os("AURA_MEMORY_EMBEDDING_TEST_WORKER").is_none() {
        return;
    }
    let root = std::env::current_dir().expect("fixture package directory");
    let parent = root.parent().expect("fixture control directory");
    let input = std::io::stdin();
    let mut lines = input.lock().lines();
    let config: aura_memory_domain::embedding_worker::WorkerConfig = serde_json::from_str(
        &lines.next().expect("configuration frame").expect("configuration input"),
    )
    .expect("package configuration");
    let deadline = Instant::now() + Duration::from_secs(15);
    while !parent.join("allow-warmup").is_file() {
        assert!(Instant::now() < deadline);
        std::thread::sleep(Duration::from_millis(10));
    }
    let mut output = std::io::stdout().lock();
    writeln!(output, "\n{{\"ready\":{}}}", config.protocol).expect("ready frame");
    output.flush().expect("send fixture response");
    for line in lines {
        let request: aura_memory_domain::embedding_worker::Request<String> =
            serde_json::from_str(&line.expect("read request")).expect("encoding frame");
        if request.text == "Cobalt ledger" {
            let path = parent.join("encounters.txt");
            let attempt = fs::read_to_string(&path)
                .ok()
                .and_then(|text| text.parse::<u32>().ok())
                .unwrap_or(0)
                + 1;
            fs::write(path, attempt.to_string()).expect("remember attempt");
            match attempt {
                1 => std::process::exit(27),
                2 => std::thread::sleep(Duration::from_secs(60)),
                3 => {
                    writeln!(output, "{{\"broken\": true}}").expect("invalid frame");
                    output.flush().expect("send fixture response");
                    continue;
                }
                _ => {}
            }
        }
        writeln!(output, "{{\"vector\":[1.0,0.0],\"end_byte\":{}}}", request.text.len())
            .expect("encoding result");
        output.flush().expect("send fixture response");
    }
}

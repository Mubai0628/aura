use aura_domain_common::ContentHash;
use aura_memory_embedding::{
    EmbeddingError, EmbeddingSource,
    local::{ModelPackage, fixture_worker},
};
use serde_json::json;
use std::{
    fs,
    path::Path,
    time::{Duration, Instant},
};

const PAYLOAD: &[u8] = b"warm-up backoff fixture";

#[test]
fn failed_warmup_waits_before_verifying_and_starting_the_worker_again() {
    let temp = tempfile::tempdir().expect("isolated worker directory");
    let source = failing_worker(temp.path());
    let failure = first_failure(source.as_ref());
    assert_eq!(attempts(temp.path()), 1);
    // Automatic recall and the background sweep keep asking while the failure stands.
    let window = Instant::now() + Duration::from_millis(1_500);
    let mut answers = Vec::new();
    while Instant::now() < window {
        answers.push(source.prepare());
        std::thread::sleep(Duration::from_millis(20));
    }
    assert_eq!(attempts(temp.path()), 1, "each request verified and started the worker again");
    assert!(answers.iter().all(|answer| *answer == Err(failure)), "{answers:?}");

    // The failure is not permanent: a later request starts one new attempt.
    let deadline = Instant::now() + Duration::from_secs(20);
    while attempts(temp.path()) < 2 {
        assert!(Instant::now() < deadline, "the worker was never retried");
        let _ = source.prepare();
        std::thread::sleep(Duration::from_millis(50));
    }
    assert_eq!(first_failure(source.as_ref()), failure);
    assert_eq!(attempts(temp.path()), 2);
}

#[test]
fn explicit_retry_bypasses_the_warmup_backoff_once() {
    let temp = tempfile::tempdir().expect("isolated worker directory");
    let source = failing_worker(temp.path());
    let failure = first_failure(source.as_ref());
    assert_eq!(attempts(temp.path()), 1);
    assert_eq!(source.prepare(), Err(failure));
    source.clear_backoff();
    assert_eq!(source.prepare(), Err(EmbeddingError::Pending));
    assert_eq!(first_failure(source.as_ref()), failure);
    assert_eq!(attempts(temp.path()), 2);
    assert_eq!(source.prepare(), Err(failure));
    assert_eq!(attempts(temp.path()), 2);
}

fn failing_worker(parent: &Path) -> std::sync::Arc<dyn EmbeddingSource> {
    let root = parent.join("engine");
    fs::create_dir(&root).expect("package directory");
    fs::write(root.join("onnxruntime.dll"), PAYLOAD).expect("fixture payload");
    let package: ModelPackage = serde_json::from_value(json!({
        "id":"fixture", "title":"Fixture", "version":"1", "memory":{"loaded_bytes":0,"peak_bytes":0},
        "files":[{"path":"onnxruntime.dll", "license":"fixture", "download":{"url":"http://127.0.0.1/payload"},
            "bytes":PAYLOAD.len(), "sha256":ContentHash::sha256(PAYLOAD)}],
        "runtime":"onnxruntime.dll", "model":"onnxruntime.dll", "tokenizer":"onnxruntime.dll",
        "max_tokens":128,"input_bytes":512,"dimensions":2,"query_prefix":"","note_prefix":"",
        "pooling":"mean","normalization":"l2","quantization":"f32","runtime_version":"fixture",
        "retrieval":{"minimum_cosine":0.8,"rrf_k":60,"aggregation":"maximum"}
    }))
    .expect("package-shaped fixture");
    fixture_worker(
        root,
        package,
        std::env::current_exe().expect("test program"),
        ["--ignored", "--exact", "warmup_backoff::failing_warmup_entrypoint", "--test-threads=1"]
            .map(str::to_string)
            .to_vec(),
        Duration::from_secs(1),
    )
    .expect("worker source")
}

fn first_failure(source: &dyn EmbeddingSource) -> EmbeddingError {
    let deadline = Instant::now() + Duration::from_secs(15);
    loop {
        match source.prepare() {
            Err(EmbeddingError::Pending) => {
                assert!(Instant::now() < deadline, "warm-up never finished");
                std::thread::sleep(Duration::from_millis(10));
            }
            Err(error) => return error,
            Ok(()) => panic!("the fixture worker never becomes ready"),
        }
    }
}

fn attempts(parent: &Path) -> usize {
    fs::read_to_string(parent.join("attempts.txt")).map_or(0, |text| text.len())
}

#[test]
#[ignore = "entry point used only by the child process fixture"]
fn failing_warmup_entrypoint() {
    if std::env::var_os("AURA_MEMORY_EMBEDDING_TEST_WORKER").is_none() {
        return;
    }
    let root = std::env::current_dir().expect("fixture package directory");
    let path = root.parent().expect("fixture control directory").join("attempts.txt");
    let mut seen = fs::read_to_string(&path).unwrap_or_default();
    seen.push('x');
    fs::write(path, seen).expect("count warm-up attempt");
    std::process::exit(3);
}

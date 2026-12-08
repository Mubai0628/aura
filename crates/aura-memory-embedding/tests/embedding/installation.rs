use aura_domain_common::ContentHash;
use aura_memory_domain::MemoryLocalEmbeddingState as State;
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind,
    local::{LocalCatalog, LocalModels},
};
use aura_network_control::{
    CoreHttpClientGateway, InMemoryNetworkGrantStore, NetworkControlOptions,
};
use serde_json::{Value, json};
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::TcpListener,
    sync::{
        Arc,
        atomic::{AtomicUsize, Ordering},
    },
    thread,
    time::{Duration, Instant},
};

const RUNTIME: &[u8] = b"fixture portable runtime";
const MODEL: &[u8] = b"fixture model segment";

#[test]
fn accepts_only_a_checked_manifest() {
    assert!(LocalCatalog::release().is_ok());
    let mut value = manifest("http://127.0.0.1:80");
    for (field, bad) in [
        ("path", json!("../away")),
        ("bytes", json!(0)),
        ("sha256", json!({"algorithm":"blake3","hex":"12".repeat(32)})),
    ] {
        let mut changed = value.clone();
        changed["packages"][0]["files"][0][field] = bad;
        assert!(matches!(
            LocalCatalog::test_fixture(&changed.to_string()),
            Err(EmbeddingError::Manifest)
        ));
    }
    let mut unsafe_url = value.clone();
    unsafe_url["packages"][0]["files"][0]["download"]["url"] =
        json!("http://not-loopback.invalid/model");
    assert!(matches!(
        LocalCatalog::test_fixture(&unsafe_url.to_string()),
        Err(EmbeddingError::Manifest)
    ));
    value["version"] = json!(9);
    assert!(matches!(
        LocalCatalog::test_fixture(&value.to_string()),
        Err(EmbeddingError::Manifest)
    ));
}

#[test]
fn checks_download_bytes_and_digest_cleans_cancelled_jobs_retries_and_uninstalls() {
    let temp = tempfile::tempdir().expect("fixture TEMP");
    let root = temp.path().join("embedding");
    let server = Loopback::start();
    let catalog = LocalCatalog::test_fixture(&manifest(&server.url).to_string())
        .expect("trusted fixture catalog");
    let gateway = Arc::new(CoreHttpClientGateway::new(
        Arc::new(InMemoryNetworkGrantStore::default()),
        None,
        NetworkControlOptions::default(),
    ));
    let manager = LocalModels::new(
        root.clone(),
        catalog,
        gateway,
        Err(EmbeddingError::WorkerUnverified),
        || None,
        |_, _, _| {},
    );
    assert_eq!(manager.choices()[0].bytes, (RUNTIME.len() + MODEL.len()) as u64);
    assert!(matches!(manager.source(), Err(EmbeddingError::NotInstalled)));

    for mode in [1, 2] {
        server.mode.store(mode, Ordering::Release);
        manager.start("fixture-encoder").expect("enqueue test download");
        wait(|| manager.status().state == State::Failed);
        assert_eq!(manager.status().issue.as_deref(), Some(EmbeddingError::Integrity.code()));
        assert!(fs::read_dir(&root).expect("private asset root").next().is_none());
    }
    server.mode.store(3, Ordering::Release);
    manager.start("fixture-encoder").expect("start cancellable download");
    wait(|| {
        manager.status().received_bytes == RUNTIME.len() as u64
            && server.hanging.load(Ordering::Acquire) == 1
    });
    assert!(matches!(manager.start("fixture-encoder"), Err(EmbeddingError::Busy)));
    manager.cancel();
    wait(|| manager.status().state == State::Cancelled);
    assert!(fs::read_dir(&root).expect("private asset root").next().is_none());

    server.mode.store(0, Ordering::Release);
    manager.start("fixture-encoder").expect("retry the same package");
    wait(|| manager.status().state == State::Installed);
    let installed = root.join("installed");
    assert_eq!(fs::read(installed.join("onnxruntime.dll")).expect("verified runtime"), RUNTIME);
    assert_eq!(fs::read(installed.join("fixture-model")).expect("verified model"), MODEL);
    let (source, _) = manager.source().expect("lazy verified source");
    fs::write(installed.join("fixture-model"), b"locally changed").expect("tamper fixture");
    assert_eq!(source.prepare(), Err(EmbeddingError::Pending));
    wait(|| manager.status().state == State::NeedsReinstall);
    assert_eq!(
        source
            .encode(&[EmbeddingInput { text: "offline", kind: EmbeddingKind::Query }])
            .expect_err("modified file rejected before loading"),
        EmbeddingError::Modified,
    );
    assert_eq!(manager.status().state, State::NeedsReinstall);
    assert!(matches!(manager.source(), Err(EmbeddingError::Modified)));
    assert_eq!(manager.uninstall().expect("remove the owned files").state, State::NotInstalled);
    assert!(!installed.exists());
    assert!(root.starts_with(temp.path()));
    assert!(fs::read_dir(root).expect("private root").next().is_none());
}

#[test]
fn installs_only_the_manifest_zip_member_after_verifying_both_hashes() {
    use std::io::Cursor;
    use zip::{ZipWriter, write::SimpleFileOptions};

    let mut zip = ZipWriter::new(Cursor::new(Vec::new()));
    zip.start_file("runtime/onnxruntime.dll", SimpleFileOptions::default())
        .expect("create archive member");
    zip.write_all(RUNTIME).expect("write runtime payload");
    zip.start_file("runtime/other.dll", SimpleFileOptions::default())
        .expect("create archive member");
    zip.write_all(b"unlisted artifact").expect("write extra member");
    let bytes = zip.finish().expect("finish ZIP").into_inner();
    let server = Loopback::with_runtime(bytes.clone());
    let mut source = manifest(&server.url);
    source["packages"][0]["files"][0]["download"]["archive"] = json!({
        "bytes": bytes.len(), "sha256": ContentHash::sha256(&bytes),
        "member": "runtime/onnxruntime.dll"
    });

    for variant in [
        "valid",
        "wrong-archive-hash",
        "missing-member",
        "wrong-member-hash",
        "oversize",
        "required-signature",
    ] {
        let temp = tempfile::tempdir().expect("isolated install");
        let root = temp.path().join("embedding");
        let mut signed = source.clone();
        let file = &mut signed["packages"][0]["files"][0];
        match variant {
            "wrong-archive-hash" => {
                file["download"]["archive"]["sha256"] = json!(ContentHash::sha256(b"other ZIP"))
            }
            "missing-member" => file["download"]["archive"]["member"] = json!("runtime/absent.dll"),
            "wrong-member-hash" => file["sha256"] = json!(ContentHash::sha256(b"unrelated")),
            "oversize" => file["bytes"] = json!(RUNTIME.len() - 1),
            "required-signature" => file["authenticode"] = json!(true),
            _ => {}
        }
        let gateway = Arc::new(CoreHttpClientGateway::new(
            Arc::new(InMemoryNetworkGrantStore::default()),
            None,
            NetworkControlOptions::default(),
        ));
        let manager = LocalModels::new(
            root.clone(),
            LocalCatalog::test_fixture(&signed.to_string()).expect("fixture catalog"),
            gateway,
            Err(EmbeddingError::WorkerUnverified),
            || None,
            |_, _, _| {},
        );
        manager.start("fixture-encoder").expect("enqueue install");
        wait(|| !matches!(manager.status().state, State::Downloading | State::Verifying));
        if variant == "valid" {
            assert_eq!(manager.status().state, State::Installed);
            assert_eq!(
                fs::read(root.join("installed/onnxruntime.dll")).expect("installed member"),
                RUNTIME
            );
            assert_eq!(
                fs::read_dir(root.join("installed")).expect("installed inventory").count(),
                3
            );
            let (source, _) = manager.source().expect("model staged successfully");
            assert_eq!(source.prepare(), Err(EmbeddingError::Pending));
            wait(|| {
                manager.status().issue.as_deref() == Some(EmbeddingError::WorkerUnverified.code())
            });
        } else {
            assert_eq!(manager.status().state, State::Failed, "{variant}");
            assert!(
                fs::read_dir(&root).expect("no failed staging output").next().is_none(),
                "{variant}"
            );
        }
    }
}

fn manifest(base_url: &str) -> Value {
    let asset = |path: &str, name: &str, contents: &[u8]| {
        json!({
            "path": path, "download": {"url": format!("{base_url}/{name}")},
            "bytes": contents.len(), "sha256": ContentHash::sha256(contents),
        })
    };
    json!({"version":2,"packages":[{
        "id":"fixture-encoder","title":"Loopback fixture","version":"1","license":"fixture",
        "files":[asset("onnxruntime.dll","runtime",RUNTIME),asset("fixture-model","model",MODEL)],
        "runtime":"onnxruntime.dll","model":"fixture-model","tokenizer":"fixture-model",
        "retrieval":{"minimum_cosine":0.8,"rrf_k":60,"aggregation":"maximum"},
        "max_tokens":128,"input_bytes":512,"dimensions":2,"query_prefix":"","note_prefix":"",
        "pooling":"mean","normalization":"l2","quantization":"f32","runtime_version":"fixture"
    }]})
}

struct Loopback {
    url: String,
    mode: Arc<AtomicUsize>,
    hanging: Arc<AtomicUsize>,
}

impl Loopback {
    fn start() -> Self {
        Self::with_runtime(RUNTIME.to_vec())
    }

    fn with_runtime(contents: Vec<u8>) -> Self {
        let runtime = Arc::new(contents);
        let listener = TcpListener::bind("127.0.0.1:0").expect("loopback only");
        listener.set_nonblocking(true).expect("bounded test service");
        let url = format!("http://{}", listener.local_addr().expect("address"));
        let mode = Arc::new(AtomicUsize::new(0));
        let hanging = Arc::new(AtomicUsize::new(0));
        let server_mode = Arc::downgrade(&mode);
        let server_hanging = hanging.clone();
        thread::spawn(move || {
            while let Some(mode) = server_mode.upgrade() {
                match listener.accept() {
                    Ok((stream, _)) => {
                        let mode = mode.load(Ordering::Acquire);
                        let hanging = server_hanging.clone();
                        let runtime = runtime.clone();
                        thread::spawn(move || respond(stream, mode, &hanging, &runtime));
                    }
                    Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                        drop(mode);
                        thread::sleep(Duration::from_millis(10));
                    }
                    Err(_) => break,
                }
            }
        });
        Self { url, mode, hanging }
    }
}

fn respond(
    mut stream: std::net::TcpStream,
    mode: usize,
    hanging: &AtomicUsize,
    runtime_bytes: &[u8],
) {
    stream.set_nonblocking(false).expect("blocking accepted fixture socket");
    stream.set_read_timeout(Some(Duration::from_secs(5))).expect("loopback deadline");
    let mut request = String::new();
    let mut lines = BufReader::new(&stream);
    lines.read_line(&mut request).expect("test request");
    if request.is_empty() {
        return;
    }
    loop {
        let mut line = String::new();
        if lines.read_line(&mut line).expect("test header") == 0 || line == "\r\n" {
            break;
        }
    }
    let runtime = request.starts_with("GET /runtime ");
    if !runtime {
        assert!(request.starts_with("GET /model "), "{request}");
    }
    if !runtime && mode == 3 {
        hanging.fetch_add(1, Ordering::Release);
        thread::sleep(Duration::from_secs(3));
        return;
    }
    let wrong = vec![b'a'; MODEL.len()];
    let body: &[u8] = if runtime {
        runtime_bytes
    } else {
        match mode {
            1 => &MODEL[..MODEL.len() - 1],
            2 => &wrong,
            _ => MODEL,
        }
    };
    let _ = write!(
        stream,
        "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
        body.len()
    );
    let _ = stream.write_all(body);
}

fn wait(predicate: impl Fn() -> bool) {
    let start = Instant::now();
    while !predicate() {
        assert!(start.elapsed() < Duration::from_secs(10), "fixture progress timed out");
        thread::sleep(Duration::from_millis(20));
    }
}

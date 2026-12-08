use aura_domain_common::ContentHash;
use aura_memory_domain::{MemoryLocalEmbeddingState as State, MemoryLocalEmbeddingStatus};
use aura_memory_embedding::local::{LocalCatalog, LocalModels};
use aura_network_control::{
    CoreHttpClientGateway, InMemoryNetworkGrantStore, NetworkControlOptions,
};
use serde_json::json;
use std::{
    fs,
    io::{BufRead, BufReader, Write},
    net::{Shutdown, TcpListener, TcpStream},
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const RUNTIME: &[u8] = b"synthetic runtime";
const MODEL: &[u8] = b"synthetic model for a partial HTTP response";
const SPLIT: usize = 12;
type AssetRequest = (String, Option<usize>);
type Requests = Arc<Mutex<Vec<AssetRequest>>>;

#[derive(Clone, Copy)]
enum Fixture {
    Resume,
    EntireFile,
    RejectConnection,
    Refused,
    Exhaust,
}

#[test]
fn interrupted_bodies_continue_at_the_committed_offset_and_keep_the_verified_runtime() {
    let (final_state, requests, progress) = install(Fixture::Resume);
    assert_eq!(final_state.state, State::Installed);
    assert_eq!(
        requests,
        [
            ("/runtime".into(), None),
            ("/model".into(), None),
            ("/model".into(), Some(SPLIT)),
            ("/model".into(), Some(SPLIT)),
        ]
    );
    assert!(progress.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn a_server_that_ignores_range_restarts_only_the_incomplete_file() {
    let (final_state, requests, progress) = install(Fixture::EntireFile);
    assert_eq!(final_state.state, State::Installed);
    assert_eq!(
        requests,
        [("/runtime".into(), None), ("/model".into(), None), ("/model".into(), Some(SPLIT)),]
    );
    assert!(progress.windows(2).all(|pair| pair[0] <= pair[1]));
}

#[test]
fn retries_a_connection_closed_before_headers_without_downloading_the_runtime_again() {
    let (final_state, requests, _) = install(Fixture::RejectConnection);
    assert_eq!(final_state.state, State::Installed);
    assert_eq!(
        requests,
        [("/runtime".into(), None), ("/model".into(), None), ("/model".into(), None),]
    );
}

#[test]
fn a_tcp_connection_refusal_retries_before_reporting_the_asset() {
    let started = Instant::now();
    let (final_state, requests, _) = install(Fixture::Refused);
    assert!(started.elapsed() >= Duration::from_millis(1500));
    assert_eq!(requests, [("/runtime".into(), None)]);
    assert_eq!(final_state.state, State::Failed);
    assert_eq!(final_state.issue.as_deref(), Some("memory.embedding_download_failed"));
    assert_eq!(final_state.issue_file.as_deref(), Some("model.onnx"));
}

#[test]
fn exhausted_attempts_identify_the_file_and_leave_no_staged_bytes() {
    let (final_state, requests, _) = install(Fixture::Exhaust);
    assert_eq!(final_state.state, State::Failed);
    assert_eq!(requests.iter().filter(|(path, _)| path == "/runtime").count(), 1);
    assert_eq!(requests.iter().filter(|(path, _)| path == "/model").count(), 3);
    assert_eq!(final_state.issue.as_deref(), Some("memory.embedding_download_failed"));
    assert_eq!(
        serde_json::to_value(&final_state).expect("status object")["issue_file"],
        "model.onnx"
    );
}

fn install(mode: Fixture) -> (MemoryLocalEmbeddingStatus, Vec<AssetRequest>, Vec<u64>) {
    let temp = tempfile::tempdir().expect("isolated install");
    let root = temp.path().join("embedding");
    let listener = TcpListener::bind("127.0.0.1:0").expect("loopback listener");
    let addr = listener.local_addr().expect("bound address");
    let unlistened = tokio::net::TcpSocket::new_v4().expect("reserved loopback socket");
    unlistened.bind("127.0.0.1:0".parse().expect("loopback address")).expect("reserved port");
    let model_addr = match mode {
        Fixture::Refused => unlistened.local_addr().expect("unlistened port"),
        _ => addr,
    };
    listener.set_nonblocking(true).expect("bounded server");
    let requests = Requests::default();
    let observed = Arc::downgrade(&requests);
    thread::spawn(move || {
        while let Some(requests) = observed.upgrade() {
            match listener.accept() {
                Ok((stream, _)) => serve(stream, mode, &requests),
                Err(error) if error.kind() == std::io::ErrorKind::WouldBlock => {
                    drop(requests);
                    thread::sleep(Duration::from_millis(5));
                }
                Err(_) => break,
            }
        }
    });
    let file = |name, route, address, bytes: &[u8]| {
        json!({
            "path":name, "license":"fixture", "bytes":bytes.len(), "sha256":ContentHash::sha256(bytes),
            "download":{"url":format!("http://{address}/{route}")}
        })
    };
    let catalog = LocalCatalog::loopback_test_fixture(&json!({"version":3,"packages":[{
        "id":"recovery-fixture","title":"Recovery Fixture","version":"1",
        "memory":{"loaded_bytes":0,"peak_bytes":0},
        "files":[file("onnxruntime.dll","runtime",addr,RUNTIME),file("model.onnx","model",model_addr,MODEL)],
        "runtime":"onnxruntime.dll","model":"model.onnx","tokenizer":"model.onnx",
        "max_tokens":128,"input_bytes":512,"dimensions":2,"query_prefix":"","note_prefix":"",
        "pooling":"mean","normalization":"l2","quantization":"fixture","runtime_version":"fixture",
        "retrieval":{"minimum_cosine":0.8,"rrf_k":60,"aggregation":"maximum"}
    }]}).to_string()).expect("validated loopback catalog");
    let gateway = Arc::new(CoreHttpClientGateway::new(
        Arc::new(InMemoryNetworkGrantStore::default()),
        None,
        NetworkControlOptions::default(),
    ));
    let models = LocalModels::new(
        root.clone(),
        catalog,
        gateway,
        Err(aura_memory_embedding::EmbeddingError::WorkerUnverified),
        || None,
        |_, _, _| {},
    );
    let started = models.start("recovery-fixture").expect("start install");
    let mut progress = vec![started.received_bytes];
    let deadline = Instant::now() + Duration::from_secs(10);
    let status = loop {
        let current = models.status();
        progress.push(current.received_bytes);
        if matches!(current.state, State::Installed | State::Failed) {
            break current;
        }
        assert!(Instant::now() < deadline, "install did not settle");
        thread::sleep(Duration::from_millis(10));
    };
    let observed = requests.lock().expect("request log").clone();
    if status.state == State::Installed {
        let model = fs::read(root.join("installed/model.onnx")).expect("published model");
        assert_eq!(ContentHash::sha256(&model), ContentHash::sha256(MODEL));
        assert_eq!(
            fs::read(root.join("installed/onnxruntime.dll")).expect("published runtime"),
            RUNTIME
        );
        assert_eq!(status.received_bytes, (RUNTIME.len() + MODEL.len()) as u64);
    } else {
        assert!(fs::read_dir(root).expect("owned install root").next().is_none());
    }
    (status, observed, progress)
}

fn serve(mut stream: TcpStream, mode: Fixture, requests: &Requests) {
    // Winsock can inherit the listener's nonblocking mode on the accepted connection.
    stream.set_nonblocking(false).expect("blocking fixture connection");
    stream.set_read_timeout(Some(Duration::from_secs(2))).expect("bounded request");
    let mut request = BufReader::new(&mut stream);
    let mut line = String::new();
    if request.read_line(&mut line).expect("request line") == 0 {
        return;
    }
    let path = line.split_ascii_whitespace().nth(1).expect("GET path").to_owned();
    let mut offset = None;
    loop {
        line.clear();
        request.read_line(&mut line).expect("request header");
        if line.trim().is_empty() {
            break;
        }
        if let Some((name, value)) = line.split_once(':')
            && name.eq_ignore_ascii_case("Range")
        {
            offset = value
                .trim()
                .strip_prefix("bytes=")
                .and_then(|value| value.strip_suffix('-'))
                .and_then(|value| value.parse().ok());
        }
    }
    let ordinal = {
        let mut log = requests.lock().expect("request log");
        log.push((path.clone(), offset));
        log.iter().filter(|(target, _)| target == &path).count()
    };
    if path == "/runtime" {
        return body(&mut stream, 200, RUNTIME, None);
    }
    assert_eq!(path, "/model");
    match (mode, ordinal) {
        (Fixture::Exhaust, _) => body(&mut stream, 503, b"", None),
        (Fixture::RejectConnection, 1) | (Fixture::Resume, 2) => {
            stream.shutdown(Shutdown::Both).expect("reject before sending HTTP headers");
        }
        (Fixture::Resume | Fixture::EntireFile, 1) => {
            write!(
                stream,
                "HTTP/1.1 200 OK\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                MODEL.len()
            )
            .expect("announced full file");
            stream.write_all(&MODEL[..SPLIT]).expect("send the prefix");
            stream.flush().expect("deliver the prefix");
            thread::sleep(Duration::from_millis(60));
            stream.shutdown(Shutdown::Both).expect("close before full content");
        }
        (Fixture::Resume, _) => body(
            &mut stream,
            206,
            &MODEL[SPLIT..],
            Some(format!("bytes {SPLIT}-{}/{}", MODEL.len() - 1, MODEL.len())),
        ),
        _ => body(&mut stream, 200, MODEL, None),
    }
}

fn body(stream: &mut TcpStream, status: u16, bytes: &[u8], range: Option<String>) {
    write!(
        stream,
        "HTTP/1.1 {status} Fixture\r\nContent-Length: {}\r\nConnection: close\r\n",
        bytes.len()
    )
    .expect("response headers");
    if let Some(range) = range {
        write!(stream, "Content-Range: {range}\r\n").expect("range");
    }
    stream.write_all(b"\r\n").expect("end headers");
    stream.write_all(bytes).expect("response payload");
}

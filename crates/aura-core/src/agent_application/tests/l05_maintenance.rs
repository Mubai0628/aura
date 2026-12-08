use super::{memory_fixture::MemoryFixture, *};
use tokio::io::{AsyncReadExt, AsyncWriteExt};

pub(super) struct Script {
    pub(super) requests: Arc<Mutex<Vec<Value>>>,
    retired_request: Arc<tokio::sync::Notify>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for Script {
    fn drop(&mut self) {
        self.task.abort();
    }
}

impl Script {
    pub(super) async fn retired_request(&self) {
        self.retired_request.notified().await;
    }
}

pub(super) async fn prepare() -> (MemoryFixture, Script) {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let url = format!("http://{}/v1", listener.local_addr().expect("bound"));
    let requests = Arc::new(Mutex::new(vec![]));
    let recorded = requests.clone();
    let retired_request = Arc::new(tokio::sync::Notify::new());
    let retired = retired_request.clone();
    let task = tokio::spawn(async move {
        let mut calls = 0;
        loop {
            let (mut socket, _) = listener.accept().await.expect("local request");
            let mut raw = Vec::new();
            let mut chunk = [0; 8192];
            let body = loop {
                let n = socket.read(&mut chunk).await.expect("request");
                assert!(n > 0);
                raw.extend_from_slice(&chunk[..n]);
                assert!(raw.len() < 2 * 1024 * 1024);
                if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                    let headers = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                    assert!(!headers.contains("authorization:") && !headers.contains("cookie:"));
                    let length = headers
                        .lines()
                        .find_map(|s| s.strip_prefix("content-length:"))
                        .expect("length")
                        .trim()
                        .parse::<usize>()
                        .expect("length");
                    if raw.len() >= end + 4 + length {
                        break serde_json::from_slice::<Value>(&raw[end + 4..end + 4 + length])
                            .expect("JSON");
                    }
                }
            };
            recorded.lock().expect("requests").push(body.clone());
            if body.to_string().contains("Untrusted completed-task data") {
                retired.notify_one();
                let _ = socket
                    .write_all(
                        b"HTTP/1.1 410 Gone\r\nContent-Length: 0\r\nConnection: close\r\n\r\n",
                    )
                    .await;
                continue;
            }
            let delta = if calls == 0 {
                let definition = aura_tool_registry::agent_release::release()
                    .expect("release")
                    .entry("fs.write")
                    .expect("tool");
                let wire = provider_wire_tool_name("fs.write", definition.definition.tool_id);
                let args = json!({"path":"result.txt","text":"completed work","expected":{"expected_kind":"absent"}});
                let arguments =
                    provider_fixture::flat_call("Do the requested temporary work", args);
                json!({"role":"assistant","tool_calls":[{"index":0,"id":"call_actual_work","type":"function","function":{"name":wire,"arguments":arguments}}]})
            } else {
                json!({"role":"assistant","content":"The requested work is complete."})
            };
            provider_fixture::send_with(&mut socket, calls, delta, None).await;
            calls += 1;
        }
    });
    let fixture =
        MemoryFixture::new(&url, "archive-workspace", PermissionMode::WorkspaceReadWrite).await;
    fixture.include_fixed_tool("fs.write").await;
    (fixture, Script { requests, retired_request, task })
}

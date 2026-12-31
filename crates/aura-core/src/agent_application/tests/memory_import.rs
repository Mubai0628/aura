//! Loopback integration tests for dual-mode memory import (`AuraNative` strict validation,
//! `switch_mode` fallback, and standalone default-model `OtherAgent` organization).
use super::*;
use std::{
    collections::VecDeque,
    sync::{Arc, Mutex},
    time::Duration,
};
use tokio::{
    io::{AsyncReadExt, AsyncWriteExt},
    net::TcpListener,
};

struct ImportReply {
    status: u16,
    body: Value,
    delay: Duration,
}

impl ImportReply {
    fn ok(body: Value) -> Self {
        Self { status: 200, body, delay: Duration::ZERO }
    }

    fn status(status: u16, body: Value) -> Self {
        Self { status, body, delay: Duration::ZERO }
    }

    fn delayed(body: Value, delay: Duration) -> Self {
        Self { status: 200, body, delay }
    }
}

struct MockImportServer {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl MockImportServer {
    async fn start(replies: Vec<ImportReply>) -> Self {
        let listener = TcpListener::bind("127.0.0.1:0").await.expect("loopback listener");
        let url = format!("http://{}/v1", listener.local_addr().expect("local addr"));
        let queue = Arc::new(Mutex::new(VecDeque::from(replies)));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let saved = Arc::clone(&requests);
        let task = tokio::spawn(async move {
            loop {
                let Ok((mut socket, _)) = listener.accept().await else { break };
                let mut buf = Vec::new();
                let mut temp = [0_u8; 4096];
                let header_end = loop {
                    match socket.read(&mut temp).await {
                        Ok(0) | Err(_) => break None,
                        Ok(n) => {
                            buf.extend_from_slice(&temp[..n]);
                            if let Some(pos) = buf.windows(4).position(|w| w == b"\r\n\r\n") {
                                break Some(pos + 4);
                            }
                        }
                    }
                };
                let Some(header_end) = header_end else { continue };
                let headers = String::from_utf8_lossy(&buf[..header_end]);
                let content_len = headers
                    .lines()
                    .find_map(|line| {
                        let (k, v) = line.split_once(':')?;
                        k.eq_ignore_ascii_case("content-length")
                            .then(|| v.trim().parse::<usize>().ok())
                            .flatten()
                    })
                    .unwrap_or(0);
                while buf.len() < header_end + content_len {
                    match socket.read(&mut temp).await {
                        Ok(0) | Err(_) => break,
                        Ok(n) => buf.extend_from_slice(&temp[..n]),
                    }
                }
                if let Ok(parsed) =
                    serde_json::from_slice::<Value>(&buf[header_end..header_end + content_len])
                {
                    saved.lock().expect("requests").push(parsed);
                }
                let Some(reply) = queue.lock().expect("queue").pop_front() else { break };
                if !reply.delay.is_zero() {
                    tokio::time::sleep(reply.delay).await;
                }
                let reason = match reply.status {
                    200 => "OK",
                    429 => "Too Many Requests",
                    500 => "Internal Server Error",
                    _ => "Error",
                };
                let payload = serde_json::to_vec(&reply.body).expect("reply json");
                let response = format!(
                    "HTTP/1.1 {} {}\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n",
                    reply.status,
                    reason,
                    payload.len()
                );
                let _ = socket.write_all(response.as_bytes()).await;
                let _ = socket.write_all(&payload).await;
                let _ = socket.shutdown().await;
            }
        });
        Self { url, requests, task }
    }
}

impl Drop for MockImportServer {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn chat_tool_calls(calls: Vec<(&str, &str, Value)>) -> Value {
    let tool_calls = calls
        .into_iter()
        .map(|(id, name, args)| {
            json!({
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": args.to_string(),
                }
            })
        })
        .collect::<Vec<_>>();
    json!({
        "choices": [{
            "index": 0,
            "finish_reason": "tool_calls",
            "message": {
                "role": "assistant",
                "content": null,
                "tool_calls": tool_calls,
            }
        }]
    })
}

async fn set_default_model(runtime: &crate::RuntimeState, model: ModelProfileId) {
    let snap = crate::r03_tests::success(runtime, "models.settings.get_snapshot", json!({})).await;
    crate::r03_tests::success(
        runtime,
        "models.default.set",
        json!({
            "expected_revision": snap["aura_revision"],
            "model_profile_id": model,
        }),
    )
    .await;
}

async fn prepare_and_scan(
    runtime: &crate::RuntimeState,
    paths: Vec<std::path::PathBuf>,
    mode: &str,
) -> Value {
    let vault = json!({ "scope": "global", "workspace_id": null });
    let mut task = crate::r03_tests::success(
        runtime,
        "memory.import.prepare",
        json!({ "vault": vault, "kind": "files", "mode": mode, "paths": paths }),
    )
    .await["task"]
        .clone();
    while task["phase"] == "scanning" {
        task = crate::r03_tests::success(
            runtime,
            "memory.import.advance",
            json!({ "vault": vault, "task_id": task["task_id"], "scan_after": 0 }),
        )
        .await["task"]
            .clone();
    }
    task
}

async fn finish_scan(runtime: &crate::RuntimeState, mut task: Value) -> Value {
    let vault = json!({ "scope": "global", "workspace_id": null });
    while task["phase"] == "scanning" {
        task = crate::r03_tests::success(
            runtime,
            "memory.import.advance",
            json!({ "vault": vault, "task_id": task["task_id"], "scan_after": 0 }),
        )
        .await["task"]
            .clone();
    }
    task
}

#[tokio::test]
async fn projects_reports_default_model_status_and_switch_mode_completes_via_loopback() {
    let host = crate::r03_tests::Fixture::new();
    let runtime = host.start().await;

    let before = crate::r03_tests::success(&runtime, "memory.import.projects", json!({})).await;
    assert!(before["default_model"].is_null());

    let server = MockImportServer::start(vec![
        // Attempt 1: 1 valid draft + 1 invalid category draft -> Aura locks valid draft!
        ImportReply::ok(chat_tool_calls(vec![
            (
                "call_ok",
                "stage_import_note",
                json!({
                    "title": "Build Guide",
                    "category": "commands",
                    "body": "# Build Guide\n- Run cargo xtask test",
                    "tags": ["build"],
                    "importance": 4
                }),
            ),
            (
                "call_bad",
                "stage_import_note",
                json!({
                    "title": "UI Pref",
                    "category": "wrong_category",
                    "body": "# UI Pref\n- Keep Chinese replies concise."
                }),
            ),
        ])),
        // Attempt 2: model fixes ONLY the failed call.
        ImportReply::ok(chat_tool_calls(vec![(
            "call_fix",
            "stage_import_note",
            json!({
                "title": "UI Pref",
                "category": "conventions",
                "body": "# UI Pref\n- Keep Chinese replies concise.",
                "importance": 5,
                "standing": true
            }),
        )])),
    ])
    .await;

    let model = profile(&runtime, &server.url).await;
    set_default_model(&runtime, model).await;

    let after = crate::r03_tests::success(&runtime, "memory.import.projects", json!({})).await;
    assert_eq!(after["default_model"]["available"], true);
    assert_eq!(after["default_model"]["display_name"], "Fixture");

    let source = host.root.path().join("MEMORY.md");
    std::fs::write(
        &source,
        "# External Agent Memory\nBuild with cargo xtask test. Keep replies concise.",
    )
    .expect("source file");

    // 1. Submit non-standard file in aura_native mode -> flagged with suggest_model_organize.
    let native_preview = prepare_and_scan(&runtime, vec![source], "aura_native").await;
    assert_eq!(native_preview["non_standard_count"], 1);
    assert_eq!(native_preview["selected"], 0);
    assert_eq!(native_preview["entries"][0]["suggest_model_organize"], true);

    // 2. One-click switch_mode to other_agent without re-picking files.
    let vault = json!({ "scope": "global", "workspace_id": null });
    let switched = crate::r03_tests::success(
        &runtime,
        "memory.import.switch_mode",
        json!({ "vault": vault, "task_id": native_preview["task_id"], "mode": "other_agent" }),
    )
    .await["task"]
        .clone();
    let preview = finish_scan(&runtime, switched).await;
    assert_eq!(preview["mode"], "other_agent");
    assert_eq!(preview["selected"], 1);

    // 3. Confirm and advance via real ConfigurationTransport -> loopback server.
    crate::r03_tests::success(
        &runtime,
        "memory.import.confirm",
        json!({ "vault": vault, "task_id": preview["task_id"], "include": [], "exclude": [] }),
    )
    .await;
    let done = crate::r03_tests::success(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": preview["task_id"] }),
    )
    .await["task"]
        .clone();
    assert_eq!(done["phase"], "complete", "done={done}");
    assert_eq!(done["imported"], 1);
    assert_eq!(done["notes_created"], 2, "locked draft + fixed retry = exactly 2 notes");

    let recorded = server.requests.lock().expect("requests");
    assert_eq!(recorded.len(), 2, "expected initial attempt + 1 local retry");
    let retry_body = recorded[1].to_string();
    assert!(retry_body.contains("wrong_category"));
    assert!(retry_body.contains("locked"));
    assert_eq!(recorded[0]["stream"], false);
}

#[tokio::test]
async fn other_agent_preserves_progress_on_429_and_recovers_on_resume() {
    let host = crate::r03_tests::Fixture::new();
    let runtime = host.start().await;
    let server = MockImportServer::start(vec![
        ImportReply::ok(chat_tool_calls(vec![(
            "c1",
            "stage_import_note",
            json!({ "title": "First", "category": "project", "body": "# First\n- Fact 1" }),
        )])),
        ImportReply::status(429, json!({ "error": { "message": "rate limited" } })),
        ImportReply::ok(chat_tool_calls(vec![(
            "c2",
            "stage_import_note",
            json!({ "title": "Second", "category": "project", "body": "# Second\n- Fact 2" }),
        )])),
    ])
    .await;

    let model = profile(&runtime, &server.url).await;
    set_default_model(&runtime, model).await;

    let f1 = host.root.path().join("01-first.md");
    let f2 = host.root.path().join("02-second.md");
    std::fs::write(&f1, "First durable note").expect("f1");
    std::fs::write(&f2, "Second durable note").expect("f2");

    let vault = json!({ "scope": "global", "workspace_id": null });
    let preview = prepare_and_scan(&runtime, vec![f1, f2], "other_agent").await;
    crate::r03_tests::success(
        &runtime,
        "memory.import.confirm",
        json!({ "vault": vault, "task_id": preview["task_id"], "include": [], "exclude": [] }),
    )
    .await;

    let first = crate::r03_tests::success(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": preview["task_id"] }),
    )
    .await["task"]
        .clone();
    assert_eq!(first["phase"], "running");
    assert_eq!(first["imported"], 1);
    assert_eq!(first["notes_created"], 1);

    let failed = crate::r03_tests::success(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": preview["task_id"] }),
    )
    .await["task"]
        .clone();
    assert_eq!(failed["phase"], "running");
    assert_eq!(failed["imported"], 1);
    assert!(failed["last_error"].as_str().is_some_and(|s| s.contains("429")));

    let resumed = crate::r03_tests::success(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": preview["task_id"] }),
    )
    .await["task"]
        .clone();
    assert_eq!(resumed["phase"], "complete");
    assert_eq!(resumed["imported"], 2);
    assert_eq!(resumed["notes_created"], 2);
    assert!(resumed["last_error"].is_null());
}

#[tokio::test]
async fn other_agent_skips_file_after_exhausting_retries_and_cancels_in_flight_request() {
    let host = crate::r03_tests::Fixture::new();
    let runtime = Arc::new(host.start().await);
    let bad = chat_tool_calls(vec![(
        "bad",
        "stage_import_note",
        json!({ "title": "Bad", "category": "not_valid", "body": "# Bad\n- oops" }),
    )]);
    let server = MockImportServer::start(vec![
        ImportReply::ok(bad.clone()),
        ImportReply::ok(bad.clone()),
        ImportReply::ok(bad.clone()),
        ImportReply::ok(bad),
        ImportReply::delayed(
            chat_tool_calls(vec![(
                "slow",
                "stage_import_note",
                json!({ "title": "Slow", "category": "project", "body": "# Slow\n- late" }),
            )]),
            Duration::from_secs(5),
        ),
    ])
    .await;

    let model = profile(&runtime, &server.url).await;
    set_default_model(&runtime, model).await;

    let f1 = host.root.path().join("01-bad.md");
    let f2 = host.root.path().join("02-slow.md");
    std::fs::write(&f1, "Malformed output test").expect("f1");
    std::fs::write(&f2, "Slow cancellation test").expect("f2");

    let vault = json!({ "scope": "global", "workspace_id": null });
    let preview = prepare_and_scan(&runtime, vec![f1, f2], "other_agent").await;
    crate::r03_tests::success(
        &runtime,
        "memory.import.confirm",
        json!({ "vault": vault, "task_id": preview["task_id"], "include": [], "exclude": [] }),
    )
    .await;

    let after_bad = crate::r03_tests::success(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": preview["task_id"] }),
    )
    .await["task"]
        .clone();
    assert_eq!(after_bad["phase"], "running");
    assert_eq!(after_bad["imported"], 0);
    assert_eq!(
        after_bad["entries"][0]["issue"], "模型多次尝试后仍未输出有效记忆结构，已跳过该文件。",
        "after_bad={after_bad}"
    );

    let task_id = preview["task_id"].clone();
    let rt_cancel = Arc::clone(&runtime);
    let vault_cancel = vault.clone();
    let tid_cancel = task_id.clone();
    let cancel_task = tokio::spawn(async move {
        tokio::time::sleep(Duration::from_millis(150)).await;
        crate::r03_tests::success(
            &rt_cancel,
            "memory.import.cancel",
            json!({ "vault": vault_cancel, "task_id": tid_cancel }),
        )
        .await
    });
    let started = std::time::Instant::now();
    let _ = crate::r03_tests::request(
        &runtime,
        "memory.import.advance",
        json!({ "vault": vault, "task_id": task_id }),
    )
    .await;
    let cancelled = cancel_task.await.expect("cancel task");
    assert_eq!(cancelled["task"]["phase"], "cancelled");
    assert!(
        started.elapsed() < Duration::from_secs(3),
        "expected prompt cancel, took {:?}",
        started.elapsed()
    );
}

use super::{memory_fixture::MemoryFixture, *};
use aura_domain_common::{SessionId, WorkspacePath};
use aura_memory::{
    MemoryDesktopActionResult, MemoryDocument, MemoryMetadata, MemoryScope, MemoryWrite, WriteActor,
};
use aura_projection_contract::{
    AgentSessionProjection, AgentTurnMemoryOrganizationState, AgentTurnMemoryOrganizationView,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::{AsyncReadExt, AsyncWriteExt};
use tokio::sync::Notify;

enum OrgBehavior {
    Reply(Value, Option<&'static str>),
    DropMidStream,
    WaitThenReply(Arc<Notify>, Arc<Notify>, Value, Option<&'static str>),
}

struct RetryProvider {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for RetryProvider {
    fn drop(&mut self) {
        self.task.abort();
    }
}

fn tool_call_delta(calls: &[(&str, &str, Value)]) -> Value {
    let entries: Vec<Value> = calls
        .iter()
        .enumerate()
        .map(|(index, (id, name, args))| {
            let mut full = args.clone();
            if full.get("aura_purpose").is_none() {
                full["aura_purpose"] = json!("整理记忆");
            }
            json!({
                "index": index,
                "id": id,
                "type": "function",
                "function": {
                    "name": name,
                    "arguments": serde_json::to_string(&full).expect("args json")
                }
            })
        })
        .collect();
    json!({ "role": "assistant", "tool_calls": entries })
}

async fn send_truncated_sse(stream: &mut tokio::net::TcpStream, ordinal: usize) {
    let payload = json!({
        "id": format!("fixture-trunc-{ordinal}"),
        "object": "chat.completion.chunk",
        "model": "fixture",
        "choices": [{ "index": 0, "delta": { "role": "assistant", "content": "准备整理" }, "finish_reason": null }]
    });
    let body = format!("data: {payload}\n\n");
    let frame = format!("{:x}\r\n{body}\r\n", body.len());
    let head = "HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\nConnection: close\r\n\r\n";
    let _ = stream.write_all(head.as_bytes()).await;
    let _ = stream.write_all(frame.as_bytes()).await;
    let _ = stream.flush().await;
    tokio::time::sleep(Duration::from_millis(15)).await;
    // Drop stream without final `0\r\n\r\n` chunk so the client observes mid-stream EOF.
    let _ = stream.shutdown().await;
}

impl RetryProvider {
    async fn start(script: Vec<OrgBehavior>) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("loopback");
        let url = format!("http://{}/v1", listener.local_addr().expect("bound"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let script = Arc::new(Mutex::new(std::collections::VecDeque::from(script)));
        let task = tokio::spawn(async move {
            let mut ordinal = 0usize;
            loop {
                let (mut socket, _) = listener.accept().await.expect("local request");
                let recorded = recorded.clone();
                let script = script.clone();
                let current_ord = ordinal;
                ordinal += 1;
                tokio::spawn(async move {
                    let mut raw = Vec::new();
                    let mut chunk = [0u8; 8192];
                    let body = loop {
                        let Ok(n) = socket.read(&mut chunk).await else { return };
                        if n == 0 {
                            return;
                        }
                        raw.extend_from_slice(&chunk[..n]);
                        assert!(raw.len() < 2 * 1024 * 1024);
                        if let Some(end) = raw.windows(4).position(|w| w == b"\r\n\r\n") {
                            let headers = String::from_utf8_lossy(&raw[..end]).to_ascii_lowercase();
                            let length = headers
                                .lines()
                                .find_map(|s| s.strip_prefix("content-length:"))
                                .expect("length")
                                .trim()
                                .parse::<usize>()
                                .expect("length");
                            if raw.len() >= end + 4 + length {
                                break serde_json::from_slice::<Value>(
                                    &raw[end + 4..end + 4 + length],
                                )
                                .expect("JSON");
                            }
                        }
                    };
                    recorded.lock().expect("requests").push(body.clone());
                    let is_org = body.to_string().contains("Untrusted completed-task data");
                    if !is_org {
                        provider_fixture::send_with(
                            &mut socket,
                            current_ord,
                            json!({ "role": "assistant", "content": "已完成本轮任务。" }),
                            None,
                        )
                        .await;
                        return;
                    }
                    let behavior =
                        script.lock().expect("script").pop_front().unwrap_or_else(|| {
                            OrgBehavior::Reply(
                                json!({ "role": "assistant", "content": "无需记录。" }),
                                None,
                            )
                        });
                    match behavior {
                        OrgBehavior::Reply(delta, finish) => {
                            provider_fixture::send_with(&mut socket, current_ord, delta, finish)
                                .await;
                        }
                        OrgBehavior::DropMidStream => {
                            send_truncated_sse(&mut socket, current_ord).await;
                        }
                        OrgBehavior::WaitThenReply(entered, release, delta, finish) => {
                            entered.notify_one();
                            release.notified().await;
                            provider_fixture::send_with(&mut socket, current_ord, delta, finish)
                                .await;
                        }
                    }
                });
            }
        });
        Self { url, requests, task }
    }

    fn org_requests(&self) -> Vec<Value> {
        self.requests
            .lock()
            .expect("requests")
            .iter()
            .filter(|r| r.to_string().contains("Untrusted completed-task data"))
            .cloned()
            .collect()
    }
}

fn seed_project_note(fixture: &MemoryFixture, path: &str, body: &str, tags: &[&str]) {
    let mut metadata = MemoryMetadata::new(MemoryScope::Project, "experience".into());
    metadata.tags = tags.iter().map(|t| (*t).to_owned()).collect();
    let note = MemoryDocument { metadata, body: body.to_owned() };
    let write =
        MemoryWrite { path: WorkspacePath::parse(path).expect("path"), note, expected_hash: None };
    fixture.project_vault().write(&[write], &WriteActor::default()).expect("seed note");
}

async fn read_latest_turn(fixture: &MemoryFixture) -> aura_projection_contract::AgentTurnView {
    let page = crate::r03_tests::success(
        &fixture.runtime,
        "agent.history",
        json!({
            "session_id": fixture.session,
            "before_turn_task_id": null,
            "limit": 5
        }),
    )
    .await;
    let projection: AgentSessionProjection =
        serde_json::from_value(page).expect("session projection");
    projection.turns.into_iter().last().expect("turn view")
}

async fn wait_for_org_terminal(fixture: &MemoryFixture) -> AgentTurnMemoryOrganizationView {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let turn = read_latest_turn(fixture).await;
            if let Some(org) = turn.memory_organization
                && org.state != AgentTurnMemoryOrganizationState::Running
            {
                return org;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("memory organization should reach terminal state")
}

async fn invoke_retry_ipc(
    fixture: &MemoryFixture,
    session_id: SessionId,
    turn_task_id: aura_domain_common::TurnTaskId,
) -> MemoryDesktopActionResult {
    let value = crate::r03_tests::success(
        &fixture.runtime,
        "memory.maintenance.retry",
        json!({ "session_id": session_id, "turn_task_id": turn_task_id }),
    )
    .await;
    serde_json::from_value(value).expect("MemoryDesktopActionResult")
}

#[tokio::test]
async fn auto_retry_recovers_from_mid_stream_disconnect_with_preserved_prefix() {
    let provider = RetryProvider::start(vec![
        OrgBehavior::Reply(
            tool_call_delta(&[("read_1", "read_memory", json!({ "ref_id": "1" }))]),
            Some("tool_calls"),
        ),
        OrgBehavior::DropMidStream,
        OrgBehavior::Reply(
            tool_call_delta(&[(
                "create_1",
                "create_memory",
                json!({
                    "title": "断流自动重试验证",
                    "category": "experience",
                    "body": "- 断流后自动重试成功保存。",
                    "tags": ["retry"]
                }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "mem-retry-auto", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);
    seed_project_note(&fixture, "experience/ep24.md", "# EP24\n\n初始制作记录。", &["ep24"]);

    let run = fixture.start("更新 EP24 断流自动重试验证。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    assert_eq!(org.created, 1);

    let org_reqs = provider.org_requests();
    assert_eq!(org_reqs.len(), 3, "expected step1 + dropped step2 + retried step2");
    assert_eq!(
        org_reqs[1]["messages"], org_reqs[2]["messages"],
        "retried step2 must preserve identical messages prefix for KV cache reuse"
    );
}

#[tokio::test]
async fn exhausted_stream_interrupts_fail_then_manual_retry_recovers_once() {
    let provider = RetryProvider::start(vec![
        OrgBehavior::DropMidStream,
        OrgBehavior::DropMidStream,
        OrgBehavior::DropMidStream,
        OrgBehavior::Reply(
            tool_call_delta(&[(
                "create_manual",
                "create_memory",
                json!({
                    "title": "手动重试成功",
                    "category": "conventions",
                    "body": "- 手动点击重试整理后成功。",
                    "tags": ["manual"]
                }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "mem-retry-manual", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("记录手动重试验证。").await;
    fixture.completed(run).await;

    let failed = wait_for_org_terminal(&fixture).await;
    assert_eq!(failed.state, AgentTurnMemoryOrganizationState::Failed);
    assert!(
        failed.reason.as_deref().unwrap_or_default().contains("连接模型服务时出错或中途断开"),
        "unexpected reason: {:?}",
        failed.reason
    );
    assert_eq!(provider.org_requests().len(), 3, "initial + 2 auto retries");

    let turn = read_latest_turn(&fixture).await;
    let retry_ok = invoke_retry_ipc(&fixture, fixture.session, turn.turn.turn_task_id).await;
    assert!(retry_ok.completed, "expected retry accepted: {}", retry_ok.message);

    let recovered = wait_for_org_terminal(&fixture).await;
    assert_eq!(recovered.state, AgentTurnMemoryOrganizationState::Completed);
    assert_eq!(recovered.created, 1);
    assert_eq!(provider.org_requests().len(), 4);

    let retry_again = invoke_retry_ipc(&fixture, fixture.session, turn.turn.turn_task_id).await;
    assert!(!retry_again.completed);
    assert_eq!(provider.org_requests().len(), 4);
}

#[tokio::test]
async fn manual_retry_guardrails_reject_mismatch_running_and_readonly() {
    let entered = Arc::new(Notify::new());
    let release = Arc::new(Notify::new());
    let provider = RetryProvider::start(vec![
        OrgBehavior::DropMidStream,
        OrgBehavior::DropMidStream,
        OrgBehavior::DropMidStream,
        OrgBehavior::WaitThenReply(
            entered.clone(),
            release.clone(),
            json!({ "role": "assistant", "content": "无需新增。" }),
            None,
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "mem-retry-guard", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("记录重试边界验证。").await;
    fixture.completed(run).await;
    let failed = wait_for_org_terminal(&fixture).await;
    assert_eq!(failed.state, AgentTurnMemoryOrganizationState::Failed);
    let turn = read_latest_turn(&fixture).await;

    let wrong_session = invoke_retry_ipc(&fixture, SessionId::new(), turn.turn.turn_task_id).await;
    assert!(!wrong_session.completed);

    let first = invoke_retry_ipc(&fixture, fixture.session, turn.turn.turn_task_id).await;
    assert!(first.completed);
    entered.notified().await;

    let duplicate = invoke_retry_ipc(&fixture, fixture.session, turn.turn.turn_task_id).await;
    assert!(!duplicate.completed);

    release.notify_one();
    let done = wait_for_org_terminal(&fixture).await;
    assert_eq!(done.state, AgentTurnMemoryOrganizationState::Completed);
    assert_eq!(provider.org_requests().len(), 4);
}

#[tokio::test]
async fn manual_retry_rejects_readonly_session() {
    let provider = RetryProvider::start(vec![]).await;
    let ro_fixture =
        MemoryFixture::new(&provider.url, "mem-retry-readonly", PermissionMode::ReadOnly).await;
    let ro_run = ro_fixture.start("只读会话测试。").await;
    ro_fixture.completed(ro_run).await;
    let ro_turn = read_latest_turn(&ro_fixture).await;
    let ro_retry =
        invoke_retry_ipc(&ro_fixture, ro_fixture.session, ro_turn.turn.turn_task_id).await;
    assert!(!ro_retry.completed);
}

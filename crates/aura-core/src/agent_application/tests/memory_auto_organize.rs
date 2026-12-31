use super::{memory_fixture::MemoryFixture, *};
use aura_config::ConfigModule;
use aura_domain_common::WorkspacePath;
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryWrite, WriteActor};
use aura_projection_contract::{
    AgentTurnMemoryOrganizationAction, AgentTurnMemoryOrganizationState,
};
use std::sync::atomic::Ordering;
use std::time::Duration;
use tokio::io::AsyncReadExt;

type OrganizeReply = (Value, Option<&'static str>);
type OrgRequestHook = Arc<dyn Fn(usize, &Value) + Send + Sync>;

struct OrganizeProvider {
    url: String,
    requests: Arc<Mutex<Vec<Value>>>,
    task: tokio::task::JoinHandle<()>,
}

impl Drop for OrganizeProvider {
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

impl OrganizeProvider {
    async fn start_sequence(organize_replies: Vec<OrganizeReply>) -> Self {
        Self::start_with_hook(organize_replies, None).await
    }

    async fn start_with_hook(
        organize_replies: Vec<OrganizeReply>,
        on_org_request: Option<OrgRequestHook>,
    ) -> Self {
        let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("loopback");
        let url = format!("http://{}/v1", listener.local_addr().expect("bound"));
        let requests = Arc::new(Mutex::new(Vec::new()));
        let recorded = requests.clone();
        let task = tokio::spawn(async move {
            let mut ordinal = 0usize;
            let mut organize_index = 0usize;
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
                let is_org = body.to_string().contains("Untrusted completed-task data");
                let (delta, finish) = if is_org {
                    if let Some(hook) = &on_org_request {
                        hook(organize_index, &body);
                    }
                    let reply = organize_replies
                        .get(organize_index)
                        .or_else(|| organize_replies.last())
                        .expect("at least one organize reply")
                        .clone();
                    organize_index += 1;
                    reply
                } else {
                    (json!({ "role": "assistant", "content": "已记住这个约定。" }), None)
                };
                provider_fixture::send_with(&mut socket, ordinal, delta, finish).await;
                ordinal += 1;
            }
        });
        Self { url, requests, task }
    }
}

fn org_requests(provider: &OrganizeProvider) -> Vec<Value> {
    provider
        .requests
        .lock()
        .expect("requests")
        .iter()
        .filter(|r| r.to_string().contains("Untrusted completed-task data"))
        .cloned()
        .collect()
}

fn seed_project_note(fixture: &MemoryFixture, path: &str, body: &str, tags: &[&str]) -> String {
    let mut metadata = MemoryMetadata::new(MemoryScope::Project, "experience".into());
    metadata.tags = tags.iter().map(|t| (*t).to_owned()).collect();
    let note = MemoryDocument { metadata, body: body.to_owned() };
    let write =
        MemoryWrite { path: WorkspacePath::parse(path).expect("path"), note, expected_hash: None };
    fixture.project_vault().write(&[write], &WriteActor::default()).expect("seed note").remove(0)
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

async fn wait_for_org_terminal(
    fixture: &MemoryFixture,
) -> aura_projection_contract::AgentTurnMemoryOrganizationView {
    tokio::time::timeout(Duration::from_secs(15), async {
        loop {
            let turn = read_latest_turn(fixture).await;
            if let Some(org) = turn.memory_organization
                && org.state != AgentTurnMemoryOrganizationState::Running
            {
                return org;
            }
            tokio::time::sleep(Duration::from_millis(40)).await;
        }
    })
    .await
    .expect("memory organization should reach terminal state")
}

#[tokio::test]
async fn auto_organize_fast_path_commits_create_and_event_in_one_turn() {
    let provider = OrganizeProvider::start_sequence(vec![(
        tool_call_delta(&[
            (
                "call_1",
                "create_memory",
                json!({
                    "title": "自动整理测试",
                    "category": "conventions",
                    "body": "- 始终使用 cargo xtask test。",
                    "tags": ["test"]
                }),
            ),
            (
                "call_2",
                "record_event",
                json!({
                    "title": "完成测试规范确认",
                    "summary": "确认统一使用 cargo xtask test。"
                }),
            ),
        ]),
        Some("tool_calls"),
    )])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-fast", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("请记住：我们始终使用 cargo xtask test。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    assert_eq!(org.created, 1);
    assert_eq!(org.events, 1);
    assert_eq!(org.items.len(), 2);
    assert_eq!(org.items[0].action, AgentTurnMemoryOrganizationAction::Created);
    assert_eq!(org.items[0].title, "自动整理测试");
    assert_eq!(org_requests(&provider).len(), 1);
}

#[tokio::test]
async fn auto_organize_records_completed_empty_result_for_no_new_memories() {
    let provider = OrganizeProvider::start_sequence(vec![(
        json!({ "role": "assistant", "content": "无需长期记录。" }),
        None,
    )])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-empty", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("你好，测试一下。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed);
    assert_eq!(org.created, 0);
    assert_eq!(org.updated, 0);
    assert_eq!(org.events, 0);
    assert!(org.items.is_empty());
    assert_eq!(org_requests(&provider).len(), 1);
}

#[tokio::test]
async fn auto_organize_disabled_skips_background_call_and_leaves_footer_empty() {
    let provider = OrganizeProvider::start_sequence(vec![(
        json!({ "role": "assistant", "content": "不应调用" }),
        None,
    )])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-off", PermissionMode::WorkspaceReadWrite).await;
    let path = fixture.app.settings.paths().config_path(ConfigModule::Memory);
    std::fs::create_dir_all(path.parent().expect("config dir")).expect("dir");
    std::fs::write(path, "schema_version = 1\nrevision = 2\nauto_organize = false\n")
        .expect("settings");
    fixture.app.settings.reload(ConfigModule::Memory).expect("reload");
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("这条不会触发自动整理。").await;
    fixture.completed(run).await;
    tokio::time::sleep(Duration::from_millis(200)).await;

    let turn = read_latest_turn(&fixture).await;
    assert!(turn.memory_organization.is_none());
    assert!(org_requests(&provider).is_empty());
}

#[tokio::test]
async fn auto_organize_read_then_edit_preserves_prefix_and_tail() {
    let provider = OrganizeProvider::start_sequence(vec![
        (
            tool_call_delta(&[("call_r", "read_memory", json!({ "ref_id": "1" }))]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_e",
                "edit_memory",
                json!({
                    "ref_id": "1",
                    "replace_text": [{ "old": "TAIL_MARKER_OLD", "new": "TAIL_MARKER_NEW" }],
                    "add_tags": ["verified"]
                }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-read-edit", PermissionMode::WorkspaceReadWrite)
            .await;
    let long_body =
        format!("# 长笔记标题\n\n{}\n- 结尾内容：TAIL_MARKER_OLD\n", "一段说明文本。".repeat(160));
    seed_project_note(&fixture, "experience/long-note.md", &long_body, &["legacy"]);
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("更新长笔记结尾内容。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed);
    assert_eq!(org.updated, 1);

    let note = fixture
        .project_vault()
        .read_path(&WorkspacePath::parse("experience/long-note.md").expect("path"))
        .expect("updated note");
    assert!(note.note.body.contains("TAIL_MARKER_NEW"));
    assert!(!note.note.body.contains("TAIL_MARKER_OLD"));
    assert!(note.note.metadata.tags.contains(&"legacy".to_owned()));
    assert!(note.note.metadata.tags.contains(&"verified".to_owned()));

    let reqs = org_requests(&provider);
    assert_eq!(reqs.len(), 2);
    // System prompt and initial user message stay byte-identical across steps for prefix cache hits.
    assert_eq!(reqs[0]["messages"][0], reqs[1]["messages"][0]);
    assert_eq!(reqs[0]["messages"][1], reqs[1]["messages"][1]);
}

#[tokio::test]
async fn auto_organize_partial_error_correction_locks_valid_drafts() {
    let provider = OrganizeProvider::start_sequence(vec![
        (
            tool_call_delta(&[
                (
                    "call_c",
                    "create_memory",
                    json!({
                        "title": "好条目",
                        "category": "project",
                        "body": "- 这个条目一次就通过。"
                    }),
                ),
                (
                    "call_bad",
                    "edit_memory",
                    json!({
                        "ref_id": "1",
                        "replace_text": [{ "old": "NOT_IN_NOTE", "new": "UPDATED" }]
                    }),
                ),
            ]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_fix",
                "edit_memory",
                json!({
                    "ref_id": "1",
                    "replace_text": [{ "old": "旧规则", "new": "新规则" }]
                }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture = MemoryFixture::new(
        &provider.url,
        "auto-org-partial-fix",
        PermissionMode::WorkspaceReadWrite,
    )
    .await;
    seed_project_note(&fixture, "decisions/rule.md", "# 规则\n\n- 旧规则\n", &["core"]);
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("更新规则并补充项目记录。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    assert_eq!(org.created, 1);
    assert_eq!(org.updated, 1);
    assert_eq!(org_requests(&provider).len(), 2);
}

#[tokio::test]
async fn auto_organize_commits_valid_drafts_after_three_failed_retries_on_bad_item() {
    let provider = OrganizeProvider::start_sequence(vec![
        (
            tool_call_delta(&[
                (
                    "call_ok",
                    "create_memory",
                    json!({
                        "title": "保留条目",
                        "category": "project",
                        "body": "- 应该正常落盘。"
                    }),
                ),
                ("call_b0", "edit_memory", json!({ "ref_id": "99", "append_bullets": ["bad 0"] })),
            ]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b1",
                "edit_memory",
                json!({ "ref_id": "98", "append_bullets": ["bad 1"] }),
            )]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b2",
                "edit_memory",
                json!({ "ref_id": "97", "append_bullets": ["bad 2"] }),
            )]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b3",
                "edit_memory",
                json!({ "ref_id": "96", "append_bullets": ["bad 3"] }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture = MemoryFixture::new(
        &provider.url,
        "auto-org-3retry-partial",
        PermissionMode::WorkspaceReadWrite,
    )
    .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("测试三次纠错耗尽后保留好条目。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    assert_eq!(org.created, 1);
    assert_eq!(org_requests(&provider).len(), 4);
}

#[tokio::test]
async fn auto_organize_retries_after_max_output_tokens_and_succeeds() {
    let provider = OrganizeProvider::start_sequence(vec![
        (json!({ "role": "assistant", "reasoning_content": "thinking..." }), Some("length")),
        (
            tool_call_delta(&[(
                "call_ok",
                "create_memory",
                json!({
                    "title": "重试成功",
                    "category": "conventions",
                    "body": "- 截断后重试成功。"
                }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-trunc-ok", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("请记住：截断后自动精简重试。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed);
    assert_eq!(org.created, 1);
    let reqs = org_requests(&provider);
    assert_eq!(reqs.len(), 2);
    assert_eq!(reqs[0]["messages"][0], reqs[1]["messages"][0]);
    assert!(reqs[1].to_string().contains("reached the output limit"));
}

#[tokio::test]
async fn auto_organize_interrupted_mid_flight_writes_nothing_to_vault() {
    let fixture_holder: Arc<Mutex<Option<Arc<MemoryFixture>>>> = Arc::new(Mutex::new(None));
    let holder_ref = fixture_holder.clone();
    let provider = OrganizeProvider::start_with_hook(
        vec![(
            tool_call_delta(&[
                (
                    "call_c",
                    "create_memory",
                    json!({
                        "title": "不应落盘",
                        "category": "project",
                        "body": "- 中断前尚未提交。"
                    }),
                ),
                ("call_r", "read_memory", json!({ "ref_id": "1" })),
            ]),
            Some("tool_calls"),
        )],
        Some(Arc::new(move |idx, _body| {
            if idx == 0
                && let Some(fix) = holder_ref.lock().expect("holder").as_ref()
            {
                fix.app.memory_maintenance.stop();
            }
        })),
    )
    .await;
    let fixture = Arc::new(
        MemoryFixture::new(&provider.url, "auto-org-interrupt", PermissionMode::WorkspaceReadWrite)
            .await,
    );
    seed_project_note(&fixture, "experience/existing.md", "# 已有笔记\n\n- 原始内容\n", &[]);
    *fixture_holder.lock().expect("holder") = Some(fixture.clone());
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("测试中途停止。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Interrupted);
    let catalog = fixture.project_vault().maintenance_catalog(20).expect("catalog");
    assert_eq!(catalog.len(), 1);
    assert!(fixture.project_vault().organized_turns(fixture.session).expect("turns").is_empty());
}

#[tokio::test]
async fn auto_organize_fails_after_three_retries_when_no_valid_drafts_exist() {
    let provider = OrganizeProvider::start_sequence(vec![
        (
            tool_call_delta(&[(
                "call_b0",
                "edit_memory",
                json!({ "ref_id": "90", "append_bullets": ["bad 0"] }),
            )]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b1",
                "edit_memory",
                json!({ "ref_id": "91", "append_bullets": ["bad 1"] }),
            )]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b2",
                "edit_memory",
                json!({ "ref_id": "92", "append_bullets": ["bad 2"] }),
            )]),
            Some("tool_calls"),
        ),
        (
            tool_call_delta(&[(
                "call_b3",
                "edit_memory",
                json!({ "ref_id": "93", "append_bullets": ["bad 3"] }),
            )]),
            Some("tool_calls"),
        ),
    ])
    .await;
    let fixture =
        MemoryFixture::new(&provider.url, "auto-org-all-fail", PermissionMode::WorkspaceReadWrite)
            .await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("测试无有效草稿时三次重试失败。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Failed, "reason={:?}", org.reason);
    assert_eq!(org_requests(&provider).len(), 4);
    assert!(fixture.project_vault().maintenance_catalog(20).expect("catalog").is_empty());
    assert!(fixture.project_vault().organized_turns(fixture.session).expect("turns").is_empty());
}

#[tokio::test]
async fn auto_organize_recovers_from_concurrent_external_note_edit() {
    let fixture_holder: Arc<Mutex<Option<Arc<MemoryFixture>>>> = Arc::new(Mutex::new(None));
    let holder_ref = fixture_holder.clone();
    let provider = OrganizeProvider::start_with_hook(
        vec![
            (
                tool_call_delta(&[(
                    "call_e1",
                    "edit_memory",
                    json!({
                        "ref_id": "1",
                        "append_bullets": ["新整理条目"]
                    }),
                )]),
                Some("tool_calls"),
            ),
            (
                tool_call_delta(&[(
                    "call_e2",
                    "edit_memory",
                    json!({
                        "ref_id": "1",
                        "append_bullets": ["新整理条目"]
                    }),
                )]),
                Some("tool_calls"),
            ),
        ],
        Some(Arc::new(move |idx, _body| {
            if idx == 0
                && let Some(fix) = holder_ref.lock().expect("holder").as_ref()
            {
                let path = WorkspacePath::parse("experience/shared.md").expect("path");
                let existing = fix.project_vault().read_path(&path).expect("read shared");
                let mut note = existing.note;
                note.body.push_str("\n- 外部并发修改\n");
                fix.project_vault()
                    .write(
                        &[MemoryWrite { path, note, expected_hash: Some(existing.hash) }],
                        &WriteActor::default(),
                    )
                    .expect("external edit");
            }
        })),
    )
    .await;
    let fixture = Arc::new(
        MemoryFixture::new(&provider.url, "auto-org-conflict", PermissionMode::WorkspaceReadWrite)
            .await,
    );
    seed_project_note(&fixture, "experience/shared.md", "# 共享笔记\n\n- 原始内容\n", &["shared"]);
    *fixture_holder.lock().expect("holder") = Some(fixture.clone());
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let run = fixture.start("更新共享笔记。").await;
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    assert_eq!(org.updated, 1);

    let note = fixture
        .project_vault()
        .read_path(&WorkspacePath::parse("experience/shared.md").expect("path"))
        .expect("updated shared");
    assert!(note.note.body.contains("外部并发修改"), "body={}", note.note.body);
    assert!(note.note.body.contains("新整理条目"), "body={}", note.note.body);
    assert_eq!(org_requests(&provider).len(), 2);
}

#[tokio::test]
async fn auto_organize_captures_mid_turn_failure_and_addition_not_in_final_report() {
    let listener = tokio::net::TcpListener::bind("127.0.0.1:0").await.expect("loopback");
    let url = format!("http://{}/v1", listener.local_addr().expect("bound"));
    let org_bodies = Arc::new(Mutex::new(Vec::<Value>::new()));
    let org_bodies_srv = org_bodies.clone();
    let (tx, rx) = tokio::sync::oneshot::channel::<(Arc<MemoryFixture>, TurnTaskId)>();
    let rx_srv = Arc::new(tokio::sync::Mutex::new(Some(rx)));
    let task = tokio::spawn(async move {
        let mut ordinal = 0usize;
        let mut main_step = 0usize;
        loop {
            let (mut socket, _) = listener.accept().await.expect("accept");
            let mut raw = Vec::new();
            let mut chunk = [0; 8192];
            let body = loop {
                let n = socket.read(&mut chunk).await.expect("read");
                assert!(n > 0);
                raw.extend_from_slice(&chunk[..n]);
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
                        break serde_json::from_slice::<Value>(&raw[end + 4..end + 4 + length])
                            .expect("json");
                    }
                }
            };
            let is_org = body.to_string().contains("Untrusted completed-task data");
            let (delta, finish) = if is_org {
                org_bodies_srv.lock().expect("org bodies").push(body);
                (json!({ "role": "assistant", "content": "无需保存" }), None)
            } else if main_step == 0 {
                main_step += 1;
                if let Some(rx) = rx_srv.lock().await.take()
                    && let Ok((fix, turn_id)) = rx.await
                {
                    let _ = crate::r03_tests::success(
                        &fix.runtime,
                        "agent.submit",
                        json!({
                            "session_id": fix.session,
                            "text": "长期偏好：严禁使用 Markdown 表格",
                            "destination": { "lane": "addition", "turn_task_id": turn_id },
                            "attachments": []
                        }),
                    )
                    .await;
                }
                let wire_name = aura_model_domain::provider_clean_wire_tool_name("fs.read");
                (
                    json!({
                        "role": "assistant",
                        "tool_calls": [{
                            "index": 0,
                            "id": "call_missing_file",
                            "type": "function",
                            "function": {
                                "name": wire_name,
                                "arguments": r#"{"path":"missing_secret_marker.txt","aura_purpose":"check missing file"}"#
                            }
                        }]
                    }),
                    Some("tool_calls"),
                )
            } else {
                main_step += 1;
                (json!({ "role": "assistant", "content": "校验通过。" }), None)
            };
            provider_fixture::send_with(&mut socket, ordinal, delta, finish).await;
            ordinal += 1;
        }
    });
    let fixture = Arc::new(
        MemoryFixture::new(&url, "auto-org-evidence", PermissionMode::WorkspaceReadWrite).await,
    );
    fixture.include_fixed_tool("fs.read").await;
    fixture.app.memory_maintenance.enabled.store(true, Ordering::Release);

    let started = crate::r03_tests::success(
        &fixture.runtime,
        "agent.start",
        json!({
            "session_id": fixture.session,
            "model_profile_id": fixture.model,
            "text": "请检查一下文件状态。",
            "mode": "normal",
            "goal_budget": null
        }),
    )
    .await;
    let run: AgentRunId =
        serde_json::from_value(started["run"]["agent_run_id"].clone()).expect("run id");
    let turn_id: TurnTaskId =
        serde_json::from_value(started["turn"]["turn_task_id"].clone()).expect("turn id");
    let _ = tx.send((fixture.clone(), turn_id));
    fixture.completed(run).await;

    let org = wait_for_org_terminal(&fixture).await;
    assert_eq!(org.state, AgentTurnMemoryOrganizationState::Completed, "reason={:?}", org.reason);
    task.abort();

    let captured = org_bodies.lock().expect("org bodies");
    assert_eq!(captured.len(), 1);
    let user_msg = captured[0]["messages"][1]["content"].as_str().expect("user payload");
    assert!(
        user_msg.contains("failures_and_recoveries")
            && user_msg.contains("missing_secret_marker.txt"),
        "expected hidden failure in maintenance input: {user_msg}"
    );
    assert!(
        user_msg.contains("user_interventions") && user_msg.contains("严禁使用 Markdown 表格"),
        "expected mid-turn addition in maintenance input: {user_msg}"
    );
}

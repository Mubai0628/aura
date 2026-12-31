//! Only model responses are scripted; admission, policy, Vault I/O and receipts are real.
mod batch_effect;
use super::*;

const TOOLS: &[&str] = &[
    "memory.create",
    "memory.read",
    "memory.search",
    "memory.update",
    "memory.delete",
    "memory.repair",
];

#[tokio::test]
async fn readonly_session_answer_is_loaded_for_a_new_call_and_revocation_stops_reuse() {
    use aura_security_contract::{ApprovalState, AuthorizationApproval};
    let mut f = Fixture::with_exposure(PermissionMode::ReadOnly, TOOLS).await;
    let create = |name: &str| json!({"scope":"global","items":[{"body":format!("# {name}\n")} ]});
    let batch = f.admit(&[("memory.create", create("first"))]);
    let call = batch.calls.values().next().expect("real operation");
    let engine = f.service().agent_execution_required();
    let backend = engine.broker_backend(call).expect("memory backend").descriptor();
    let PolicyAuthorization::Ask { proposal } = aura_permission_engine::policy::authorize(
        &call.policy(UtcTimestamp::now(), engine.runtime),
        &backend,
        None,
    ) else {
        panic!("readonly asks")
    };
    let now = UtcTimestamp::now();
    let approval = AuthorizationApproval {
        approval_id: ApprovalRequestId::new(),
        revision: Revision::INITIAL,
        scope: proposal.scope,
        allowed_decisions: proposal.allowed_decisions,
        state: ApprovalState::Pending,
        requested_at: now,
        expires_at: UtcTimestamp::from_value(now.value() + time::Duration::minutes(10)),
    };
    let grant = f
        .service()
        .broker
        .lock()
        .expect("journal")
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::security::insert_approval(tx, &approval)?;
            aura_persistence_v2::security_approval::resolve(
                tx,
                approval.approval_id,
                approval.revision,
                &call.operation,
                ApprovalDecisionKind::AllowSession,
                backend.class,
                call.snapshot.session_permission_revision,
                engine.runtime,
                None,
                now,
            )
        })
        .expect("approve")
        .expect("grant");
    assert!(grant.scope.memory_consent.is_some());
    let batch_id = batch.batch.tool_batch_id;
    let group = f.execute(batch).await;
    f.continue_after_tools(batch_id, &group);
    let next = f.admit(&[("memory.create", create("second"))]);
    assert_ne!(
        next.calls.values().next().expect("call").operation.fingerprint,
        grant.scope.operation_fingerprint
    );
    let batch_id = next.batch.tool_batch_id;
    let group = f.execute(next).await;
    f.continue_after_tools(batch_id, &group);
    f.service()
        .broker
        .lock()
        .expect("journal")
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::security::revoke(
                tx,
                grant.grant_id,
                grant.revision,
                None,
                UtcTimestamp::now(),
            )
        })
        .expect("revoke");
    let refused = f.admit(&[("memory.create", create("third"))]);
    assert!(matches!(
        f.execute_rejecting(refused).await,
        Some(BatchOutcome::AwaitingApproval { .. })
    ));
    assert!(!f.service().broker.memory().roots().global.join("experience/third.md").exists());
}

#[tokio::test]
async fn a_model_writes_memory_and_the_next_real_session_finds_it() {
    let first = Fixture::with_exposure(PermissionMode::WorkspaceReadWrite, TOOLS).await;
    let batch = first.admit(&[(
        "memory.create",
        json!({"scope":"project","items":[{"body":"# 构建经验\n项目使用离线测试。\n"}]}),
    )]);
    let call = batch.batch.calls[0].tool_call_id;
    first.execute(batch).await;
    let receipt = first.output(call);
    assert_eq!(receipt["entries"][0]["reference"], "n1");
    assert_eq!(receipt["entries"][0]["state"], "applied");
    assert!(first.root.join(".memories/experience/构建经验.md").is_file());
    {
        let store = first.service().broker.lock().expect("activity");
        let page = aura_persistence_v2::tool::activity::page(
            store.database.connection(),
            &aura_tool_projection::AgentToolActivityRequest {
                session_id: first.turn.session_id,
                before_call_id: None,
                limit: 10,
                call_ids: None,
            },
        )
        .expect("real activity");
        let display = &page
            .calls
            .iter()
            .find(|c| c.summary.tool_call_id == call)
            .expect("memory row")
            .display;
        assert_eq!(display.title, "创建记忆");
        assert_eq!(display.target.as_deref(), Some("当前项目记忆"));
        assert!(display.details.iter().any(|line| line.contains("构建经验")));
    }
    let next = first.additional_session(PermissionMode::ReadOnly, TOOLS);
    let batch = next.admit(&[(
        "memory.read",
        json!({"target":{"kind":"path","scope":"project","path":"experience/构建经验.md"}}),
    )]);
    let call = batch.batch.calls[0].tool_call_id;
    next.execute(batch).await;
    let read = next.output(call);
    assert_eq!(read["note"]["metadata"]["source_sessions"][0], first.turn.session_id.to_string());
    assert!(read["note"]["body"].as_str().expect("body").contains("离线测试"));
    let search = first.additional_session(PermissionMode::ReadOnly, TOOLS);
    let batch = search.admit(&[(
        "memory.search",
        json!({"scope":"project","queries":[{"fields":["body"],"query":"经验"}]}),
    )]);
    let call = batch.batch.calls[0].tool_call_id;
    search.execute(batch).await;
    assert_eq!(read["reference"], "n1");
    assert_eq!(
        search.output(call)["results"][0]["hits"][0]["metadata"]["id"],
        read["note"]["metadata"]["id"]
    );
    assert_eq!(search.output(call)["results"][0]["hits"][0]["reference"], "n1");
}

#[tokio::test]
async fn readonly_write_and_full_access_delete_wait_for_precise_approval() {
    let readonly = Fixture::with_exposure(PermissionMode::ReadOnly, TOOLS).await;
    let batch = readonly.admit(&[(
        "memory.create",
        json!({"scope":"global","items":[{"body":"# 临时测试记忆\n"}]}),
    )]);
    assert!(matches!(
        readonly.execute_rejecting(batch).await,
        Some(BatchOutcome::AwaitingApproval { .. })
    ));
    assert!(
        !readonly.service().broker.memory().roots().global.exists(),
        "approval must precede the first Vault write"
    );
    let mut writer = readonly.additional_session(PermissionMode::FullAccess, TOOLS);
    let batch = writer.admit(&[(
        "memory.create",
        json!({"scope":"global","items":[{"body":"# 临时测试记忆\n"}]}),
    )]);
    let call = batch.batch.calls[0].tool_call_id;
    let id = batch.batch.tool_batch_id;
    let group = writer.execute(batch).await;
    writer.continue_after_tools(id, &group);
    let receipt = writer.output(call);
    let batch = writer.admit(&[(
        "memory.delete",
        json!({"scope":"global","targets":[receipt["entries"][0]["reference"]]}),
    )]);
    assert!(matches!(
        writer.execute_rejecting(batch).await,
        Some(BatchOutcome::AwaitingApproval { .. })
    ));
    let vault = writer.service().broker.memory().roots().global.clone();
    assert!(vault.join("experience/临时测试记忆.md").is_file());
}

#[tokio::test]
async fn ordinary_decimal_confidence_survives_admission_and_bad_values_only_affect_one_field() {
    let f = Fixture::with_exposure(PermissionMode::WorkspaceReadWrite, TOOLS).await;
    let args = json!({"scope":"unknown","items":[
        {"body":"# Test instructions","confidence":1.0},
        {"body":"# Log instructions","confidence":"unreadable"},
        {"body":"# Build instructions","confidence":128}
    ]});
    let batch = f.admit_contending(&[("memory.create", args)]).expect("admitted model call");
    let id = batch.batch.calls[0].tool_call_id;
    f.execute(batch).await;
    let output = f.output(id);
    assert_eq!(output["scope"], "project");
    assert_eq!(output["entries"].as_array().expect("entries").len(), 3);
    assert!(
        output["entries"]
            .as_array()
            .expect("entries")
            .iter()
            .all(|entry| entry["state"] == "applied")
    );
    let notices = output["notices"].to_string();
    assert!(
        notices.contains("Unrecognized scope")
            && notices.contains("ignored invalid confidence")
            && notices.contains("confidence clipped")
    );
    let note = std::fs::read_to_string(f.root.join(".memories/experience/Build instructions.md"))
        .expect("saved note");
    assert!(note.contains("confidence: 1"));
    assert!(!note.contains("importance:") && !note.contains("recall_weight:"));
}

#[tokio::test]
async fn a_stale_conversation_number_displays_current_version_and_does_not_write() {
    let mut f = Fixture::with_exposure(PermissionMode::WorkspaceReadWrite, TOOLS).await;
    let create = f.admit(&[(
        "memory.create",
        json!({"scope":"project","items":[{"body":"# First edition"}]}),
    )]);
    let id = create.batch.calls[0].tool_call_id;
    let batch = create.batch.tool_batch_id;
    let group = f.execute(create).await;
    f.continue_after_tools(batch, &group);
    let reference = f.output(id)["entries"][0]["reference"].clone();
    assert_eq!(reference, "n1");
    let path = f.root.join(".memories/experience/First edition.md");
    let original = std::fs::read_to_string(&path).expect("original Markdown");
    std::fs::write(&path, original.replace("First edition", "Second edition"))
        .expect("external rewrite");
    let update = f.admit(&[(
        "memory.update",
        json!({"scope":"project","items":[{"reference":reference,"body":"# Third edition"}]}),
    )]);
    let id = update.batch.calls[0].tool_call_id;
    let batch = update.batch.tool_batch_id;
    let group = f.execute(update).await;
    let receipt = f.output(id);
    let entry = &receipt["entries"][0];
    assert_eq!(entry["state"], "conflict", "{receipt}");
    assert_eq!(entry["note"]["reference"], "n1");
    assert!(
        entry["note"]["note"]["body"]
            .as_str()
            .expect("replacement body")
            .contains("Second edition")
    );
    {
        let store = f.service().broker.lock().expect("journal");
        let result = aura_persistence_v2::tool::execution::call(store.database.connection(), id)
            .expect("call")
            .result
            .expect("terminal result");
        assert_eq!(result.side_effect_state, SideEffectStateV1::NoEffect);
    }
    let body = std::fs::read_to_string(&path).expect("unchanged note");
    assert!(body.contains("Second edition") && !body.contains("Third edition"));
    f.continue_after_tools(batch, &group);
    let retry = f.admit(&[(
        "memory.update",
        json!({"scope":"project","items":[{"reference":reference,"body":"# Third edition"}]}),
    )]);
    let id = retry.batch.calls[0].tool_call_id;
    f.execute(retry).await;
    assert_eq!(f.output(id)["entries"][0]["state"], "applied");
}

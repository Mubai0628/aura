//! A turn Core's restart cut off while Aura stayed open is continued by Core itself: the new Core
//! says "继续" once, ahead of the queue, and the queued message follows it. After Aura was
//! closed nothing continues by itself; the user's 继续 does, and the queue stays paused. A turn
//! cut off again right after Aura continued it is left for the user.
use super::*;
use aura_core_broker::agent_store;
use aura_persistence_v2::agent::restart_continuation::Decision;
use aura_projection_contract::AgentTurnView;
use provider_fixture::Scenario;
use std::time::Duration;

/// Runs `work` on a runtime of its own and then drops that runtime without any graceful stop,
/// as a Core that crashed or was ended leaves its stores.
pub(in crate::agent_application::tests) async fn crashed<T: Send + 'static>(
    work: impl FnOnce() -> std::pin::Pin<Box<dyn std::future::Future<Output = T> + Send>>
    + Send
    + 'static,
) -> T {
    tokio::task::spawn_blocking(move || {
        let process =
            tokio::runtime::Builder::new_current_thread().enable_all().build().expect("runtime");
        let value = process.block_on(work());
        process.shutdown_timeout(Duration::from_secs(2));
        value
    })
    .await
    .expect("the crashed runtime's work")
}

async fn requests_reach(provider: &Provider, count: usize) {
    tokio::time::timeout(Duration::from_secs(30), async {
        while provider.requests.lock().expect("requests").len() < count {
            tokio::time::sleep(Duration::from_millis(20)).await;
        }
    })
    .await
    .expect("the model requests arrive");
}

/// One turn whose model request is held, with one message queued behind it; then the Core
/// "crashes". Returns the session and the cut-off turn.
async fn cut_off_with_a_queued_message(
    host: &Arc<crate::r03_tests::Fixture>,
    provider: &Arc<Provider>,
) -> (SessionId, TurnTaskId) {
    let (host, provider) = (host.clone(), provider.clone());
    crashed(move || {
        Box::pin(async move {
            let (runtime, start) = waiting::begin(&host, &provider, AgentTaskMode::Normal).await;
            requests_reach(&provider, 1).await;
            crate::r03_tests::success(
                &runtime,
                "agent.submit",
                json!(AgentSubmitRequest {
                    computer_mode: None,
                    session_id: start.turn.session_id,
                    text: "Then the queued request".into(),
                    destination: AgentInputLane::NextTurn,
                    skill_ids: Vec::new(),
                    reasoning_effort: None,
                    speed_mode: None,
                    attachments: Vec::new(),
                    references: Vec::new(),
                }),
            )
            .await;
            (start.turn.session_id, start.turn.turn_task_id)
        })
    })
    .await
}

fn agent(runtime: &crate::RuntimeState) -> Arc<AgentApplication> {
    let crate::StartupMode::Ready(services) = &runtime.startup_mode else { panic!("Core ready") };
    services.agent_required()
}

async fn turns(runtime: &crate::RuntimeState, session_id: SessionId) -> Vec<AgentTurnView> {
    agent(runtime)
        .history(AgentHistoryRequest {
            session_id,
            before_turn_task_id: None,
            within_turn: None,
            limit: 10,
        })
        .await
        .expect("history")
        .turns
}

/// Waits until the session has `count` turns and the last of them completed.
async fn completed_turns(
    runtime: &crate::RuntimeState,
    session_id: SessionId,
    count: usize,
) -> Vec<AgentTurnView> {
    tokio::time::timeout(Duration::from_secs(30), async {
        loop {
            let seen = turns(runtime, session_id).await;
            if seen.len() == count
                && seen
                    .last()
                    .is_some_and(|last| matches!(last.turn.state, TurnTaskState::Completed { .. }))
            {
                return seen;
            }
            tokio::time::sleep(Duration::from_millis(30)).await;
        }
    })
    .await
    .expect("the turns complete")
}

/// The session's model, as the composer leaves it bound, so the queue can start its message.
async fn bind_model(runtime: &crate::RuntimeState, session_id: SessionId, cut: TurnTaskId) {
    let configured = agent(runtime)
        .store
        .read(agent_store::StoreStep::operation("test.model"), move |db| {
            let run = aura_persistence_v2::agent::turns::load(db, cut)?.agent_run_id;
            aura_persistence_v2::agent::application::configuration(db, run)
        })
        .await
        .expect("the cut-off run's configuration");
    crate::r03_tests::success(
        runtime,
        "models.session.set_binding",
        json!({
            "expected_revision": "0",
            "session_id": session_id,
            "model_profile_id": configured.request.model_profile_id,
        }),
    )
    .await;
}

fn said(view: &AgentTurnView) -> String {
    view.user_messages
        .iter()
        .find(|message| message.event_id == view.turn.root_user_event_id)
        .map(|message| message.text.clone())
        .unwrap_or_default()
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_cut_off_while_aura_stayed_open_is_continued_and_the_queue_follows() {
    let host = Arc::new(crate::r03_tests::Fixture::new());
    let provider = Arc::new(Provider::scenario(Scenario::RecoveredSession).await);
    let (session_id, cut) = cut_off_with_a_queued_message(&host, &provider).await;

    let runtime = host.start().await;
    bind_model(&runtime, session_id, cut).await;
    let decisions = agent(&runtime).continue_after_restart(CoreRestartCause::Unresponsive).await;
    assert_eq!(decisions, vec![(cut, Decision::Continue)]);

    let seen = completed_turns(&runtime, session_id, 3).await;
    assert_eq!(seen[0].turn.turn_task_id, cut);
    assert!(matches!(seen[0].turn.state, TurnTaskState::RecoveryRequired { .. }));
    assert_eq!(seen[1].turn.root_user_event_id, seen[0].turn.root_user_event_id);
    assert!(seen[1].user_messages.is_empty(), "automatic recovery must not create a user message");
    let note = seen[1].auto_continued.as_ref().expect("the conversation says it continued");
    assert_eq!(note.cause, CoreRestartCause::Unresponsive);
    assert!(matches!(seen[1].turn.state, TurnTaskState::Completed { .. }));
    assert_eq!(said(&seen[2]), "Then the queued request", "the queue follows the continuation");
    assert_eq!(seen[2].auto_continued, None);
    let requests = provider.requests.lock().expect("requests").clone();
    assert_eq!(requests.len(), 3, "the cut-off request is never sent again");
    let continued = requests[1].to_string();
    assert!(
        continued.contains("then continued it on its own")
            && continued.contains("sent by Aura, not typed by the user"),
        "the model is told the 继续 is Aura's: {continued}"
    );
    // Once is all: the start's list is spent.
    assert_eq!(agent(&runtime).continue_after_restart(CoreRestartCause::Crash).await, vec![]);
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn after_aura_was_closed_only_the_users_continue_continues_and_the_queue_waits() {
    let host = Arc::new(crate::r03_tests::Fixture::new());
    let provider = Arc::new(Provider::scenario(Scenario::RecoveredSession).await);
    let (session_id, cut) = cut_off_with_a_queued_message(&host, &provider).await;

    // Aura was closed: Main passes no cause, so nothing is continued by itself.
    let runtime = host.start().await;
    bind_model(&runtime, session_id, cut).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(turns(&runtime, session_id).await.len(), 1);
    {
        // A second window must not start a successor while the first window is
        // publishing a user-confirmed file restore for the same conversation.
        let _held = aura_persistence_v2::agent::resumption::FileRestoreClaim::acquire(session_id)
            .expect("claims the reviewed session");
        let during = crate::r03_tests::request(
            &runtime,
            "agent.continue",
            json!(AgentContinueRequest {
                session_id,
                turn_task_id: cut,
                expected_revision: None,
                root_user_event_id: None,
                confirmed_through: None,
                reviewed_interruption: None,
            }),
        )
        .await;
        assert!(during.get("error").is_some(), "started during rollback");
        assert_eq!(turns(&runtime, session_id).await.len(), 1);
    }

    crate::r03_tests::success(
        &runtime,
        "agent.continue",
        json!(AgentContinueRequest {
            session_id,
            turn_task_id: cut,
            expected_revision: None,
            root_user_event_id: None,
            confirmed_through: None,
            reviewed_interruption: None,
        }),
    )
    .await;
    let seen = completed_turns(&runtime, session_id, 2).await;
    assert_eq!(seen[1].turn.root_user_event_id, seen[0].turn.root_user_event_id);
    assert!(seen[1].user_messages.is_empty(), "manual recovery reuses the original input");
    assert_eq!(seen[1].auto_continued, None, "the user continued it");
    let continued =
        provider.requests.lock().expect("requests").last().expect("request").to_string();
    assert!(continued.contains("Aura restarted while it was running."), "{continued}");
    assert!(
        !continued.contains("then continued it on its own")
            && !continued.contains("sent by Aura, not typed by the user"),
        "manual continuation must not carry the automatic restart marker"
    );
    tokio::time::sleep(Duration::from_millis(300)).await;
    assert_eq!(turns(&runtime, session_id).await.len(), 2, "the queue waits for the user");
    let inbox = agent(&runtime).inbox(AgentSessionRequest { session_id }).await.expect("inbox");
    assert!(inbox.paused && inbox.messages.len() == 1, "{inbox:?}");

    // The same 继续 again is stale: the turn was already continued.
    let stale = crate::r03_tests::request(
        &runtime,
        "agent.continue",
        json!(AgentContinueRequest {
            session_id,
            turn_task_id: cut,
            expected_revision: None,
            root_user_event_id: None,
            confirmed_through: None,
            reviewed_interruption: None,
        }),
    )
    .await;
    assert!(stale.get("error").is_some(), "{stale}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn the_continuing_turn_is_sent_where_the_cut_off_turn_stopped() {
    let host = Arc::new(crate::r03_tests::Fixture::new());
    let provider = Arc::new(Provider::scenario(Scenario::RecoveredSession).await);
    let (session_id, cut) = cut_off_with_a_queued_message(&host, &provider).await;
    let runtime = host.start().await;
    bind_model(&runtime, session_id, cut).await;
    crate::r03_tests::success(
        &runtime,
        "agent.continue",
        json!(AgentContinueRequest {
            session_id,
            turn_task_id: cut,
            expected_revision: None,
            root_user_event_id: None,
            confirmed_through: None,
            reviewed_interruption: None,
        }),
    )
    .await;
    let seen = completed_turns(&runtime, session_id, 2).await;

    let requests = provider.requests.lock().expect("requests").clone();
    let messages = requests[1]["messages"].as_array().expect("messages").clone();
    let text = |message: &Value| match &message["content"] {
        Value::String(text) => text.clone(),
        other => other.to_string(),
    };
    let original = said(&seen[0]);
    assert_eq!(
        messages
            .iter()
            .filter(|m| {
                m["role"] == "user"
                    && !text(m).contains("<Current-Task-State>")
                    && text(m).contains(&original)
            })
            .count(),
        1
    );
    assert!(
        messages.iter().any(|m| m["role"] == "assistant" && text(m).contains("Aura restarted"))
    );
    assert!(messages.iter().all(|m| m["role"] != "user" || text(m) != "继续"));
    assert!(requests[1].to_string().contains("resume_from_confirmed_progress"));
    assert!(requests[1].to_string().contains("manual_continue"));
    assert!(requests[1].to_string().contains("continuation_prompt"));
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_cut_off_again_right_after_aura_continued_it_is_left_for_the_user() {
    let host = Arc::new(crate::r03_tests::Fixture::new());
    // Every request is held: the continuation is cut off too.
    let provider = Arc::new(Provider::scenario(Scenario::Hold).await);
    let (session_id, cut) = cut_off_with_a_queued_message(&host, &provider).await;

    let (second_host, second_provider) = (host.clone(), provider.clone());
    let continued = crashed(move || {
        Box::pin(async move {
            let runtime = second_host.start().await;
            bind_model(&runtime, session_id, cut).await;
            let decisions = agent(&runtime).continue_after_restart(CoreRestartCause::Crash).await;
            requests_reach(&second_provider, 2).await;
            let latest =
                turns(&runtime, session_id).await.last().map(|view| view.turn.turn_task_id);
            (decisions, latest)
        })
    })
    .await;
    assert_eq!(continued.0, vec![(cut, Decision::Continue)]);
    let continuation = continued.1.expect("the continuation turn");
    assert_ne!(continuation, cut);

    let runtime = host.start().await;
    let decisions = agent(&runtime).continue_after_restart(CoreRestartCause::Crash).await;
    assert_eq!(decisions, vec![(continuation, Decision::RestartLoop)]);
    tokio::time::sleep(Duration::from_millis(300)).await;
    let seen = turns(&runtime, session_id).await;
    assert_eq!(seen.len(), 2, "nothing more is started by itself");
    assert!(matches!(seen[1].turn.state, TurnTaskState::RecoveryRequired { .. }));
    assert_eq!(provider.requests.lock().expect("requests").len(), 2);
}

/// A turn that was running when Aura was closed normally, with time for the runs to end, is cut
/// off as by any restart: it is not continued by itself when Aura opens again, the user's 继续
/// continues it, and the model reads that Aura restarted, not that the user stopped it.
#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn a_turn_running_when_aura_was_closed_waits_for_the_users_continue() {
    let host = Arc::new(crate::r03_tests::Fixture::new());
    let provider = Arc::new(Provider::scenario(Scenario::RecoveredSession).await);
    let (first_host, first_provider) = (host.clone(), provider.clone());
    let (session_id, cut) = crashed(move || {
        Box::pin(async move {
            let (runtime, start) =
                waiting::begin(&first_host, &first_provider, AgentTaskMode::Normal).await;
            requests_reach(&first_provider, 1).await;
            // Aura closes: the agent stops its runs the way a normal exit does.
            let app = agent(&runtime);
            app.shutdown();
            let run = start.run.agent_run_id;
            tokio::time::timeout(Duration::from_secs(20), async {
                while app.supervisor().is_active(run) {
                    tokio::time::sleep(Duration::from_millis(20)).await;
                }
            })
            .await
            .expect("the run ends with the shutdown");
            (start.turn.session_id, start.turn.turn_task_id)
        })
    })
    .await;

    let runtime = host.start().await;
    bind_model(&runtime, session_id, cut).await;
    tokio::time::sleep(Duration::from_millis(300)).await;
    let seen = turns(&runtime, session_id).await;
    assert_eq!(seen.len(), 1, "nothing continues by itself");
    let cut_off = matches!(
        &seen[0].turn.state,
        TurnTaskState::RecoveryRequired { reason } if reason == "agent.core_restarted"
    );
    assert!(cut_off, "the closed turn waits for 继续: {:?}", seen[0].turn.state);
    crate::r03_tests::success(
        &runtime,
        "agent.continue",
        json!(AgentContinueRequest {
            session_id,
            turn_task_id: cut,
            expected_revision: None,
            root_user_event_id: None,
            confirmed_through: None,
            reviewed_interruption: None,
        }),
    )
    .await;
    let seen = completed_turns(&runtime, session_id, 2).await;
    assert_eq!(seen[1].turn.root_user_event_id, seen[0].turn.root_user_event_id);
    assert!(seen[1].user_messages.is_empty());
    let continued =
        provider.requests.lock().expect("requests").last().expect("request").to_string();
    assert!(continued.contains("Aura restarted while it was running."), "{continued}");
    assert!(!continued.contains("The user stopped"), "{continued}");
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn stopped_goal_restarts_once_at_the_same_input_without_approving_a_second_submission() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Hold).await;
    let (runtime, start) = waiting::begin(&host, &provider, AgentTaskMode::Goal).await;
    requests_reach(&provider, 1).await;
    let session_id = start.turn.session_id;
    let run = AgentRunRequest { session_id, agent_run_id: start.run.agent_run_id };
    let ended: AgentRunProjection = serde_json::from_value(
        crate::r03_tests::success(&runtime, "agent.cancel", json!(run)).await,
    )
    .expect("cancelled");
    let runtime = host.restart(runtime).await;
    let app = agent(&runtime);
    let input = AgentContinueRequest {
        session_id,
        turn_task_id: ended.turn.turn_task_id,
        expected_revision: Some(ended.turn.revision),
        root_user_event_id: Some(ended.turn.root_user_event_id),
        confirmed_through: None,
        reviewed_interruption: None,
    };
    let mut stale = input.clone();
    stale.expected_revision = Some(Revision::new(0));
    assert!(app.continue_turn(CommandInvocationId::new(), stale).await.is_err());
    let mut other = input.clone();
    other.root_user_event_id = Some(EventId::new());
    assert!(app.continue_turn(CommandInvocationId::new(), other).await.is_err());
    let (a, b) = tokio::join!(
        app.continue_turn(CommandInvocationId::new(), input.clone()),
        app.continue_turn(CommandInvocationId::new(), input.clone())
    );
    let continued = a.expect("first window");
    assert_eq!(continued.run.agent_run_id, b.expect("second window").run.agent_run_id);
    assert_ne!(continued.run.agent_run_id, run.agent_run_id);
    assert_eq!(continued.turn.mode, AgentTaskMode::Goal);
    assert_eq!(continued.turn.root_user_event_id, start.turn.root_user_event_id);
    requests_reach(&provider, 2).await;
    let timeline = turns(&runtime, session_id).await;
    assert_eq!(timeline.len(), 2);
    assert_eq!(timeline[0].turn.state, TurnTaskState::Cancelled);
    assert!(timeline[1].user_messages.is_empty());
    assert_eq!(
        timeline[1].source.as_ref().expect("original turn").source_turn_task_id,
        input.turn_task_id
    );
    assert_eq!(
        timeline[0].goal.as_ref().expect("previous goal").budget,
        timeline[1].goal.as_ref().expect("continued goal").budget
    );
    let successor = AgentRunRequest { session_id, agent_run_id: continued.run.agent_run_id };
    crate::r03_tests::success(&runtime, "agent.cancel", json!(successor)).await;
}

#[tokio::test(flavor = "multi_thread", worker_threads = 2)]
async fn durable_receipt_survives_a_new_core_for_queued_input_and_rejects_payload_substitution() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Hold).await;
    let (runtime, start) = waiting::begin(&host, &provider, AgentTaskMode::Normal).await;
    requests_reach(&provider, 1).await;
    let session_id = start.turn.session_id;
    let command = CommandInvocationId::new();
    let mut pending = AgentSubmitRequest::new(session_id, "queued once", AgentInputLane::NextTurn);
    pending.attachments.push(AgentAttachmentDraft::Text {
        name: "notes.txt".into(),
        text: "attached proof".into(),
    });
    let probe = AgentSubmissionProbe { session_id, command_invocation_id: command };
    assert!(!agent(&runtime).submission_receipt(probe.clone()).await.expect("not sent").accepted);
    agent(&runtime).submit(command, pending.clone()).await.expect("queue");
    let runtime = host.restart(runtime).await;
    assert!(agent(&runtime).submission_receipt(probe).await.expect("accepted").accepted);
    let outcome = agent(&runtime).submit(command, pending.clone()).await.expect("same receipt");
    assert_eq!(outcome.messages.len(), 1);
    assert_eq!(outcome.messages[0].attachments.len(), 1);
    pending.attachments.clear();
    assert!(agent(&runtime).submit(command, pending).await.is_err());
}

#[tokio::test]
async fn an_older_interruption_requires_the_timeline_the_user_reviewed() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Hold).await;
    let (runtime, session, model) = waiting::prepare(&host, &provider).await;
    let mut stopped = Vec::new();
    for i in 1..=2 {
        let run = waiting::start(&runtime, session, model, AgentTaskMode::Normal).await;
        requests_reach(&provider, i).await;
        let ended: AgentRunProjection = serde_json::from_value(
            crate::r03_tests::success(
                &runtime,
                "agent.cancel",
                json!({"session_id":session,"agent_run_id":run.run.agent_run_id}),
            )
            .await,
        )
        .expect("stopped");
        stopped.push(ended.turn);
    }
    let first = &stopped[0];
    let unrelated = &stopped[1];
    assert_ne!(first.root_user_event_id, unrelated.root_user_event_id);
    let summary = crate::r03_tests::success(
        &runtime,
        "agent.changes.preview",
        json!({
            "session_id":session,"turn_task_id":first.turn_task_id
        }),
    )
    .await;
    assert_eq!(summary["review"]["later_turns"], 1);
    assert_eq!(summary["review"]["confirmed_through"], json!(unrelated.turn_task_id));
    assert_eq!(summary["review"]["attempts"][0]["agent_run_id"], json!(first.agent_run_id));
    let mut request = json!({"session_id":session,"turn_task_id":first.turn_task_id,
        "root_user_event_id":first.root_user_event_id,"expected_revision":first.revision});
    let app = agent(&runtime);
    for invalid in [None, Some(first.turn_task_id)] {
        if let Some(id) = invalid {
            request["confirmed_through"] = json!(id);
        }
        assert!(
            app.continue_turn(
                CommandInvocationId::new(),
                serde_json::from_value(request.clone()).expect("replay continuation request")
            )
            .await
            .is_err()
        );
    }
    request["confirmed_through"] = summary["review"]["confirmed_through"].clone();
    let resumed = app
        .continue_turn(
            CommandInvocationId::new(),
            serde_json::from_value(request).expect("competing request"),
        )
        .await
        .expect("reviewed");
    assert_eq!(resumed.turn.root_user_event_id, first.root_user_event_id);
    let timeline = turns(&runtime, session).await;
    assert_eq!(timeline.len(), 3);
    assert_eq!(timeline[1].turn.turn_task_id, unrelated.turn_task_id);
    assert!(timeline[2].user_messages.is_empty());
    crate::r03_tests::success(
        &runtime,
        "agent.cancel",
        json!({"session_id":session,"agent_run_id":resumed.run.agent_run_id}),
    )
    .await;
}

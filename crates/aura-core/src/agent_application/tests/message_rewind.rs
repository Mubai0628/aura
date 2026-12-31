use super::*;

async fn before(
    runtime: &crate::RuntimeState,
    session: SessionId,
    pivot: &TurnTask,
) -> AgentSessionBranchResult {
    serde_json::from_value(
        call(
            runtime,
            "agent.session.branch",
            json!({
               "session_id":session, "turn_task_id":pivot.turn_task_id,
               "before_user_event_id":pivot.root_user_event_id,
            }),
        )
        .await,
    )
    .expect("rewind result")
}

#[tokio::test]
async fn rewind_carries_only_the_prefix_even_on_a_branch_and_keeps_the_original() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Branching).await;
    let (runtime, source, model) =
        waiting::prepare_in_mode(&host, &provider, PermissionMode::WorkspaceReadWrite).await;
    let first = turn(&runtime, source, model, FIRST).await;
    let second = turn(&runtime, source, model, NEXT).await;
    turn(&runtime, source, model, AGAIN).await;
    let prefix = history_part(&requests(&provider)[4]);
    let made = before(&runtime, source, &second.turn).await;
    let view = history(&runtime, made.session_id).await;
    assert_eq!(view.turns.len(), 1);
    assert!(view.turns[0].imported);
    assert_eq!(view.turns[0].turn.turn_task_id, first.turn.turn_task_id);
    assert_eq!(view.branch_origin.expect("back link").source_session_id, source);
    let edited = "REPLACEMENT-QUESTION-528";
    turn(&runtime, made.session_id, model, edited).await;
    let sent = requests(&provider);
    let last = sent.last().expect("edited request");
    assert_eq!(history_part(last), prefix, "the model receives precisely the older dialog");
    let messages = last["messages"].to_string();
    assert!(messages.contains(edited) && !messages.contains(NEXT) && !messages.contains(AGAIN));
    let original = history(&runtime, source).await;
    assert_eq!(original.turns.len(), 3);
    assert_eq!(original.turns[1].user_messages[0].text, NEXT);
    assert_eq!(original.turns[2].user_messages[0].text, AGAIN);
    let nested = before(&runtime, made.session_id, &view.turns[0].turn).await;
    let empty = history(&runtime, nested.session_id).await;
    assert!(empty.turns.is_empty());
    assert_eq!(
        empty.branch_origin.expect("empty prefix back link").source_session_id,
        made.session_id
    );
    turn(&runtime, nested.session_id, model, "FIRST-EDITED-397").await;
    let sent = requests(&provider);
    let last = &sent.last().expect("edited first")["messages"];
    assert_eq!(
        last.as_array()
            .expect("messages")
            .iter()
            .filter(|m| {
                m["role"] == "user"
                    && !m["content"]
                        .as_str()
                        .is_some_and(|text| text.contains("<Current-Task-State>"))
            })
            .count(),
        1
    );
    assert!(!last.to_string().contains(FIRST));
    let empty = before(&runtime, source, &first.turn).await;
    assert!(history(&runtime, empty.session_id).await.turns.is_empty());
}

#[tokio::test]
async fn rewind_cannot_splice_a_different_root_into_a_turn() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Branching).await;
    let (runtime, source, model) =
        waiting::prepare_in_mode(&host, &provider, PermissionMode::WorkspaceReadWrite).await;
    let first = turn(&runtime, source, model, FIRST).await;
    let current =
        services(&runtime).persistence.workspace_session_projection().expect("source").sessions;
    let refused=crate::r03_tests::request(&runtime,"agent.session.branch",json!({
        "session_id":source, "turn_task_id":first.turn.turn_task_id, "before_user_event_id":EventId::new(),
    })).await;
    assert!(
        refused["error"]["message"]
            .as_str()
            .unwrap_or_default()
            .contains("agent.branch_turn_unknown"),
        "{refused}"
    );
    assert_eq!(
        services(&runtime)
            .persistence
            .workspace_session_projection()
            .expect("source")
            .sessions
            .len(),
        current.len()
    );
}

//! After the model asks the user a question, recall reads what the user said: the words in the
//! answer, or the input before the question when the answer has none.
use super::{
    memory_fixture::{MemoryFixture, recalled_notes},
    *,
};

const CURRENT_REPORT: &str = "rules/report-b.md";

/// Starts `text` in the scripted question scenario, answers its question with `value` and
/// returns the recalled paths of every model request, in order.
async fn recalled_around_an_answer(
    name: &str,
    text: &str,
    value: QueryAnswerValue,
) -> Vec<Vec<String>> {
    let provider = Provider::scenario(provider_fixture::Scenario::Query).await;
    let fixture = MemoryFixture::new(&provider.url, name, PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_project_a();
    let run = fixture.start(text).await;
    let request = AgentRunRequest { session_id: fixture.session, agent_run_id: run };
    let waiting = waiting::wait(&fixture.runtime, &request, |p| {
        matches!(p.turn.state, TurnTaskState::AwaitingQuery { .. })
    })
    .await;
    fixture.app.idle(run).await.expect("the run's worker settles");
    let query = waiting.pending_query.as_ref().expect("a waiting question");
    crate::r03_tests::success(
        &fixture.runtime,
        "agent.query.answer",
        json!(AgentQueryAnswerRequest {
            session_id: fixture.session,
            agent_run_id: run,
            query_id: query.query_id,
            expected_revision: query.revision,
            answers: vec![QueryAnswer { question_id: "choice".into(), value }],
        }),
    )
    .await;
    fixture.completed(run).await;
    let requests = provider.requests.lock().expect("loopback requests");
    // Search, load, ask; then the step after the answer and the step after its source check.
    assert_eq!(requests.len(), 5, "the scripted question scenario's requests");
    requests
        .iter()
        .map(|request| {
            recalled_notes(request)
                .iter()
                .filter_map(|note| note["path"].as_str().map(str::to_owned))
                .collect()
        })
        .collect()
}

#[tokio::test]
async fn a_declined_question_keeps_recall_on_the_users_input() {
    let recalled = recalled_around_an_answer(
        "recall-declined",
        "题名规范是什么？",
        QueryAnswerValue::Declined,
    )
    .await;
    assert!(recalled[0].iter().any(|path| path == CURRENT_REPORT), "{recalled:?}");
    assert!(recalled.iter().all(|paths| *paths == recalled[0]), "{recalled:?}");
}

#[tokio::test]
async fn a_typed_answer_is_what_recall_reads_next() {
    let recalled = recalled_around_an_answer(
        "recall-typed",
        "港口天气今天怎么样？",
        QueryAnswerValue::Custom { text: "题名规范".into() },
    )
    .await;
    assert!(recalled[..3].iter().all(Vec::is_empty), "{recalled:?}");
    assert!(
        recalled[3..].iter().all(|paths| paths.iter().any(|path| path == CURRENT_REPORT)),
        "{recalled:?}"
    );
}

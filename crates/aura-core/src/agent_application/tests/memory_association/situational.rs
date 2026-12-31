use super::*;
use aura_memory::MemorySearch;
use std::fs;

const LEDGER: &str = "drafts/opalfinch-ledger.tsv";
const NOTE: &str = "rules/opalfinch-ledger.md";
const EDIT: (&str, &str) = (
    "fs.write",
    r#"{"path":"drafts/opalfinch-ledger.tsv","text":"batch\tamount\n","expected":{"expected_kind":"absent"}}"#,
);

#[tokio::test]
async fn courtesy_answer_still_recalls_the_active_file_rule() {
    let provider = Provider::scenario(provider_fixture::Scenario::Sequence {
        calls: &[
            EDIT,
            (
                "query.user_question",
                r#"{"questions":[{"id":"next","text":"Which check should follow?","answer_type":{"type":"text"}}]}"#,
            ),
        ],
    })
    .await;
    let fixture = ledger_fixture(&provider).await;
    let exact = fixture
        .project_vault()
        .search_related(&MemorySearch { query: LEDGER.into(), ..Default::default() })
        .expect("the file rule is searchable");
    assert!(exact.hits.iter().any(|hit| hit.path == NOTE));
    // The provider's file write supplies the path. The user's opening words leave it unspecified.
    let run = fixture.start("Prepare the next step and ask before proceeding.").await;
    let status = AgentRunRequest { session_id: fixture.session, agent_run_id: run };
    let waiting = waiting::wait(&fixture.runtime, &status, |p| {
        matches!(p.turn.state, TurnTaskState::AwaitingQuery { .. })
    })
    .await;
    fixture.app.idle(run).await.expect("waiting for a user answer");
    assert_ledger_edit(&fixture);
    let before = provider.requests.lock().expect("requests before the answer").len();
    let question = waiting.pending_query.as_ref().expect("pending question");
    crate::r03_tests::success(
        &fixture.runtime,
        "agent.query.answer",
        json!(AgentQueryAnswerRequest {
            session_id: fixture.session,
            agent_run_id: run,
            query_id: question.query_id,
            expected_revision: question.revision,
            answers: vec![QueryAnswer {
                question_id: "next".into(),
                value: QueryAnswerValue::Custom { text: "谢谢".into() },
            }],
        }),
    )
    .await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("loopback requests");
    assert!(
        recalled_notes(&requests[0]).iter().all(|note| note["path"] != NOTE),
        "the opening request has no file-specific evidence to reuse"
    );
    let resumed = requests.get(before).expect("request after the courtesy answer");
    let messages = resumed["messages"].as_array().expect("resumed Chat messages");
    assert!(
        messages.iter().any(|message| {
            message["role"] == "user"
                && message["content"]
                    .as_str()
                    .and_then(aura_agent_domain::query_reply_words)
                    .is_some_and(|words| words == "谢谢")
        }),
        "the latest answer supplies the courtesy words"
    );
    let release = aura_tool_registry::agent_release::release().expect("tool release");
    let _write_tool = release.entry(EDIT.0).expect("fixture file write");
    let write_name = aura_model_domain::provider_clean_wire_tool_name(EDIT.0);
    assert!(
        messages
            .iter()
            .filter(|message| message["role"] == "assistant")
            .filter_map(|message| message["tool_calls"].as_array())
            .flatten()
            .map(|call| &call["function"])
            .filter(|function| function["name"] == write_name)
            .any(|function| {
                let encoded = function["arguments"].as_str().expect("encoded write arguments");
                let arguments: Value =
                    serde_json::from_str(encoded).expect("historical write arguments");
                arguments["path"] == LEDGER
            }),
        "the resumed request retains the write to {LEDGER}"
    );
    assert!(
        messages
            .iter()
            .filter(|message| {
                message["role"] == "user"
                    && !message["content"]
                        .as_str()
                        .is_some_and(|text| text.contains("<Current-Task-State>"))
            })
            .all(|message| {
                !message["content"].as_str().expect("text-only user message").contains("opalfinch")
            }),
        "user messages leave the file name unspecified"
    );
    assert_recalled(resumed, "the courtesy answer left this file active");
}

#[tokio::test]
async fn continue_recalls_the_rule_for_the_previous_turns_edit() {
    let provider =
        Provider::scenario(provider_fixture::Scenario::Sequence { calls: &[EDIT] }).await;
    let fixture = ledger_fixture(&provider).await;
    let first = fixture.start("先修改 drafts/opalfinch-ledger.tsv 的首列。").await;
    fixture.completed(first).await;
    assert_ledger_edit(&fixture);
    let before = provider.requests.lock().expect("previous turn requests").len();

    let second = fixture.start("继续").await;
    fixture.completed(second).await;
    let requests = provider.requests.lock().expect("loopback requests");
    assert_recalled(&requests[0], "the previous turn names the file");
    let continued = requests.get(before).expect("the new turn's first request");
    assert_recalled(continued, "the prior turn edited this file");
    let reference = |request: &Value| {
        recalled_notes(request)
            .iter()
            .find(|note| note["path"] == NOTE)
            .and_then(|note| note["reference"].as_str())
            .expect("recall shows a conversation number")
            .to_owned()
    };
    assert_eq!(reference(&requests[0]), reference(continued));
    assert!(reference(continued).starts_with('n'));
}

async fn ledger_fixture(provider: &Provider) -> MemoryFixture {
    let fixture =
        MemoryFixture::new(&provider.url, "opalfinch", PermissionMode::WorkspaceReadWrite).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.include_fixed_tool("fs.write").await;
    fixture.seed_project_a();
    let drafts = fixture.workspace.root.join("drafts");
    fs::create_dir(&drafts).expect("fixture drafts directory");
    fixture
}

fn assert_ledger_edit(fixture: &MemoryFixture) {
    let written = fs::read_to_string(fixture.workspace.root.join(LEDGER)).expect("real file edit");
    assert_eq!(written, "batch\tamount\n");
}

fn assert_recalled(request: &Value, context: &str) {
    let notes = recalled_notes(request);
    assert!(
        notes.iter().any(|note| note["scope"] == "project" && note["path"] == NOTE),
        "{context}, but {NOTE} was absent: {notes:?}"
    );
}

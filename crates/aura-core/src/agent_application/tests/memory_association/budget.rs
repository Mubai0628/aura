use super::*;
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryWrite, WriteActor};

#[tokio::test]
async fn a_roomy_request_recalls_more_than_three_strong_notes() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture = MemoryFixture::new(&provider.url, "emberweft", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    let writes = [
        "Check the seal on the tray.",
        "Measure the sample at the intake.",
        "Record the morning batch number.",
        "Read the indicator on the rack.",
        "Keep a dated copy of the worksheet.",
    ]
    .into_iter()
    .enumerate()
    .map(|(slot, check)| MemoryWrite {
        path: aura_domain_common::WorkspacePath::parse(format!("rules/emberweft-{slot}.md"))
            .expect("fixture note path"),
        note: MemoryDocument {
            metadata: MemoryMetadata::new(MemoryScope::Project, "rules".into()),
            body: format!("# Emberweft validation\n{check}\n"),
        },
        expected_hash: None,
    })
    .collect::<Vec<_>>();
    fixture
        .project_vault()
        .write(&writes, &WriteActor { kind: "user".into(), ..Default::default() })
        .expect("write five active notes");

    // The loopback profile has a 256k context window and this is the first turn.
    let run = fixture.start("Emberweft validation").await;
    fixture.completed(run).await;
    let relevant = {
        let requests = provider.requests.lock().expect("loopback requests");
        let notes = recalled_notes(requests.first().expect("first request"));
        writes
            .iter()
            .filter(|write| notes.iter().any(|note| note["path"] == write.path.as_str()))
            .count()
    };
    assert!(relevant > 3, "only {relevant} of five relevant notes reached the roomy request");
    let history = crate::r03_tests::success(
        &fixture.runtime,
        "agent.history",
        serde_json::json!({"session_id": fixture.session, "limit": 1}),
    )
    .await;
    let step = &history["turns"][0]["assistant_messages"][0]["model_step_id"];
    let inspection: aura_context_domain::AgentPromptInspection = serde_json::from_value(
        crate::r03_tests::success(
            &fixture.runtime,
            "agent.inspector",
            serde_json::json!({"session_id": fixture.session, "model_step_id": step}),
        )
        .await,
    )
    .expect("with association");
    let section = inspection
        .projection
        .sections
        .iter()
        .find(|section| section.kind == aura_context_domain::ContextSectionKind::CurrentTaskState)
        .expect("task state");
    let associated = section.association_tokens.expect("separate association accounting");
    assert!(associated > 0 && associated < section.estimated_tokens);
}

#[tokio::test]
async fn an_association_that_cannot_fit_leaves_the_step_and_output_room_intact() {
    const LONG: &str = "rules/serein-review.md";
    let (tight, pristine) =
        tight_request("tight-serein", "Serein review checklist", 3_500, |vault, query| {
            write_notes(vault, &[(LONG, long_body("Serein review checklist"))]);
            let candidates = related(vault, query);
            assert!(candidates.iter().any(|hit| hit.path == LONG && hit.excerpt.len() > 700));
        })
        .await;
    assert!(recalled_notes(&tight).is_empty());
    assert_unchanged_outside_association(&tight, &pristine);
}

#[tokio::test]
async fn a_tight_request_keeps_the_stronger_notes_that_fit() {
    const SHORT: &str = "rules/larch-intake.md";
    const LONG: &str = "rules/larch-intake-log.md";
    let topic = "Larch intake checklist";
    let (tight, pristine) = tight_request("tight-larch", topic, 6_000, |vault, query| {
        write_notes(
            vault,
            &[
                (SHORT, format!("# {topic}\n{topic}: keep the signed copy.\n")),
                (LONG, long_body(topic)),
            ],
        );
        // The premise: both pass the literal gate and the long note ranks below the short one.
        let order = related(vault, query).into_iter().map(|hit| hit.path).collect::<Vec<_>>();
        assert_eq!(order, [SHORT, LONG], "fixture ranking");
    })
    .await;
    let paths = recalled_notes(&tight)
        .iter()
        .map(|note| note["path"].as_str().expect("note path").to_owned())
        .collect::<Vec<_>>();
    assert_eq!(paths, [SHORT], "the lowest-ranked note that does not fit is dropped first");
    assert_unchanged_outside_association(&tight, &pristine);
}

/// Runs `topic` once with an empty Vault, shrinks the window to leave `remainder` tokens
/// after the base request and its output room, seeds the Vault, and runs it again in a new
/// session. Returns the second request and the first one.
async fn tight_request(
    name: &str,
    topic: &str,
    remainder: u64,
    seed: impl FnOnce(&aura_memory::Vault, &str),
) -> (Value, Value) {
    use crate::agent_application::tests::{
        session_setup::count_by_bytes,
        waiting::l10_19_compaction::{asks_compaction, resize, used},
    };

    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let mut fixture = MemoryFixture::new(&provider.url, name, PermissionMode::ReadOnly).await;
    count_by_bytes(fixture.model);
    fixture.include_fixed_tool("memory.read").await;
    let query = format!("{topic}. {}", "Retain this input as written. ".repeat(500));
    let run = fixture.start(&query).await;
    fixture.completed(run).await;
    let baseline = used(&fixture.runtime, fixture.session, 0).await;
    let before = provider.requests.lock().expect("baseline request").len();
    let pristine = provider.requests.lock().expect("baseline request")[0].clone();

    // The base fits inside the 85% threshold. The association uses only a tenth of the remainder.
    let input_budget = baseline + remainder;
    let window = (input_budget * 100).div_ceil(85);
    resize(&fixture.runtime, fixture.model, window, 4_096).await;
    seed(&fixture.project_vault(), &query);

    let workspace = fixture.workspace.workspace_id;
    fixture.session = create_session(&fixture.runtime, workspace, PermissionMode::ReadOnly).await;
    let run = fixture.start(&query).await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("loopback requests");
    assert_eq!(requests.len(), before + 1);
    let tight = requests[before].clone();
    assert!(!asks_compaction(&tight));
    (tight, pristine)
}

pub(super) fn long_body(topic: &str) -> String {
    format!("# {topic}\n{topic} {}\n", "核对留档备份和每笔金额。".repeat(40))
}

pub(super) fn write_notes(vault: &aura_memory::Vault, notes: &[(&str, String)]) {
    let writes = notes
        .iter()
        .map(|(path, body)| MemoryWrite {
            path: path.parse().expect("fixture note path"),
            note: MemoryDocument {
                metadata: MemoryMetadata::new(MemoryScope::Project, "rules".into()),
                body: body.clone(),
            },
            expected_hash: None,
        })
        .collect::<Vec<_>>();
    vault
        .write(&writes, &WriteActor { kind: "user".into(), ..Default::default() })
        .expect("write association candidates");
}

fn related(vault: &aura_memory::Vault, query: &str) -> Vec<aura_memory::MemorySearchHit> {
    let request = aura_memory::MemorySearch {
        query: query.into(),
        limit: Some(aura_memory::recall::ASSOCIATION_MAX_CANDIDATES as u32),
        ..Default::default()
    };
    vault.search_related(&request).expect("literal retrieval").hits
}

fn assert_unchanged_outside_association(tight: &Value, pristine: &Value) {
    assert_eq!(tight["max_tokens"], pristine["max_tokens"]);
    assert_eq!(tight["tools"], pristine["tools"]);
    assert_eq!(stable_instructions(tight).as_bytes(), stable_instructions(pristine).as_bytes());
    let user_messages = |request: &Value| {
        request["messages"]
            .as_array()
            .expect("messages")
            .iter()
            .filter(|message| {
                message["role"] == "user"
                    && !message["content"]
                        .as_str()
                        .is_some_and(|text| text.contains("<Current-Task-State>"))
            })
            .cloned()
            .collect::<Vec<_>>()
    };
    assert_eq!(user_messages(tight), user_messages(pristine));
}

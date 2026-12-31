use super::*;
use crate::agent_application::tests::waiting::l10_19_compaction::resize;
use aura_persistence_v2::context::compaction;

async fn second_model(runtime: &crate::RuntimeState, first: ModelProfileId) -> ModelProfileId {
    let call = crate::r03_tests::success;
    let config = call(runtime, "models.settings.get_snapshot", json!({})).await;
    let created = call(
        runtime,
        "models.profile.create_manual",
        json!({"expected_revision":config["models_revision"],"input":{
            "endpoint_id":config["registry"]["models"][first.to_string()]["endpoint_id"],
            "provider_model_name":"fixture-next","display_name":"Next",
            "notes":null,"context_window_tokens":540000
        }}),
    )
    .await;
    let id = serde_json::from_value(created["value"]["id"].clone()).expect("second profile");
    resize(runtime, id, 540_000, 64_000).await;
    id
}

#[tokio::test]
async fn live_activity_is_visible_on_the_step_but_does_not_poison_a_shared_summary() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::CompactOnPrefix).await;
    let (runtime, session, first) = before_the_third(&host, &provider, 64_000).await;
    let crate::StartupMode::Ready(services) = &runtime.startup_mode else { panic!("ready") };
    let mut row = aura_agent_execution::agent_activity::tests_support::synthetic_record();
    let workspace = with_store(&runtime, |db| {
        aura_persistence_v2::workspace::session(db, session)
            .expect("metadata")
            .expect("session")
            .workspace_id
    });
    row.owner.session_id = create_session(&runtime, workspace, PermissionMode::ReadOnly).await;
    row.owner.workspace_id = workspace;
    row.runtime_instance_id = services.activity_runtime_instance_id;
    row.owner.runtime_instance_id = row.runtime_instance_id;
    row.resources[0].relation = aura_activity_domain::ActivityResourceRelation::UnknownWriteSet;
    let marker = "other-task-private-filename";
    row.resources[0].display_name = marker.into();
    let (id, generation) = (row.id, row.generation);
    assert!(services.activity_index.publish(row).was_recorded());
    let third = start(&runtime, session, first, "AURA-L1019-THIRD: answer at length").await;
    waiting::wait(&runtime, &third, completed).await;
    let _ = services.activity_index.end(id, generation);
    resize(&runtime, first, 540_000, 64_000).await;
    let next = second_model(&runtime, first).await;
    let current = start(&runtime, session, next, "Keep going after switch").await;
    waiting::wait(&runtime, &current, completed).await;
    let requests = provider.requests.lock().expect("wire");
    assert!(requests.iter().any(|r| !asks_compaction(r) && r.to_string().contains(marker)));
    let compact = requests.iter().find(|r| asks_compaction(r)).expect("one compaction");
    let last = requests.last().expect("resumed");
    assert_eq!(last["model"], "fixture-next");
    assert!(last.to_string().contains("The prior response is summarized here"));
    assert!(!compact.to_string().contains(marker));
    assert!(!last.to_string().contains(marker));
    assert!(!last.to_string().contains(&"a detail kept ".repeat(100)));
}

#[tokio::test]
async fn expired_legacy_activity_keeps_recent_groups_without_expanding_the_old_raw_prefix() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::CompactOnPrefix).await;
    let (runtime, session, first) = waiting::prepare(&host, &provider).await;
    resize(&runtime, first, 540_000, 64_000).await;
    // The fixture counts bytes on both routes. Replaying all the raw messages would
    // overflow 540k, even though the most recent projection comfortably fits.
    for i in 0..5 {
        let message = format!("EARLY-{i} {}", "a detail kept ".repeat(8_000));
        let run = start(&runtime, session, first, &message).await;
        waiting::wait(&runtime, &run, completed).await;
    }
    let last = start(&runtime, session, first, "MOST-RECENT-FACT").await;
    waiting::wait(&runtime, &last, completed).await;
    let before = provider.requests.lock().expect("wire").len();
    let prior = super::super::l10_15_compaction::compactions(&runtime, session);
    assert!(prior > 0);
    with_store(&runtime, |db| {
        let expired = compaction::BackgroundSource::PrivateActivity {
            data_class: aura_security_contract::NetworkDataClass::PersonalData,
            hash: aura_domain_common::ContentHash::sha256(b"expired-activity"),
        };
        let changed = db.execute(
            "UPDATE context_compactions SET payload=json_set(payload,'$.background_sources',json(?1))
             WHERE session_id=?2 AND state='completed'",
            [serde_json::to_string(&[expired]).expect("checkpoint"), session.to_string()],
        ).expect("legacy checkpoints");
        assert_eq!(changed, prior);
    });
    let next = second_model(&runtime, first).await;
    count_by_bytes(next);
    let switched = start(&runtime, session, next, "Keep going after switch").await;
    waiting::wait(&runtime, &switched, completed).await;
    let requests = provider.requests.lock().expect("wire");
    let request = requests.last().expect("resumed");
    assert_eq!(request["model"], "fixture-next");
    let sent = request.to_string();
    assert!(sent.contains("MOST-RECENT-FACT") && sent.contains("Keep going after switch"));
    assert!(sent.contains("history.read") && sent.contains("checkpoint is unavailable"));
    assert!(!sent.contains("The prior response is summarized here"));
    assert!(!sent.contains("EARLY-0 "), "unexpected raw history expansion");
    assert_eq!(requests.len(), before + 1, "no new summary should be requested");
    assert_eq!(requests.iter().filter(|r| asks_compaction(r)).count(), prior);
}

#[tokio::test]
async fn switching_to_a_much_smaller_model_summarizes_a_bounded_suffix_and_keeps_recent_turns() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::CompactOnPrefix).await;
    let (runtime, session, first) = waiting::prepare(&host, &provider).await;
    count_by_character_class(first);
    resize(&runtime, first, 540_000, 64_000).await;
    for i in 1..=8 {
        let text = format!("SOURCE-{i} {}", "0123456789".repeat(8800));
        let run = start(&runtime, session, first, &text).await;
        waiting::wait(&runtime, &run, completed).await;
    }
    let last = start(&runtime, session, first, "KEEP-THE-RECENT-FACT").await;
    waiting::wait(&runtime, &last, completed).await;
    let next = second_model(&runtime, first).await;
    resize(&runtime, next, 96_000, 16_000).await;
    let switched = start(&runtime, session, next, "ANSWER-ON-SMALL").await;
    let outcome = waiting::wait(&runtime, &switched, |v| {
        v.turn.state.terminal()
            || matches!(v.run.state, AgentRunState::AwaitingContextRemediation { .. })
    })
    .await;
    assert!(completed(&outcome), "small model did not resume: {:?}", outcome.run.state);
    let requests = provider.requests.lock().expect("wire");
    let summaries = requests.iter().filter(|r| asks_compaction(r)).collect::<Vec<_>>();
    assert_eq!(summaries.len(), 1);
    assert_eq!(summaries[0]["model"], "fixture-next");
    let sent = requests.last().expect("resumed").to_string();
    assert!(!sent.contains("SOURCE-1 "));
    assert!(sent.contains("KEEP-THE-RECENT-FACT") && sent.contains("ANSWER-ON-SMALL"));
    assert!(
        sent.contains("The prior response is summarized here") && sent.contains("history.read")
    );
}

#[tokio::test]
async fn switching_image_support_preserves_text_and_reprojects_the_image_on_return() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Plain).await;
    let (runtime, session, first) = waiting::prepare(&host, &provider).await;
    let next = second_model(&runtime, first).await;
    for (id, enabled) in [(first, true), (next, false)] {
        let call = crate::r03_tests::success;
        let config = call(&runtime, "models.settings.get_snapshot", json!({})).await;
        call(&runtime, "models.profile.update", json!({
            "expected_revision":config["models_revision"],"model_profile_id":id,
            "display_name":"Fixture","notes":null,"enabled":true,
            "request_defaults":{"max_output_tokens":4096,"temperature":null,"top_p":null,
                "chat_output_token_field":null,"chat_instruction_role":null,"image_input":enabled},
            "historical_snapshot_max_tokens":1024
        })).await;
    }
    let image = "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==";
    let started: AgentRunProjection = serde_json::from_value(crate::r03_tests::success(
        &runtime, "agent.start", json!({
            "session_id":session,"model_profile_id":first,"text":"IMAGE-TEXT-FACT",
            "mode":"normal","goal_budget":null,
            "attachments":[{"kind":"image","media_type":"image/png","name":"demo.png","data_base64":image}]
        })
    ).await).expect("start with picture");
    let run = AgentRunRequest { session_id: session, agent_run_id: started.run.agent_run_id };
    waiting::wait(&runtime, &run, completed).await;
    for model in [next, next, first] {
        let run = start(&runtime, session, model, "Continue from the same message").await;
        waiting::wait(&runtime, &run, completed).await;
    }
    let requests = provider.requests.lock().expect("wire");
    assert_eq!(requests.len(), 4);
    for (request, attached) in requests.iter().zip([true, false, false, true]) {
        let sent = request.to_string();
        assert!(sent.contains("IMAGE-TEXT-FACT"));
        assert_eq!(sent.contains(image), attached);
        assert_eq!(sent.contains("This model cannot receive images"), !attached);
    }
}

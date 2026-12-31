//! The provider is unavailable for summaries over several successive tool steps.
//! The first ordinary request after a local fallback also needs a transient retry.
use super::l10_15_compaction::{compactions, start};
use super::l10_19_compaction::{
    PARKED_WITHIN, all_steps, asks_compaction, cleared, last_two_steps, resize,
};
use super::*;

#[tokio::test]
async fn context_pressure_retries_keep_one_projection_and_one_notice() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::SummaryOutage).await;
    let (runtime, session, model) = waiting::prepare(&host, &provider).await;
    let root = host.root.path().join("waiting-workspace");
    for i in 0..15 {
        let lines = match i {
            0..=8 => 970,
            14 => 585,
            _ => 52,
        };
        let text = format!("evidence-{i:02} {} end-{i:02}", "detail ".repeat(lines));
        std::fs::write(root.join(format!("read-{i}.txt")), text).expect("fixture");
    }
    let run = start(&runtime, session, model, "Read the files in order.").await;
    tokio::time::timeout(PARKED_WITHIN, provider.parked.notified()).await.expect("nine reads");
    let (_, tenth) = last_two_steps(&runtime, session).await;
    // Several small, individually affordable results cross the growth reserve,
    // followed by a real overflow. A single oversized arrival is covered separately.
    let usable = tenth + 32_000 + 4_600;
    let window = (usable * 100).div_ceil(95).max(usable + 4_096);
    resize(&runtime, model, window, 64_000).await;
    provider.release_window.notify_one();
    waiting::wait(&runtime, &run, |v| v.turn.state.terminal()).await;
    let steps = all_steps(&runtime, session).await;
    let requests = provider.requests.lock().expect("requests").clone();
    let normal: Vec<_> = requests.iter().filter(|r| !asks_compaction(r)).collect();
    let notices: Vec<_> = steps.iter().filter_map(|s| s.context_cleared.as_ref()).collect();
    let recovered: Vec<_> = normal.iter().filter(|r| !cleared(r).is_empty()).collect();
    let summaries = compactions(&runtime, session);
    println!(
        "summary requests={summaries}, normal={}, locally reduced={}, notices={}, cleared={:?}, estimates={:?}",
        normal.len(),
        recovered.len(),
        notices.len(),
        normal.iter().map(|r| cleared(r).len()).collect::<Vec<_>>(),
        steps
            .iter()
            .filter_map(|s| s.context_usage.as_ref().map(|u| u.used_input_tokens))
            .collect::<Vec<_>>()
    );
    assert_eq!(normal.len(), 17, "fifteen reads, one transient retry and an answer");
    assert_eq!(summaries, 2, "one early attempt and one last attempt at the hard line");
    assert_eq!(steps.iter().filter(|step| step.context_compacted.is_some()).count(), 0);
    assert_eq!(notices.len(), 1, "only the successful fallback is part of the history");
    let first = recovered[0];
    let second = recovered[1];
    assert_eq!(cleared(first), cleared(second), "same continuation, stable references");
    assert_eq!(notices[0].cleared_tool_results as usize, cleared(second).len());
    assert!(notices[0].input_tokens_after < notices[0].input_tokens_before);
    assert!(cleared(first).len() < 9, "leave a cacheable prefix");
    let tool_rows = |request: &Value| -> Vec<Value> {
        request["messages"]
            .as_array()
            .expect("chat")
            .iter()
            .filter(|m| m["role"] == "tool")
            .cloned()
            .collect()
    };
    assert_eq!(tool_rows(first), tool_rows(second));
    assert_eq!(first["tools"], second["tools"]);
    let first_text = cleared(first);
    let tool_call_id = first_text[0]
        .split_once("tool_call_id ")
        .expect("read reference")
        .1
        .split_once('.')
        .expect("tool id")
        .0
        .parse()
        .expect("call");
    let old_index =
        tool_rows(first).iter().position(|m| m["content"] == first_text[0]).expect("old result");
    let crate::StartupMode::Ready(services) = &runtime.startup_mode else { panic!("Core ready") };
    let mut store = services.broker.lock().expect("V2 store");
    let length = aura_persistence_v2::context::read::tool_result_byte_length(
        store.database.connection(),
        session,
        tool_call_id,
    )
    .expect("source still belongs to the session");
    let page = store
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::context::read::tool_result(
                tx,
                session,
                run.agent_run_id,
                &aura_context_domain::AgentContextReadToolResultInput {
                    tool_call_id,
                    include_input: false,
                    offset_bytes: Some(length - 1024),
                    max_bytes: Some(1024),
                    cursor: None,
                },
                UtcTimestamp::now(),
            )
        })
        .expect("original body is still readable");
    assert!(page.value.result.contains(&format!("end-{old_index:02}")));
    assert!(page.value.result.len() <= 1024 && page.next_cursor.is_none());
    drop(store);
    let evidence = tool_rows(normal.last().expect("answer"));
    assert_eq!(evidence.len(), 15, "tools ran once even on retry");
    assert!(evidence[0]["content"].as_str().expect("old").contains("evidence-00"));
    assert!(
        evidence[14]["content"].as_str().expect("latest").contains("end-14"),
        "the model needs the new result in full when the history itself is at the limit"
    );
}

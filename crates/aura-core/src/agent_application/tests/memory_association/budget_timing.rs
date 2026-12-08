use super::{
    budget::{long_body, write_notes},
    *,
};
use crate::agent_application::tests::{
    session_setup::count_by_bytes,
    waiting::l10_19_compaction::{asks_compaction, resize, used},
};
use std::time::Duration;

#[tokio::test]
#[ignore = "measures isolated context preparation near the input limit"]
async fn measure_tight_association_step_preparation() {
    const SAMPLES: usize = 20;
    let provider = Provider::plain_for_requests(SAMPLES + 1).await;
    let mut fixture =
        MemoryFixture::new(&provider.url, "tight-pine-benchmark", PermissionMode::ReadOnly).await;
    count_by_bytes(fixture.model);
    fixture.include_fixed_tool("memory.read").await;
    let topic = "Cypress archive inspection";
    let query = format!("{topic}. {}", "Retain this input as written. ".repeat(500));
    let run = fixture.start(&query).await;
    fixture.completed(run).await;
    let baseline = used(&fixture.runtime, fixture.session, 0).await;
    let usable = baseline + 4_096 + 3_500;
    let window = (usable * 100).div_ceil(95).max(usable + 4_096);
    resize(&fixture.runtime, fixture.model, window, 4_096).await;

    let rows = (0..12)
        .map(|i| {
            (format!("rules/cypress-{i:02}.md"), format!("{}\nArchive entry {i}", long_body(topic)))
        })
        .collect::<Vec<_>>();
    let notes = rows.iter().map(|(path, body)| (path.as_str(), body.clone())).collect::<Vec<_>>();
    let vault = fixture.project_vault();
    write_notes(&vault, &notes);
    let ranked = vault
        .search_related(&aura_memory::MemorySearch {
            query: topic.to_owned(),
            limit: Some(12),
            ..Default::default()
        })
        .expect("recall deadline fixture");
    assert_eq!(ranked.hits.len(), 12);

    let mut samples = Vec::new();
    for _ in 0..SAMPLES {
        fixture.session = create_session(
            &fixture.runtime,
            fixture.workspace.workspace_id,
            PermissionMode::ReadOnly,
        )
        .await;
        let elapsed = fixture.app.measure_next_preparation(fixture.session);
        let run = fixture.start(&query).await;
        fixture.completed(run).await;
        let duration = tokio::time::timeout(Duration::from_secs(5), elapsed)
            .await
            .expect("prepared before model call")
            .expect("captured preparation");
        samples.push(duration);
        {
            let requests = provider.requests.lock().expect("test model requests");
            let request = requests.last().expect("current request");
            assert!(!asks_compaction(request));
            assert!(recalled_notes(request).is_empty());
            assert_eq!(requests.len(), samples.len() + 1);
        }
    }
    samples.sort_unstable();
    println!(
        "tight_preparation proposals=12 samples=20 p50_ms={:.2} p95_ms={:.2}",
        samples[9].as_secs_f64() * 1_000.0,
        samples[18].as_secs_f64() * 1_000.0
    );
}

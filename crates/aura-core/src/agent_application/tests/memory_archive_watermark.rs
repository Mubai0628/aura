use super::{l05_maintenance, *};
use std::time::Duration;

#[tokio::test]
async fn native_archive_creates_no_maintenance_job_or_model_request() {
    let (fixture, script) = l05_maintenance::prepare().await;
    let run = fixture.start("Finish the fixture's project work.").await;
    fixture.completed(run).await;
    let archived = crate::r03_tests::success(
        &fixture.runtime,
        "session.archive",
        json!({"session_id":fixture.session}),
    )
    .await;
    assert_eq!(archived["state"], "archived");
    assert!(
        fixture
            .project_vault()
            .maintenance_runs(fixture.app.execution.runtime)
            .expect("maintenance records")
            .is_empty()
    );
    assert!(
        tokio::time::timeout(Duration::from_millis(250), script.retired_request()).await.is_err()
    );
    assert_eq!(script.requests.lock().expect("loopback requests").len(), 2);
    assert!(!fixture.workspace.root.join(".memories/events/recent.md").exists());
}

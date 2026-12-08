use super::{
    memory_fixture::{MemoryFixture, recalled_notes},
    *,
};
use aura_memory::MemorySearch;
use rusqlite::{Connection, Error, ErrorCode};
use std::time::Duration;

#[tokio::test]
async fn a_locked_vault_read_recovers_on_the_same_user_input() {
    let provider = Provider::scenario(provider_fixture::Scenario::SearchThenText).await;
    let fixture = MemoryFixture::new(&provider.url, "recall-retry", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_project_a();
    std::fs::write(
        fixture.workspace.root.join("search-fixture.txt"),
        "unique_fs_search_agent_token\n",
    )
    .expect("scripted tool has a real search result");

    let vault = fixture.project_vault();
    let query = MemorySearch { query: "题名规范".into(), ..Default::default() };
    let wanted = vault.search_related(&query).expect("initial recall").hits.remove(0);
    assert_eq!(wanted.path, "rules/report-b.md");
    let revision = vault.source_revision();
    let cache = fixture.cache_path(&vault);
    let lock = Connection::open(&cache).expect("fixture Vault lock connection");
    lock.execute_batch("BEGIN EXCLUSIVE").expect("take the cache's real exclusive lock");
    let probe = Connection::open(&cache).expect("independent lock probe");
    probe.busy_timeout(Duration::ZERO).expect("report contention immediately");
    let error = probe.query_row("SELECT count(*) FROM memory_entries", [], |r| r.get::<_, u32>(0));
    assert!(
        matches!(error, Err(Error::SqliteFailure(code, _)) if code.code == ErrorCode::DatabaseBusy)
    );
    drop(probe);

    let started = std::time::Instant::now();
    let run = fixture.start("题名规范").await;
    tokio::time::timeout(Duration::from_secs(30), provider.parked.notified())
        .await
        .expect("first compiled request with the Vault still locked");
    let first_request_elapsed = started.elapsed();
    println!("first request with the Vault cache locked: {first_request_elapsed:?}");
    {
        let requests = provider.requests.lock().expect("scripted requests");
        assert_eq!(requests.len(), 1);
        assert!(recalled_notes(&requests[0]).iter().all(|note| note["path"] != wanted.path));
    }
    lock.execute_batch("ROLLBACK").expect("release lock without changing the cache");
    drop(lock);
    let failure = projected_failure(&fixture).await;
    assert_eq!(failure["code"], "memory.recall_busy");
    assert!(serde_json::from_value::<UtcTimestamp>(failure["at"].clone()).is_ok());
    assert_eq!(vault.source_revision(), revision);
    assert!(
        vault
            .search(&query)
            .expect("recovered Vault")
            .hits
            .iter()
            .any(|hit| hit.hash == wanted.hash)
    );
    assert_eq!(projected_failure(&fixture).await, failure, "tool search cannot clear recall");
    provider.release_window.notify_one();
    fixture.completed(run).await;
    assert!(projected_failure(&fixture).await.is_null());

    let user_events: u32 = {
        let db = fixture.app.execution.journal.lock().expect("fixture journal");
        db.database
            .connection()
            .query_row("SELECT count(*) FROM events WHERE kind='agent.user_message'", [], |r| {
                r.get(0)
            })
            .expect("durable user input count")
    };
    assert_eq!(user_events, 1, "a new input would bypass the original recall cache key");
    let requests = provider.requests.lock().expect("scripted requests");
    assert!(requests.len() > 1, "the same turn sent a new request after recovery");
    let recovered = requests[1..].iter().flat_map(recalled_notes).collect::<Vec<_>>();
    assert!(
        recovered.iter().any(|note| note["path"] == wanted.path && note["version"] == wanted.hash),
        "recovery under the same user input and Vault revision lost {}; recalled {recovered:?}",
        wanted.path
    );
    assert!(
        first_request_elapsed <= Duration::from_secs(2),
        "the first request took {first_request_elapsed:?} with the Vault locked"
    );
}

async fn projected_failure(fixture: &MemoryFixture) -> Value {
    let status = crate::r03_tests::success(
        &fixture.runtime,
        "memory.vaults.get",
        json!({"workspace_id":fixture.workspace.workspace_id}),
    )
    .await;
    let vaults = status["vaults"].as_array().expect("Vault snapshots");
    assert!(
        vaults
            .iter()
            .filter(|vault| vault["scope"] == "global")
            .all(|vault| vault["last_recall_failure"].is_null())
    );
    vaults.iter().find(|vault| vault["scope"] == "project").expect("project Vault")
        ["last_recall_failure"]
        .clone()
}

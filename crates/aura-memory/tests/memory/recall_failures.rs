use aura_memory::{
    MemorySearch,
    recall::{RecallFailureKind, search},
};
use aura_persistence_core::Connection;
use std::{
    fs,
    time::{Duration, Instant},
};

use crate::support::baseline::{CURRENT_REPORT, REPORT_QUERY, Sample};

#[test]
fn a_locked_cache_fails_the_recall_within_its_short_wait() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let cache = Connection::open(&sample.project_a.cache).expect("temporary cache");
    let request = MemorySearch { query: REPORT_QUERY.into(), ..Default::default() };
    cache.execute_batch("BEGIN EXCLUSIVE").expect("take the foreign writer lock");
    let started = Instant::now();
    let locked = search(&[&vault], &request, &[], None);
    let waited = started.elapsed();
    cache.execute_batch("ROLLBACK").expect("unlock");
    println!("a locked recall waited {waited:?}");
    assert_eq!(locked.failures[0].kind, RecallFailureKind::Busy);
    // The recall read gives up on a lock after about 180 ms; the margin covers a loaded host.
    assert!(waited <= Duration::from_millis(400), "a locked recall waited {waited:?}");
}

#[test]
fn recall_distinguishes_an_empty_result_from_a_lock_and_each_unready_state() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let cache = Connection::open(&sample.project_a.cache).expect("temporary cache");
    let request = MemorySearch { query: "港口天气".into(), ..Default::default() };
    let empty = search(&[&vault], &request, &[], None);
    assert!(empty.hits.is_empty() && !empty.incomplete && empty.failures.is_empty());

    cache.execute_batch("BEGIN EXCLUSIVE").expect("take the foreign writer lock");
    let locked = search(&[&vault], &request, &[], empty.cached());
    cache.execute_batch("ROLLBACK").expect("unlock");
    assert!(locked.incomplete && locked.hits.is_empty());
    assert_eq!(locked.failures[0].kind, RecallFailureKind::Busy);
    assert_eq!(locked.failures[0].vault_id.as_deref(), Some(vault.identity()));

    for (state, expected) in [
        ("rebuilding", RecallFailureKind::Rebuilding),
        ("watcher_error:index stale", RecallFailureKind::IndexNotReady),
    ] {
        cache.execute("UPDATE memory_vaults SET state=?1", [state]).expect("fixture state");
        let incomplete = search(&[&vault], &request, &[], None);
        assert!(incomplete.incomplete && incomplete.hits.is_empty());
        assert_eq!(incomplete.failures[0].kind, expected);
    }
    cache.execute("UPDATE memory_vaults SET state='ready'", []).expect("fixture ready");
    let recovered = search(&[&vault], &request, &[], None);
    assert!(recovered.hits.is_empty() && !recovered.incomplete && recovered.failures.is_empty());
}

#[test]
fn tool_search_checks_an_unready_index_against_current_markdown() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let request = MemorySearch { query: REPORT_QUERY.into(), ..Default::default() };
    assert!(
        vault
            .search(&request)
            .expect("indexed rule")
            .hits
            .iter()
            .any(|hit| hit.path == CURRENT_REPORT)
    );
    let path = sample.project_a.root.join(CURRENT_REPORT);
    fs::remove_file(path).expect("external deletion");
    let cache = Connection::open(&sample.project_a.cache).expect("temporary cache");
    cache
        .execute("UPDATE memory_vaults SET state='watcher_error:index stale'", [])
        .expect("fixture state");
    let checked = vault.search(&request).expect("tool search from stale index");
    assert!(checked.incomplete);
    assert!(checked.hits.iter().all(|hit| hit.path != CURRENT_REPORT));
}

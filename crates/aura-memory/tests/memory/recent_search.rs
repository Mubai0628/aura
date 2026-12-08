use aura_memory::MemorySearch;
use aura_persistence_core::Connection;

use crate::support::baseline::{REPORT_QUERY, Sample};

#[test]
fn tool_search_does_not_require_relation_objects() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let cache = Connection::open(&sample.project_a.cache).expect("disposable cache");
    cache.execute("DROP TABLE memory_links", []).expect("remove optional lookup table");
    let result = vault
        .search(&MemorySearch { query: REPORT_QUERY.into(), ..Default::default() })
        .expect("tool search");
    assert!(!result.hits.is_empty());
}

#[test]
fn list_recent_does_not_join_the_full_text_table() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let cache = Connection::open(&sample.project_a.cache).expect("disposable cache");
    cache.execute("DROP TABLE memory_fts", []).expect("remove optional lookup table");
    let result = vault.recent(Some(2)).expect("recent notes with excerpts");
    assert_eq!(result.hits.len(), 2);
    assert!(result.hits.iter().all(|hit| !hit.excerpt.is_empty()));
    assert!(result.hits[0].metadata.updated_at >= result.hits[1].metadata.updated_at);
}

use aura_memory::{MemorySearch, MemorySearchResult, Vault, recall::search};
use std::fs;

use crate::support::baseline::{CURRENT_REPORT, REPORT_QUERY, Sample};

fn recall(vault: &Vault) -> MemorySearchResult {
    vault
        .search_related(&MemorySearch { query: REPORT_QUERY.into(), ..Default::default() })
        .expect("Vault recall")
}

fn indexed_hash(vault: &Vault) -> String {
    recall(vault)
        .hits
        .into_iter()
        .find(|hit| hit.path == CURRENT_REPORT)
        .expect("current report is indexed before the external change")
        .hash
}

#[test]
fn recall_cannot_return_an_older_revision_after_external_edit() {
    let sample = Sample::new();
    // Open directly so an external edit can be observed before a watcher processes it.
    let vault = sample.project_a.open();
    let indexed = indexed_hash(&vault);
    let path = sample.project_a.root.join(CURRENT_REPORT);
    let original = fs::read_to_string(&path).expect("original Markdown");
    let edited = original.replace("月份 · 项目名", "月份 / 项目名");
    assert_ne!(original, edited);
    fs::write(path, &edited).expect("external edit");
    let current = blake3::hash(edited.as_bytes()).to_hex().to_string();
    assert_ne!(current, indexed);

    let recalled = recall(&vault);
    let hit = recalled
        .hits
        .iter()
        .find(|hit| hit.path == CURRENT_REPORT)
        .expect("the edited note still matches the original query");
    assert_eq!(hit.hash, current, "automatic recall returned a stale version of {}", hit.path);
    assert!(hit.excerpt.contains("月份 / 项目名"), "{:?}", hit.excerpt);
    assert_eq!(recall(&vault).hits[0].hash, current);
}

#[test]
fn recall_does_not_resurrect_an_externally_forgotten_note() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let _indexed = indexed_hash(&vault);
    let path = sample.project_a.root.join(CURRENT_REPORT);
    let original = fs::read_to_string(&path).expect("original Markdown");
    let edited = original.replace("status: \"active\"", "status: \"forgotten\"");
    assert_ne!(original, edited);
    fs::write(path, edited).expect("external forget");

    assert!(
        recall(&vault).hits.iter().all(|hit| hit.path != CURRENT_REPORT),
        "automatic recall still exposes the forgotten note"
    );
}

#[test]
fn recall_does_not_resurrect_an_externally_deleted_note() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let _indexed = indexed_hash(&vault);
    fs::remove_file(sample.project_a.root.join(CURRENT_REPORT)).expect("external delete");

    assert!(
        recall(&vault).hits.iter().all(|hit| hit.path != CURRENT_REPORT),
        "automatic recall still exposes the deleted note"
    );
}

#[test]
fn a_cache_hit_checks_the_file_before_returning_its_quote() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let request = MemorySearch { query: REPORT_QUERY.into(), limit: Some(3), ..Default::default() };
    let cached = search(&[&vault], &request, &[], None);
    let old = cached.hits.iter().find(|hit| hit.note.path == CURRENT_REPORT).expect("cached rule");
    let path = sample.project_a.root.join(CURRENT_REPORT);
    let edited =
        fs::read_to_string(&path).expect("Markdown").replace("月份 · 项目名", "月份 / 项目名");
    fs::write(path, &edited).expect("edit outside the watcher");
    let result = search(&[&vault], &request, &[], cached.cached());
    let latest =
        result.hits.iter().find(|hit| hit.note.path == CURRENT_REPORT).expect("current rule");
    assert_ne!(latest.note.hash, old.note.hash);
    assert_eq!(latest.note.hash, blake3::hash(edited.as_bytes()).to_hex().as_str());
    assert!(latest.note.excerpt.contains("月份 / 项目名"));
}

/// A tool search of a ready Vault quotes the index without reading the file, so reindexing an
/// edited note must leave no full-text row of its earlier text.
#[test]
fn a_tool_search_after_an_external_edit_finds_only_the_new_text() {
    let sample = Sample::new();
    let path = sample.project_a.root.join(CURRENT_REPORT);
    let original = fs::read_to_string(&path).expect("original Markdown");
    let tool = |vault: &Vault, query: &str| {
        vault
            .search(&MemorySearch { query: query.into(), ..Default::default() })
            .expect("tool search")
    };
    fs::write(&path, format!("{original}\nzebraquill\n")).expect("first external edit");
    let vault = sample.project_a.open();
    assert!(tool(&vault, "zebraquill").hits.iter().any(|hit| hit.path == CURRENT_REPORT));
    drop(vault);

    let edited = format!("{original}\nyakmarrow\n");
    fs::write(&path, &edited).expect("second external edit");
    let vault = sample.project_a.open();
    let old = tool(&vault, "zebraquill");
    assert!(old.hits.is_empty(), "the earlier text is still found: {:?}", old.hits);
    let new = tool(&vault, "yakmarrow");
    let hit =
        new.hits.iter().find(|hit| hit.path == CURRENT_REPORT).expect("the new text is found");
    assert_eq!(hit.hash, blake3::hash(edited.as_bytes()).to_hex().to_string());
    assert!(hit.excerpt.contains("yakmarrow"), "{:?}", hit.excerpt);
}

#[test]
fn ready_tool_search_reads_the_current_document_before_returning_its_excerpt() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let request = MemorySearch { query: REPORT_QUERY.into(), ..Default::default() };
    assert!(
        vault
            .search(&request)
            .expect("indexed result")
            .hits
            .iter()
            .any(|hit| hit.path == CURRENT_REPORT)
    );
    let path = sample.project_a.root.join(CURRENT_REPORT);
    let text = fs::read_to_string(&path).expect("original");
    let changed = text.replace("月份 · 项目名", "月份 / 项目名");
    assert_ne!(text, changed);
    fs::write(&path, &changed).expect("external update before reconciliation");
    let result = vault.search(&request).expect("ready search");
    let hit = result.hits.iter().find(|hit| hit.path == CURRENT_REPORT).expect("still matches");
    assert_eq!(hit.hash, blake3::hash(changed.as_bytes()).to_hex().as_str());
    assert!(hit.excerpt.contains("月份 / 项目名"));
}

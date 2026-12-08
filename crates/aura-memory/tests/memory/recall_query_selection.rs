use aura_domain_common::UtcTimestamp;
use aura_memory::{MemorySearch, MemoryStatus};
use aura_persistence_v2::{memory::MemoryIndex, retrieval::QueryTerms};

use crate::support::{
    Fixture, actor,
    baseline::{CURRENT_REPORT, Sample},
};

#[test]
fn a_unique_number_after_common_words_leads_search_and_maintenance() {
    let fixture = Fixture::project();
    let mut writes = (0..24)
        .map(|number| {
            let mut write = fixture.write(
                &format!("ledger-{number:05}.md"),
                &format!(
                    "# Vault Ledger 台账 {number:05}\nVault ledger 台账 review entry {number:05}."
                ),
            );
            write.note.metadata.importance = 5;
            write
        })
        .collect::<Vec<_>>();
    writes[7].note.metadata.importance = 1;
    fixture.vault.write(&writes, &actor()).expect("numbered records");

    let query = "Vault ledger 台账 00007";
    let search = MemorySearch { query: query.into(), limit: Some(3), ..Default::default() };
    for result in [fixture.vault.search(&search), fixture.vault.search_related(&search)] {
        let result = result.expect("ranked result");
        assert_eq!(result.hits.first().map(|hit| hit.path.as_str()), Some("ledger-00007.md"));
    }
    let candidates = fixture.vault.maintenance_candidates(query).expect("same query selection");
    assert_eq!(candidates[0].path, "ledger-00007.md");
}

#[test]
fn an_old_rule_leads_fresh_experiments_on_the_same_topic() {
    let fixture = Fixture::project();
    let old = UtcTimestamp::from_value(UtcTimestamp::now().value() - time::Duration::days(400));
    let mut rule = fixture.write("rules/naming.md", "# Archive naming\nPut the date first.");
    rule.note.metadata.category = "rules".into();
    rule.note.metadata.created_at = old;
    rule.note.metadata.updated_at = old;
    rule.note.metadata.importance = 4;
    let mut writes = vec![rule];
    for variation in ["alpha", "bravo", "delta"] {
        let mut experiment = fixture.write(
            &format!("experience/{variation}.md"),
            &format!("# Archive naming\nWe tried {variation}."),
        );
        experiment.note.metadata.category = "experience".into();
        experiment.note.metadata.importance = 3;
        writes.push(experiment);
    }
    fixture.vault.write(&writes, &actor()).expect("rule and experiments");
    let search = MemorySearch { query: "Archive naming".into(), ..Default::default() };
    let result = fixture.vault.search_related(&search).expect("related evidence");
    assert_eq!(result.hits.first().map(|hit| hit.path.as_str()), Some("rules/naming.md"));
}

#[test]
fn instruction_prefix_keeps_the_current_title_evidence() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let steps = (0..32).map(|i| format!("hop{i:02}")).collect::<Vec<_>>().join(" ");
    let query = format!("Validate {steps} before using 题名规范");
    assert!(query.chars().count() <= 320);
    let search = MemorySearch { query, limit: Some(3), ..Default::default() };
    let result = vault.search_related(&search).expect("current title evidence");
    assert!(result.hits.iter().any(|hit| hit.path == CURRENT_REPORT));
}

#[test]
fn unmatched_words_do_not_return_recent_notes() {
    let fixture = Fixture::project();
    let current = fixture.write("recent.md", "# Published layout\nKeep the headings.");
    let mut retired = fixture.write("retired.md", "# Obsolete sapphire\nOld terms for audits.");
    retired.note.metadata.status = MemoryStatus::Superseded;
    fixture.vault.write(&[current, retired], &actor()).expect("fixture notes");

    for query in ["zzqasmx", "sapphire"] {
        let search = MemorySearch { query: query.into(), ..Default::default() };
        assert!(fixture.vault.search(&search).expect("tool search").hits.is_empty());
        assert!(fixture.vault.search_related(&search).expect("automatic search").hits.is_empty());
        assert!(
            fixture.vault.maintenance_candidates(query).expect("related candidates").is_empty()
        );
    }
    let history =
        MemorySearch { query: "sapphire".into(), include_inactive: true, ..Default::default() };
    assert_eq!(
        fixture.vault.search(&history).expect("explicit history").hits[0].path,
        "retired.md"
    );
    assert_eq!(
        fixture.vault.search(&Default::default()).expect("query omitted").hits[0].path,
        "recent.md"
    );
    assert_eq!(fixture.vault.recent(Some(1)).expect("explicit recents").hits[0].path, "recent.md");
}

#[test]
fn a_synonym_group_counts_each_eligible_note_once_at_the_common_threshold() {
    let fixture = Fixture::project();
    let mut writes = (0..20)
        .map(|number| {
            let text = match number {
                0 => "# Almanac\nAsterism 指南和手册",
                1..=14 => "# Almanac\n指南和手册",
                _ => "# Almanac\n普通文字",
            };
            fixture.write(&format!("example-{number:02}.md"), text)
        })
        .collect::<Vec<_>>();
    let mut retired = fixture.write("retired.md", "# Retired\n单独的手册");
    retired.note.metadata.status = MemoryStatus::Archived;
    writes.push(retired);
    let versions = fixture.vault.write(&writes, &actor()).expect("corpus with one archived note");
    let index = MemoryIndex::open_reader(&fixture.temp.path().join("cache/memory.db"))
        .expect("reader for the fixture Vault");
    let query = MemorySearch { query: "指南 Asterism".into(), ..Default::default() };
    let selected = || index.select_query_terms(&query, true).expect("production selector").fts();
    let first = selected();
    assert!(first.contains("_指南") && first.contains("_手册") && first.contains("asterism"));

    let extra = &mut writes[15];
    extra.note.body = "# Almanac\n另一份手册".into();
    extra.expected_hash = Some(versions[15].clone());
    fixture.vault.write(std::slice::from_ref(extra), &actor()).expect("16th eligible note");
    assert_eq!(selected(), QueryTerms::new("Asterism").fts());
}

#[test]
fn equally_common_words_fall_back_to_the_longest_then_earliest() {
    let fixture = Fixture::project();
    let writes = (0..20)
        .map(|number| {
            fixture.write(
                &format!("entry-{number:02}.md"),
                &format!("# Ledger review\nKeep the ledger review before the handoff. {number}"),
            )
        })
        .collect::<Vec<_>>();
    fixture.vault.write(&writes, &actor()).expect("common vocabulary");
    let index = MemoryIndex::open_reader(&fixture.temp.path().join("cache/memory.db"))
        .expect("reader for the fixture Vault");
    for (query, expected) in [("be review ledger", "review"), ("be ledger review", "ledger")] {
        let request = MemorySearch { query: query.into(), ..Default::default() };
        let selected = index.select_query_terms(&request, false).expect("common terms");
        assert_eq!(selected.fts(), QueryTerms::new(expected).fts(), "{query}");
    }
}

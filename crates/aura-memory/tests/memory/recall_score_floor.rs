use aura_memory::MemorySearch;

use crate::support::{Fixture, actor};

#[test]
fn automatic_recall_keeps_the_topic_and_drops_a_weak_instruction_match_in_a_small_vault() {
    let fixture = Fixture::project();
    let topic = "Quarterly Cobalt report naming convention";
    let writes = [
        fixture.write("rules/cobalt-title.md", &format!("# {topic}\nUse a date and title.")),
        fixture.write("rules/cleanup.md", "# Cleanup checklist\nRemove the temporary file."),
    ];
    fixture.vault.write(&writes, &actor()).expect("two active notes");
    let request = MemorySearch {
        query: format!("{topic}. Save a file."),
        limit: Some(3),
        ..Default::default()
    };
    let tool = fixture.vault.search(&request).expect("tool search");
    assert_eq!(tool.hits.len(), 2, "the instruction term is a valid lexical match");
    assert_eq!(tool.hits[0].path, "rules/cobalt-title.md");
    assert_eq!(tool.hits[1].path, "rules/cleanup.md");
    let maintained = fixture.vault.maintenance_candidates(&request.query).expect("maintenance");
    assert!(maintained.iter().any(|candidate| candidate.path == "rules/cleanup.md"));

    let recall = fixture.vault.search_related(&request).expect("automatic recall");
    let paths = recall.hits.iter().map(|note| note.path.as_str()).collect::<Vec<_>>();
    assert_eq!(paths, ["rules/cobalt-title.md"], "weak directive matches do not fill recall");
}

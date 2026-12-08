use aura_memory::{MemorySearch, recall::search};
use std::fs;

use crate::support::baseline::{CURRENT_REPORT, REPORT_QUERY, Sample};

#[test]
fn cached_recall_cannot_resurrect_any_inactive_state() {
    for status in ["forgotten", "archived", "superseded"] {
        let sample = Sample::new();
        let vault = sample.project_a.open();
        let query = MemorySearch { query: REPORT_QUERY.into(), ..Default::default() };
        let initial = search(&[&vault], &query, &[], None);
        assert!(initial.hits.iter().any(|hit| hit.note.path == CURRENT_REPORT));
        let path = sample.project_a.root.join(CURRENT_REPORT);
        let edited = fs::read_to_string(&path)
            .expect("Markdown")
            .replace("status: \"active\"", &format!("status: \"{status}\""));
        fs::write(path, edited).expect("external state change");
        let result = search(&[&vault], &query, &[], initial.cached());
        assert!(
            result.hits.iter().all(|hit| hit.note.path != CURRENT_REPORT),
            "{status}: {result:?}"
        );
        let tool = vault.search(&query).expect("search after recall refreshed the index");
        assert!(tool.hits.iter().all(|hit| hit.path != CURRENT_REPORT), "{status}: {tool:?}");
    }
}

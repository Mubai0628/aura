use aura_memory::MemorySearch;
use serde_json::Value;
use std::{fs, path::Path};

use crate::support::{baseline::Sample, sample_files::SAMPLE_ROOT};

#[test]
fn fixed_samples_are_searchable_in_their_own_vaults() {
    let sample = Sample::new();
    let project_a = sample.project_a.open();
    let project_b = sample.project_b.open();
    let global = sample.global.open();
    let cases = fs::read_to_string(Path::new(SAMPLE_ROOT).join("cases.json")).expect("fixture");
    let cases: Value = serde_json::from_str(&cases).expect("sample cases");
    let mut evidence = 0;
    let mut zero_recall = 0;
    for case in cases["recall"].as_array().expect("recall cases") {
        let name = case["vault"].as_str().expect("Vault name");
        let vault = match name {
            "project-a" => &project_a,
            "project-b" => &project_b,
            "global" => &global,
            _ => panic!("unknown sample Vault {name}"),
        };
        let query = case["query"].as_str().expect("query");
        let result = vault
            .search_related(&MemorySearch {
                query: query.into(),
                limit: Some(3),
                ..Default::default()
            })
            .expect("fixed sample search");
        let paths = result.hits.iter().map(|hit| hit.path.as_str()).collect::<Vec<_>>();
        println!("vault={name} query={query:?} paths={paths:?}");
        assert!(!result.incomplete);
        assert!(result.hits.iter().all(|hit| hit.scope == vault.scope().scope()));
        assert!(paths.iter().all(|path| !matches!(
            *path,
            "rules/report-a.md" | "rules/report-draft.md" | "facts/handoff.md" | "facts/sunset.md"
        )));
        let hashes =
            result.hits.iter().map(|hit| &hit.hash).collect::<std::collections::BTreeSet<_>>();
        assert_eq!(hashes.len(), result.hits.len());
        if let Some(expected) = case["evidence"].as_str() {
            assert!(paths.contains(&expected), "{name}: {query:?} returned {paths:?}");
            evidence += 1;
        } else {
            assert!(paths.is_empty(), "{name}: {query:?} returned {paths:?}");
            zero_recall += 1;
        }
    }
    println!(
        "evidence_recall_at_3={evidence}/{evidence} wrong_old_facts=0 cross_scope=0 zero_recall={zero_recall}/{zero_recall} duplicate_hashes=0"
    );
}

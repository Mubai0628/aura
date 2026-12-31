use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemorySearch, MemoryWrite, WriteActor,
    recall::search,
};
use std::fs;

use crate::support::baseline::Sample;

#[test]
fn aliases_expand_within_the_supplied_vaults_and_preserve_notes() {
    let sample = Sample::new();
    let project = sample.project_a.open();
    let _other = sample.project_b.open();
    let _global = sample.global.open();
    let source = sample.project_a.root.join("rules/release-index.md");
    let alternative = sample.project_a.root.join("rules/release-manifest.md");
    let snapshot = || {
        [fs::read(&source).expect("alias source"), fs::read(&alternative).expect("alias target")]
    };
    let before = snapshot();
    let request =
        MemorySearch { query: "交付清单".into(), limit: Some(3), ..Default::default() };
    let history_aliases = ["写作偏好".into()];
    let found = search(&[&project], &request, &history_aliases, None);
    let paths = found.hits.iter().map(|hit| hit.note.path.as_str()).collect::<Vec<_>>();
    assert!(paths.contains(&"rules/release-index.md"));
    assert!(paths.contains(&"rules/release-manifest.md"));
    assert!(found.hits.iter().all(|hit| hit.note.scope == MemoryScope::Project
        && hit.vault_id == project.identity()));
    let cached = search(&[&project], &request, &history_aliases, found.cached());
    assert_eq!(cached.hits.len(), found.hits.len());
    assert_eq!(snapshot(), before);
}

#[test]
fn a_shared_verb_cannot_expand_an_unrelated_alias_during_automatic_recall() {
    let sample = Sample::new();
    let project = sample.project_a.open();
    for (query, needed, unrelated) in [
        (
            "继续月报交付，按当前题名规范写文件，并引用更正出处。项目名为青杉，月份为 2026 年 11 月。",
            "rules/report-b.md",
            true,
        ),
        ("查查交付清单中需要列出的信息", "rules/release-manifest.md", false),
        ("Release Manifest", "rules/release-index.md", false),
    ] {
        let request = MemorySearch { query: query.into(), limit: Some(12), ..Default::default() };
        let found = search(&[&project], &request, &[], None);
        let paths = found.hits.iter().map(|hit| hit.note.path.as_str()).collect::<Vec<_>>();
        assert!(paths.contains(&needed), "{query} {paths:?}");
        if unrelated {
            assert!(!paths.contains(&"rules/release-manifest.md"), "{query} {paths:?}");
        }
    }
}

#[test]
fn exact_body_duplicates_collapse_and_conflicts_with_distinct_values_survive() {
    let sample = Sample::new();
    let project = sample.project_a.open();
    for (query, expected) in [("Offline build", 1), ("Audit export", 2), ("Upload limit", 2)] {
        let request = MemorySearch { query: query.into(), limit: Some(3), ..Default::default() };
        let found = search(&[&project], &request, &[], None);
        assert_eq!(found.hits.len(), expected, "{query}: {found:?}");
    }
}

#[test]
fn project_and_global_candidates_share_one_relevance_order_with_no_vault_quota() {
    let sample = Sample::new();
    let project = sample.project_a.open();
    let global = sample.global.open();
    let query = "Larkspur exchange";
    for (vault, scope, priority) in
        [(&project, MemoryScope::Project, 1), (&global, MemoryScope::Global, 5)]
    {
        let writes = (0..6)
            .map(|n| {
                let mut metadata = MemoryMetadata::new(scope, "rules".into());
                metadata.importance = priority;
                metadata.confidence = if priority == 5 { 1.0 } else { 0.5 };
                MemoryWrite {
                    path: format!("rules/larkspur-{priority}-{n}.md")
                        .parse()
                        .expect("fixture path"),
                    note: MemoryDocument {
                        metadata,
                        body: format!("# {query}\n{query} procedure {priority} variant {n}.\n"),
                    },
                    expected_hash: None,
                }
            })
            .collect::<Vec<_>>();
        vault
            .write(&writes, &WriteActor { kind: "user".into(), ..Default::default() })
            .expect("fixture notes");
    }
    let request = MemorySearch { query: query.into(), limit: Some(7), ..Default::default() };
    let found = search(&[&project, &global], &request, &[], None);
    assert!(found.failures.is_empty() && !found.incomplete);
    let expected =
        [MemoryScope::Global; 6].into_iter().chain([MemoryScope::Project]).collect::<Vec<_>>();
    assert_eq!(found.hits.iter().map(|hit| hit.note.scope).collect::<Vec<_>>(), expected);
    let opposite = search(&[&global, &project], &request, &[], None);
    assert_eq!(
        found.hits.iter().map(|hit| &hit.note.path).collect::<Vec<_>>(),
        opposite.hits.iter().map(|hit| &hit.note.path).collect::<Vec<_>>()
    );
}

//! Cases the first comparison lacked: a term found in one note only, among notes that share the
//! other query words but carry higher weights, and an old long-term rule among fresh notes that
//! only try out the same topic. The second test also chooses query words by how many notes
//! contain them.
use super::{
    Metrics,
    candidates::{self, EvalVault, Scoring},
    cases::{self, Case, Synthetic},
    current_hits, identities, observe,
};
use crate::support::{actor, baseline::Sample};
use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemorySearch, MemoryWrite};
use aura_persistence_v2::retrieval::QueryTerms;
use std::path::Path;

fn add_probe_notes(synthetic: &Synthetic, now: UtcTimestamp) {
    let mut writes = vec![];
    let mut note =
        |path: String, category: &str, body: String, age: i64, importance, confidence| {
            let at = UtcTimestamp::from_value(now.value() - time::Duration::days(age));
            let mut metadata = MemoryMetadata::new(MemoryScope::Project, category.into());
            metadata.created_at = at;
            metadata.updated_at = at;
            (metadata.importance, metadata.confidence) = (importance, confidence);
            writes.push(MemoryWrite {
                path: WorkspacePath::parse(path).expect("probe path"),
                note: MemoryDocument { metadata, body },
                expected_hash: None,
            });
        };
    note(
        "rules/archive-naming.md".into(),
        "rules",
        "# Archive naming rule\nName each archive bundle with the delivery date first, then the project code.\n".into(),
        400,
        3,
        0.9,
    );
    note(
        "conventions/weekly-naming.md".into(),
        "conventions",
        "# 周报命名规范\n周报文件名以日期开头，后接项目代号。\n".into(),
        300,
        3,
        0.9,
    );
    for label in ["staging", "training", "trial"] {
        note(
            format!("experience/archive-{label}.md"),
            "experience",
            format!(
                "# Archive naming {label}\nTried several archive bundle names during the {label} rehearsal; nothing was decided.\n"
            ),
            3,
            3,
            0.8,
        );
        note(
            format!("experience/weekly-{label}.md"),
            "experience",
            format!("# 周报命名 {label}\n{label} 演练里试过几种周报命名，没有定下来。\n"),
            3,
            3,
            0.8,
        );
    }
    synthetic.vault.write(&writes, &actor()).expect("probe notes");
}

fn probe_cases() -> Vec<Case> {
    // Every hundredth note from the seventh on: none of them is archived, forgotten or superseded.
    let mut cases = (0..10)
        .map(|k| 100 * k + 7)
        .map(|n| Case {
            name: "rare_term",
            vault: 4,
            query: format!("Vault ledger 台账 {n:05}"),
            expected: vec![format!("ledger-{n:05}.md")],
            reason: "编号只在这一条笔记里，其余笔记只共有高频词",
        })
        .collect::<Vec<_>>();
    cases.push(Case {
        name: "old_rule_en",
        vault: 4,
        query: "Archive naming rule".into(),
        expected: vec!["rules/archive-naming.md".into()],
        reason: "长期规则较旧，近期经验只是同题尝试",
    });
    cases.push(Case {
        name: "old_rule_zh",
        vault: 4,
        query: "周报命名规范".into(),
        expected: vec!["conventions/weekly-naming.md".into()],
        reason: "长期约定较旧，近期经验没有定论",
    });
    cases
}

fn top(
    ev: &EvalVault<'_>,
    query: &str,
    terms: &QueryTerms,
    scoring: Scoring,
    floor: f64,
    now: UtcTimestamp,
) -> Vec<super::Hit> {
    if terms.is_empty() {
        return Vec::new();
    }
    let direct = ev.rank(terms, 64, scoring, now);
    let expanded = ev.with_aliases(
        query,
        terms,
        &direct,
        scoring,
        candidates::AliasPlacement::Positioned(floor),
        now,
    );
    observe(ev, candidates::unique_top(expanded.into_iter().map(|c| c.row)))
}

fn selected(ev: &EvalVault<'_>, query: &str) -> QueryTerms {
    let request = MemorySearch { query: query.into(), ..Default::default() };
    ev.index.select_query_terms(&request, true).expect("production word selection")
}

#[test]
fn compare_scoring_on_rare_terms_and_old_rules() {
    let now = UtcTimestamp::now();
    let synthetic = Synthetic::new(now);
    add_probe_notes(&synthetic, now);
    let ev = EvalVault::new(&synthetic.vault, &synthetic.cache);
    let mut metrics = Metrics::default();
    for case in &probe_cases() {
        let live = current_hits(&ev, &case.query);
        assert_eq!(
            live.first().map(|hit| hit.path.as_str()),
            Some(case.expected[0].as_str()),
            "{} first evidence",
            case.query
        );
        metrics.case("production/probes", case, &ev, &live);
    }
    metrics.report("production/probes");
}

#[test]
fn compare_scoring_with_words_chosen_by_how_many_notes_contain_them() {
    let now = UtcTimestamp::now();
    let sample = Sample::new();
    let repaired_sample = Sample::new();
    let project_a = sample.project_a.open();
    let project_b = sample.project_b.open();
    let global = sample.global.open();
    let repaired = repaired_sample.project_a.open();
    let preview = repaired.preview_repair(&actor()).expect("legacy preview");
    repaired.apply_repair(&preview.preview_token, &actor()).expect("approve repair");
    let synthetic = Synthetic::new(now);
    add_probe_notes(&synthetic, now);
    let caches: [&Path; 5] = [
        &sample.project_a.cache,
        &sample.project_b.cache,
        &sample.global.cache,
        &repaired_sample.project_a.cache,
        &synthetic.cache,
    ];
    let vaults = [
        EvalVault::new(&project_a, caches[0]),
        EvalVault::new(&project_b, caches[1]),
        EvalVault::new(&global, caches[2]),
        EvalVault::new(&repaired, caches[3]),
        EvalVault::new(&synthetic.vault, caches[4]),
    ];
    let variants = [
        ("A0/all-words", Scoring::A0, false),
        ("R1/all-words", Scoring::R1(0.25), false),
        ("A0/selected-words", Scoring::A0, true),
        ("R1/selected-words/no-floor", Scoring::R1(0.25), true),
    ];
    let mut metrics = (0..variants.len()).map(|_| Metrics::default()).collect::<Vec<_>>();
    let floors = [0.1, 0.2, 0.3, 0.5];
    let mut floor_metrics: [Metrics; 4] = std::array::from_fn(|_| Metrics::default());
    let mut mismatches: [Vec<String>; 4] = std::array::from_fn(|_| Vec::new());
    let mut production = Metrics::default();
    let mut all = cases::cases();
    all.extend(probe_cases());
    for case in &all {
        let ev = &vaults[case.vault];
        let chosen = selected(ev, &case.query);
        let all_words = QueryTerms::new(&case.query).with_synonyms();
        println!("eval_words case={} fts={:?}", case.name, chosen.fts());
        for (slot, (name, scoring, select)) in variants.iter().enumerate() {
            let terms = if *select { &chosen } else { &all_words };
            let found = top(ev, &case.query, terms, *scoring, 0.0, now);
            metrics[slot].case(name, case, ev, &found);
        }
        let live = current_hits(ev, &case.query);
        if case.name == "corrected_title" {
            assert_eq!(
                live.iter().map(|hit| &hit.path).collect::<Vec<_>>(),
                case.expected.iter().collect::<Vec<_>>(),
                "a report delivery does not name the release checklist or its alias"
            );
        }
        production.case("production/R1/selected-words", case, ev, &live);
        for (slot, &r) in floors.iter().enumerate() {
            let found = top(ev, &case.query, &chosen, Scoring::R1(0.25), r, now);
            floor_metrics[slot].case(&format!("R1/floor/{r:.1}"), case, ev, &found);
            if identities(&found) != identities(&live) {
                mismatches[slot].push(case.query.clone());
            }
        }
    }
    for ((name, _, _), score) in variants.iter().zip(&metrics) {
        score.report(name);
    }
    for (&r, score) in floors.iter().zip(&floor_metrics) {
        score.report(&format!("R1/floor/{r:.1}"));
    }
    production.report("production/R1/selected-words");
    assert_eq!((production.zero_ok, production.zero_total), (4, 4));
    assert_eq!(production.required, 31);
    assert!(production.evidence >= 30, "production evidence: {}/31", production.evidence);
    let unfiltered = metrics.last().expect("unfiltered R1 metrics");
    let selected = floor_metrics
        .iter()
        .rposition(|score| {
            score.required == 31
                && score.evidence >= 30
                && (score.zero_ok, score.zero_total) == (4, 4)
                && score.interference < unfiltered.interference
        })
        .expect("a floor preserves evidence and lowers interference");
    println!("eval_selected_floor={:.1}", floors[selected]);
    assert!(mismatches[selected].is_empty(), "production differs: {:?}", mismatches[selected]);
}

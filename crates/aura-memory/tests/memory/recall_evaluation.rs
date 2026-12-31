mod association;
mod candidates;
mod cases;
mod local_runtime;
mod probes;
mod shadow_edges;

use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_memory::{MemorySearch, MemoryStatus, MemoryWrite, Vault, recall};
use aura_persistence_v2::{
    memory::{RankedCandidate, body_hash},
    retrieval::QueryTerms,
};
use serde_json::json;
use std::collections::BTreeSet;

use self::{
    candidates::{AliasPlacement, EvalVault, Scoring},
    cases::{ALIAS_TARGET, CONFIRMED, Case, STALE_NO_CONFIRMATION, Synthetic},
    shadow_edges::Shadow,
};
use crate::support::{Fixture, actor, baseline::Sample};

const VAULT_NAMES: &[&str] = &["project-a", "project-b", "global", "repaired", "synthetic"];
const TOP_K: u32 = 3;
const VARIANTS: &[(&str, Scoring, AliasPlacement)] = &[
    ("A0/position", Scoring::A0, AliasPlacement::Positioned(0.0)),
    ("A0/alpha0.35", Scoring::A0, AliasPlacement::Scaled(0.35)),
    ("A0/alpha0.70", Scoring::A0, AliasPlacement::Scaled(0.70)),
    ("R1(mu0.10)/position", Scoring::R1(0.10), AliasPlacement::Positioned(0.0)),
    ("R1(mu0.10)/alpha0.35", Scoring::R1(0.10), AliasPlacement::Scaled(0.35)),
    ("R1(mu0.10)/alpha0.70", Scoring::R1(0.10), AliasPlacement::Scaled(0.70)),
    ("R1(mu0.25)/position", Scoring::R1(0.25), AliasPlacement::Positioned(0.0)),
    ("R1(mu0.25)/alpha0.35", Scoring::R1(0.25), AliasPlacement::Scaled(0.35)),
    ("R1(mu0.25)/alpha0.70", Scoring::R1(0.25), AliasPlacement::Scaled(0.70)),
];
const GRAPH_VARIANT: &str = "A0/position/H1";

struct Hit {
    vault: String,
    path: String,
    hash: String,
    body: String,
    inactive: bool,
    scope_mismatch: bool,
}

#[derive(Default)]
struct Metrics {
    evidence: usize,
    required: usize,
    wrong_old: usize,
    outside: usize,
    zero_ok: usize,
    zero_total: usize,
    duplicates: usize,
    interference: usize,
    returned: usize,
}

impl Metrics {
    fn record(&mut self, expected: &[(&str, &str)], allowed: &[&str], found: &[Hit]) -> usize {
        let identity = |hit: &Hit, (vault, path): (&str, &str)| {
            !hit.inactive && !hit.scope_mismatch && hit.vault == vault && hit.path == path
        };
        let hits =
            expected.iter().filter(|&&key| found.iter().any(|hit| identity(hit, key))).count();
        self.evidence += hits;
        self.required += expected.len();
        self.zero_ok += usize::from(expected.is_empty() && found.is_empty());
        self.zero_total += usize::from(expected.is_empty());
        self.wrong_old += found.iter().filter(|hit| hit.inactive).count();
        self.outside += found
            .iter()
            .filter(|hit| hit.scope_mismatch || !allowed.contains(&hit.vault.as_str()))
            .count();
        self.interference +=
            found.iter().filter(|hit| !expected.iter().any(|&key| identity(hit, key))).count();
        self.returned += found.len();
        let mut hashes = BTreeSet::new();
        let mut bodies = BTreeSet::new();
        for hit in found {
            let repeat = !hashes.insert(&hit.hash) | !bodies.insert(&hit.body);
            self.duplicates += usize::from(repeat);
        }
        hits
    }

    fn case(&mut self, variant: &str, case: &Case, ev: &EvalVault<'_>, found: &[Hit]) {
        let vault = ev.vault.identity();
        let expected = case.expected.iter().map(|path| (vault, path.as_str())).collect::<Vec<_>>();
        let hits = self.record(&expected, &[vault], found);
        let paths = found.iter().map(|hit| hit.path.as_str()).collect::<Vec<_>>();
        println!(
            "eval_case {}",
            json!({
                "variant":variant, "case":case.name, "vault":VAULT_NAMES[case.vault],
                "query":case.query, "expected":case.expected, "reason":case.reason, "top":paths,
                "evidence":hits
            })
        );
    }

    fn report(&self, variant: &str) {
        println!(
            "eval_metrics {}",
            json!({
                "variant":variant, "evidence":self.evidence, "required":self.required,
                "wrong_old":self.wrong_old, "cross_scope":self.outside,
                "zero_ok":self.zero_ok, "zero_total":self.zero_total,
                "duplicates":self.duplicates, "interference":self.interference, "returned":self.returned,
            })
        );
        assert_eq!(self.wrong_old, 0, "{variant} resurfaced an inactive or stale revision");
        assert_eq!(self.outside, 0, "{variant} returned a hit from another Vault");
        assert_eq!(self.duplicates, 0, "{variant} returned duplicate content");
    }
}

#[test]
fn compare_scoring_aliases_and_shadow_edges_on_the_same_evidence() {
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
    let vaults = [
        EvalVault::new(&project_a, &sample.project_a.cache),
        EvalVault::new(&project_b, &sample.project_b.cache),
        EvalVault::new(&global, &sample.global.cache),
        EvalVault::new(&repaired, &repaired_sample.project_a.cache),
        EvalVault::new(&synthetic.vault, &synthetic.cache),
    ];
    let graphs = vaults
        .iter()
        .enumerate()
        .map(|(index, ev)| {
            let mut graph = Shadow::default();
            let paths = if index == 4 { synthetic.seed_paths.clone() } else { ev.live_paths() };
            for path in &paths {
                graph.record_write(ev, path);
            }
            println!(
                "shadow_seed vault={} writes={} edges={}",
                VAULT_NAMES[index],
                paths.len(),
                graph.count()
            );
            graph
        })
        .collect::<Vec<_>>();
    assert!(graphs.iter().any(|graph| graph.count() > 0));

    let mut metrics = (0..VARIANTS.len()).map(|_| Metrics::default()).collect::<Vec<_>>();
    let mut shadow_metrics = Metrics::default();
    for case in cases::cases() {
        let ev = &vaults[case.vault];
        let terms = QueryTerms::new(&case.query).with_synonyms();
        for ((name, scoring, aliases), score) in VARIANTS.iter().zip(&mut metrics) {
            let direct = ev.rank(&terms, 64, *scoring, now);
            let candidates = ev.with_aliases(&case.query, &terms, &direct, *scoring, *aliases, now);
            let top =
                candidates::unique_top(candidates.iter().map(|candidate| candidate.row.clone()));
            let projected = observe(ev, top);
            if *name == VARIANTS[0].0 {
                if case.name == "alias_only" {
                    assert!(!direct.iter().any(|c| c.row.path == "rules/release-manifest.md"));
                }
                if case.name == "alias_with_distractors" {
                    assert!(!direct.iter().any(|c| c.row.path == ALIAS_TARGET));
                }
                score.case(name, &case, ev, &projected);
                let expanded = graphs[case.vault].extend(ev, &direct, &candidates);
                let shadows = observe(ev, candidates::unique_top(expanded));
                shadow_metrics.case(GRAPH_VARIANT, &case, ev, &shadows);
            } else {
                score.case(name, &case, ev, &projected);
            }
        }
    }
    for ((name, _, _), score) in VARIANTS.iter().zip(&metrics) {
        score.report(name);
    }
    shadow_metrics.report(GRAPH_VARIANT);

    assert_freshness(&vaults[0], "题名规范", "rules/report-b.md", now, 1.0);
    assert_freshness(&vaults[3], "旧校对备忘", "experience/partial.md", now, 0.75);
    assert_freshness(&vaults[4], "Nightwatch readiness checklist", CONFIRMED, now, 1.0);
    assert_freshness(&vaults[4], "Nightwatch readiness checklist", STALE_NO_CONFIRMATION, now, 0.5);
}

#[test]
fn shadow_edges_drop_when_either_endpoint_is_written_again() {
    for target in ["rules/a.md", "rules/b.md"] {
        let fixture = Fixture::project();
        fixture.vault.write(&[
            fixture.write("rules/a.md", "# Restore checklist\nVerify the replica index and snapshot timestamp before restoring the archive.\nRecord the revision.\n"),
            fixture.write("rules/b.md", "# Restore checklist\nVerify the replica index and snapshot timestamp before restoring the archive.\nRecord the digest.\n"),
        ], &actor()).expect("linked fixtures");
        let ev = EvalVault::new(&fixture.vault, &fixture.temp.path().join("cache/memory.db"));
        let terms = QueryTerms::new("Restore checklist");
        let source = ev
            .index
            .ranked_candidates(&Default::default(), &terms, 32)
            .expect("bounded lookup")
            .into_iter()
            .find(|row| row.path == "rules/a.md")
            .expect("source");
        let mut shadow = Shadow::default();
        shadow.record_write(&ev, &source.path);
        assert!(shadow.targets(&ev, &source).iter().any(|row| row.path == "rules/b.md"));

        let old = ev.read(target);
        let mut note = old.note;
        note.body.push_str("\nThis version was edited.");
        fixture
            .vault
            .write(&[MemoryWrite { path: old.path, note, expected_hash: Some(old.hash) }], &actor())
            .expect("write either endpoint");
        assert!(!shadow.targets(&ev, &source).iter().any(|row| row.path == "rules/b.md"));
    }
}

fn assert_freshness(ev: &EvalVault<'_>, query: &str, path: &str, now: UtcTimestamp, expected: f64) {
    let terms = QueryTerms::new(query).with_synonyms();
    let found = ev.rank(&terms, 64, Scoring::R1(0.25), now);
    let note =
        found.iter().find(|candidate| candidate.row.path == path).expect("freshness fixture");
    assert!((note.freshness(now) - expected).abs() < 1e-12, "{path}");
    let score = note.r1_score(0.25, expected);
    // A confirmation stamped when a fixture was written ages slightly before scoring.
    assert!((note.row.score - score).abs() <= score * 1e-5, "{path}: {score} expected");
    println!("eval_freshness path={path} factor={expected}");
}

fn current_hits(ev: &EvalVault<'_>, query: &str) -> Vec<Hit> {
    literal_hits(&[ev.vault], &[ev.vault], query)
}

fn literal_hits(allowed: &[&Vault], corpus: &[&Vault], query: &str) -> Vec<Hit> {
    let result = recall::search(
        allowed,
        &MemorySearch { query: query.into(), limit: Some(TOP_K), ..Default::default() },
        &[],
        None,
    );
    observe_literal(result, corpus, query)
}

fn observe_literal(result: recall::RecallResult, corpus: &[&Vault], query: &str) -> Vec<Hit> {
    assert!(result.failures.is_empty() && !result.incomplete, "{query:?}: {result:?}");
    result
        .hits
        .into_iter()
        .map(|hit| {
            let vault = corpus.iter().find(|vault| vault.identity() == hit.vault_id);
            let actual = vault.and_then(|vault| {
                let path = WorkspacePath::parse(&hit.note.path).ok()?;
                vault.read_path(&path).ok()
            });
            let inactive = is_inactive(hit.note.metadata.status)
                || (vault.is_some()
                    && actual.as_ref().is_none_or(|actual| {
                        actual.hash != hit.note.hash || is_inactive(actual.note.metadata.status)
                    }));
            Hit {
                vault: hit.vault_id,
                path: hit.note.path,
                hash: hit.note.hash,
                body: body_hash(actual.as_ref().map_or(&hit.note.excerpt, |note| &note.note.body)),
                inactive,
                scope_mismatch: vault.is_some_and(|vault| vault.scope().scope() != hit.note.scope),
            }
        })
        .collect()
}

fn observe(ev: &EvalVault<'_>, candidates: Vec<RankedCandidate>) -> Vec<Hit> {
    candidates
        .into_iter()
        .map(|row| Hit {
            inactive: !ev.current(&row.path, &row.hash),
            scope_mismatch: false,
            vault: ev.vault.identity().into(),
            path: row.path,
            hash: row.hash,
            body: row.body_hash,
        })
        .collect()
}

fn identities(hits: &[Hit]) -> Vec<(&str, &str, &str)> {
    hits.iter().map(|hit| (hit.vault.as_str(), hit.path.as_str(), hit.hash.as_str())).collect()
}

fn is_inactive(status: MemoryStatus) -> bool {
    !matches!(status, MemoryStatus::Active | MemoryStatus::Conflicted)
}

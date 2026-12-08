mod fixture_vectors;

use super::{Hit, Metrics, TOP_K, is_inactive, observe_literal};
use crate::support::{baseline::Sample, sample_files::SAMPLE_ROOT};
use aura_domain_common::WorkspacePath;
use aura_memory::{
    MemorySearch, Vault,
    recall::{
        self, ASSOCIATION_MAX_CANDIDATES, association_note_fragments, association_query,
        association_token_budget,
    },
};
use serde::{Deserialize, Serialize};
use serde_json::json;
use std::{fs, path::Path};

#[derive(Clone, Copy, Deserialize, Serialize)]
#[serde(rename_all = "kebab-case")]
enum VaultName {
    ProjectA,
    ProjectB,
    Global,
}

impl VaultName {
    fn get<'a>(self, vaults: &[&'a Vault; 3]) -> &'a Vault {
        match self {
            Self::ProjectA => vaults[0],
            Self::ProjectB => vaults[1],
            Self::Global => vaults[2],
        }
    }
}

#[derive(Deserialize, Serialize)]
struct Evidence {
    vault: VaultName,
    path: String,
}

#[derive(Deserialize, Serialize)]
struct PreviousTurn {
    user: String,
    edited_file: String,
}

#[derive(Deserialize)]
struct AssociationCase {
    id: String,
    workspace: VaultName,
    query: String,
    previous_turn: Option<PreviousTurn>,
    #[serde(default)]
    unrelated: bool,
    expected: Vec<Evidence>,
    reason: String,
}

#[derive(Default)]
struct AssociationMetrics {
    recall: Metrics,
    unrelated_zero: usize,
    unrelated_total: usize,
}

impl AssociationMetrics {
    fn evaluate(
        &mut self,
        variant: &str,
        case: &AssociationCase,
        query: &str,
        hits: &[Hit],
        allowed: &[&Vault],
        vaults: &[&Vault; 3],
    ) {
        let expected = case
            .expected
            .iter()
            .map(|e| (e.vault.get(vaults).identity(), e.path.as_str()))
            .collect::<Vec<_>>();
        let allowed_ids = allowed.iter().map(|vault| vault.identity()).collect::<Vec<_>>();
        let matched = self.recall.record(&expected, &allowed_ids, hits);
        if case.unrelated {
            self.unrelated_total += 1;
            self.unrelated_zero += usize::from(hits.is_empty());
        }
        let found = hits
            .iter()
            .map(|hit| {
                let scope = [VaultName::ProjectA, VaultName::ProjectB, VaultName::Global]
                    .into_iter()
                    .find(|name| name.get(vaults).identity() == hit.vault);
                json!({
                    "vault": scope, "path": hit.path, "version": hit.hash,
                    "wrong_old": hit.inactive, "scope_mismatch": hit.scope_mismatch
                })
            })
            .collect::<Vec<_>>();
        println!(
            "association_case {}",
            json!({
                "variant": variant, "case": case.id, "workspace": case.workspace,
                "query": query, "current_input": case.query, "previous_turn": case.previous_turn, "reason": case.reason,
                "expected": case.expected, "top": found, "evidence": matched
            })
        );
    }

    fn report(&self, variant: &str, k: Option<u32>) {
        assert_eq!(self.unrelated_zero, self.unrelated_total, "{variant} recalled unrelated notes");
        assert_eq!(self.recall.wrong_old, 0, "{variant} recalled old facts");
        assert_eq!(self.recall.outside, 0, "{variant} crossed scope");
        println!(
            "association_metrics {}",
            json!({
                "variant": variant, "k": k, "budget_tokens": evaluation_allowance(),
                "evidence_recall": [self.recall.evidence, self.recall.required],
                "interference_rate": [self.recall.interference, self.recall.returned],
                "unrelated_zero_recall": [self.unrelated_zero, self.unrelated_total],
                "all_expected_empty": [self.recall.zero_ok, self.recall.zero_total],
                "wrong_old_facts": self.recall.wrong_old, "cross_scope": self.recall.outside
            })
        );
        self.recall.report(variant);
    }
}

#[test]
fn measure_association_cases_with_production_literal_recall() {
    measure_cases(false);
}

#[test]
fn measure_association_cases_with_deterministic_hybrid_recall() {
    measure_cases(true);
}

fn measure_cases(semantic: bool) {
    let source = Path::new(SAMPLE_ROOT).join("association-cases.json");
    let cases: Vec<AssociationCase> =
        serde_json::from_slice(&fs::read(source).expect("association cases"))
            .expect("annotated association cases");
    let sample = Sample::new();
    let project_a = sample.project_a.open();
    let project_b = sample.project_b.open();
    let global = sample.global.open();
    let vaults = [project_a.as_ref(), project_b.as_ref(), global.as_ref()];
    if semantic {
        let source = fixture_vectors::source();
        let engine = aura_memory::semantic::SemanticEngine::manual(
            move || Ok(Some(source.clone())),
            aura_memory::semantic::HybridProfile::default(),
        );
        for vault in [&project_a, &project_b, &global] {
            engine.attach(vault);
            engine.reconcile_now(vault).expect("synthetic vectors");
        }
    }
    let variants: &[&str] = if semantic {
        &["hybrid/deterministic/contextual"]
    } else {
        &["literal/current-input", "literal/contextual"]
    };
    let mut budget = Vec::from_iter(variants.iter().map(|_| AssociationMetrics::default()));
    let mut at_three = Vec::from_iter(variants.iter().map(|_| AssociationMetrics::default()));
    for case in &cases {
        let project = case.workspace.get(&vaults);
        assert_ne!(project.identity(), global.identity(), "each conversation has a workspace");
        assert!(!case.unrelated || case.expected.is_empty(), "{}", case.id);
        let eligible = [project, global.as_ref()];
        for evidence in &case.expected {
            let vault = evidence.vault.get(&vaults);
            assert!(eligible.iter().any(|v| v.identity() == vault.identity()), "{}", case.id);
            let path = WorkspacePath::parse(&evidence.path).expect("fixture evidence path");
            let note = vault.read_path(&path).expect("labeled evidence exists");
            assert!(!is_inactive(note.note.metadata.status), "{}", case.id);
        }
        let previous = case.previous_turn.as_ref();
        let path = previous.and_then(|turn| turn.edited_file.rsplit('/').next());
        let current = association_query(Some(&case.query), [], []);
        let contextual =
            association_query(Some(&case.query), path, previous.map(|turn| turn.user.as_str()));
        let queries: &[&str] = if semantic { &[&contextual] } else { &[&current, &contextual] };
        for (i, query) in queries.iter().enumerate() {
            let variant = variants[i];
            let hits = production_hits(&eligible, &vaults, query);
            budget[i].evaluate(variant, case, query, &hits, &eligible, &vaults);
            at_three[i].evaluate(
                &format!("{variant}@3"),
                case,
                query,
                &hits[..hits.len().min(TOP_K as usize)],
                &eligible,
                &vaults,
            );
        }
    }
    for (i, variant) in variants.iter().enumerate() {
        budget[i].report(variant, None);
        at_three[i].report(&format!("{variant}@3"), Some(TOP_K));
    }
}

fn evaluation_allowance() -> u64 {
    // Roomy fixture: the previous turn is already visible. Use the production policy
    // with a fixed remainder and keep the fixture well inside its byte upper bound.
    association_token_budget(80_000)
}

fn production_hits(eligible: &[&Vault], vaults: &[&Vault], query: &str) -> Vec<Hit> {
    let result = recall::search(
        eligible,
        &MemorySearch {
            query: query.into(),
            limit: Some(ASSOCIATION_MAX_CANDIDATES as u32),
            ..Default::default()
        },
        &[],
        None,
    );
    assert!(!result.incomplete, "{query}: {:?}", result.failures);
    let fragment = json!({"related_background": {
        "original_user_messages": [],
        "memory_notes": association_note_fragments(&result.hits, &result.partners),
    }});
    assert!(
        fragment.to_string().len() as u64 <= evaluation_allowance(),
        "{query}: fixture exceeds its roomy allowance"
    );
    observe_literal(result, vaults, query)
}

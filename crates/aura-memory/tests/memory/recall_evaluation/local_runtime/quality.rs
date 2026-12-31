#[path = "quality/measurements.rs"]
mod measurements;
use super::{
    assets::{Candidate, REPO, StudyResult, requested_candidates},
    fixtures::{Corpus, Location, Probe, Topic, fixture},
};
use crate::recall_evaluation::{Metrics, observe_literal};
use aura_memory::{
    MemorySearch, Vault,
    recall::{
        self, ASSOCIATION_MAX_CANDIDATES, DeliveryFocus, association_note_fragments,
        association_query, association_token_budget,
    },
    semantic::{HybridProfile, SegmentAggregation, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, EmbeddingSpace,
};
#[cfg(feature = "test-fixtures")]
pub(super) use measurements::compare_layers;
use serde::Deserialize;
use serde_json::json;
use std::{
    collections::BTreeMap,
    fs,
    process::Command,
    sync::{Arc, Mutex},
    thread,
    time::{Duration, Instant},
};

const LIMITS: [usize; 3] = [3, 6, ASSOCIATION_MAX_CANDIDATES];

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
struct FrozenProfile {
    candidate: String,
    candidate_catalog_sha256: String,
    retrieval: HybridProfile,
    development_sha256: String,
    holdout_sha256: String,
}

#[derive(Default)]
pub(super) struct Quality {
    ranks: [Metrics; LIMITS.len()],
    unrelated: usize,
    unrelated_zero: usize,
    by_case: BTreeMap<String, Vec<String>>,
    samples: measurements::Samples,
}

impl Quality {
    pub(super) fn observation(&self) -> serde_json::Value {
        let at = |idx: usize| {
            let m = &self.ranks[idx];
            json!({
                "evidence": [m.evidence, m.required],
                "interference": [m.interference, m.returned],
                "zero_expected": [m.zero_ok, m.zero_total],
                "wrong_old": m.wrong_old,
                "cross_scope": m.outside,
            })
        };
        json!({
            "at_3": at(0), "at_6": at(1), "production": at(2),
            "unrelated_zero": [self.unrelated_zero, self.unrelated],
        })
    }

    pub(super) fn native_qualifies(&self, baseline: &Self) -> bool {
        let after = &self.ranks[0];
        let before = &baseline.ranks[0];
        after.evidence >= before.evidence
            && after.wrong_old == 0
            && after.outside == 0
            && self.unrelated_zero == self.unrelated
            && after.interference * before.returned.max(1)
                <= before.interference * after.returned.max(1)
    }

    pub(super) fn online_rank(&self) -> (usize, usize, usize, usize) {
        let at3 = &self.ranks[0];
        (at3.evidence, at3.interference, at3.returned.max(1), self.ranks[1].evidence)
    }

    pub(super) fn research_candidate(&self, literal: &Self) -> bool {
        self.unrelated_zero >= literal.unrelated_zero
            && [0, 2].iter().all(|&slot| {
                let after = &self.ranks[slot];
                let before = &literal.ranks[slot];
                after.wrong_old == 0
                    && after.outside == 0
                    && after.zero_ok >= before.zero_ok
                    && after.evidence >= before.evidence
                    && after.interference * before.returned.max(1)
                        <= before.interference * after.returned.max(1)
            })
    }

    pub(super) fn qualifies(&self, literal: &Self) -> bool {
        if self.unrelated != self.unrelated_zero {
            return false;
        }
        [0, 2].iter().all(|&slot| {
            let after = &self.ranks[slot];
            let before = &literal.ranks[slot];
            after.wrong_old == 0
                && after.outside == 0
                && after.zero_ok == before.zero_ok
                && after.evidence > before.evidence
                && after.interference * before.returned.max(1)
                    <= before.interference * after.returned.max(1)
        })
    }
}

#[test]
#[ignore = "uses already-downloaded official local model packages and the release worker"]
fn calibrate_local_profiles_from_development_only() {
    run_development().expect("development models and split");
}

#[test]
#[ignore = "requires the committed calibration and already-downloaded local runtime files"]
fn evaluate_committed_local_profile_on_holdout() {
    run_holdout().expect("frozen holdout");
}

fn run_development() -> StudyResult<()> {
    let topics: Vec<Topic> = serde_json::from_slice(&fs::read(fixture("development.json"))?)?;
    let source = Corpus::stage(&topics)?;
    let baseline = evaluate(&source, &topics, true)?;
    print_quality("development", "literal", None, &baseline, None, true);
    print_quality(
        "development",
        "literal-current-input",
        None,
        &evaluate(&source, &topics, false)?,
        None,
        true,
    );
    let mut completed = 0;
    for id in requested_candidates() {
        match ready_candidate(&topics, &id) {
            Ok((corpus, profile, model)) => {
                println!(
                    "n4_candidate {}",
                    json!({"candidate":id,"catalog_sha256":model.catalog_sha256,"space":model.source.space().id()})
                );
                for parameters in profile_sweep() {
                    *profile.lock().expect("evaluation selection") = parameters;
                    let after = evaluate(&corpus, &topics, true)?;
                    print_quality(
                        "development",
                        &id,
                        Some(parameters),
                        &after,
                        Some(&baseline),
                        false,
                    );
                }
                completed += 1;
            }
            Err(error) => {
                println!("n4_unavailable {}", json!({"candidate":id, "error":error.to_string()}))
            }
        }
    }
    assert!(completed > 0, "at least one runtime must be usable");
    Ok(())
}

pub(super) fn profile_sweep() -> impl Iterator<Item = HybridProfile> {
    (50..=96).step_by(2).flat_map(|threshold| {
        [60, 20, 100].into_iter().flat_map(move |rrf_k| {
            [SegmentAggregation::Maximum, SegmentAggregation::MeanVector].into_iter().map(
                move |aggregation| HybridProfile {
                    minimum_cosine: threshold as f32 / 100.0,
                    rrf_k,
                    aggregation,
                },
            )
        })
    })
}

/// Compare the installed, already-frozen local profile on the independent corpus.
/// No sweep or update to the product profile is allowed on these inputs.
#[test]
#[ignore = "requires the preinstalled pinned local model and a release worker"]
fn compare_installed_local_profile_on_independent_tasks() -> StudyResult<()> {
    let frozen: FrozenProfile = serde_json::from_slice(&committed("frozen.json")?)?;
    let protocol: serde_json::Value = serde_json::from_slice(&committed("protocol-043.json")?)?;
    let bytes = committed("holdout-043.json")?;
    assert_eq!(protocol["holdout_sha256"], aura_domain_common::ContentHash::sha256(&bytes).hex);
    let topics: Vec<Topic> = serde_json::from_slice(&bytes)?;
    let literal = evaluate(&Corpus::stage(&topics)?, &topics, true)?;
    let model = Candidate::open(&frozen.candidate)?;
    assert_eq!(model.catalog_sha256, frozen.candidate_catalog_sha256);
    let (corpus, selection, _worker) = ready_candidate_with(&topics, model)?;
    *selection.lock().expect("frozen selection") = frozen.retrieval.validate()?;
    let result = evaluate(&corpus, &topics, true)?;
    print_quality("independent", "literal", None, &literal, None, true);
    print_quality(
        "independent",
        &frozen.candidate,
        Some(frozen.retrieval),
        &result,
        Some(&literal),
        true,
    );
    assert!(result.ranks.iter().all(|rank| rank.wrong_old == 0 && rank.outside == 0));
    Ok(())
}

fn run_holdout() -> StudyResult<()> {
    let config: FrozenProfile = serde_json::from_slice(&committed("frozen.json")?)?;
    let digest = |bytes: &[u8]| aura_domain_common::ContentHash::sha256(bytes).hex;
    let development = committed("development.json")?;
    assert_eq!(digest(&development), config.development_sha256);
    assert_eq!(digest(&committed("frozen-catalog.json")?), config.candidate_catalog_sha256);
    let holdout = committed("holdout.json")?;
    assert_eq!(digest(&holdout), config.holdout_sha256, "the evaluation uses the frozen dataset");
    let topics: Vec<Topic> = serde_json::from_slice(&holdout)?;
    let trial: Vec<Topic> = serde_json::from_slice(&development)?;
    assert!(topics.iter().all(|held| trial.iter().all(|dev| dev.id != held.id)));
    let source = Corpus::stage(&topics)?;
    let before = evaluate(&source, &topics, true)?;
    print_quality("holdout", "literal", None, &before, None, true);
    let model = Candidate::open(&config.candidate)?;
    assert_eq!(
        model.catalog_sha256, config.candidate_catalog_sha256,
        "the evaluated package is pinned"
    );
    let (corpus, profile, _model) = ready_candidate_with(&topics, model)?;
    *profile.lock().expect("evaluation selection") = config.retrieval.validate()?;
    let after = evaluate(&corpus, &topics, true)?;
    print_quality(
        "holdout",
        &config.candidate,
        Some(config.retrieval),
        &after,
        Some(&before),
        true,
    );
    for measurements in &after.ranks {
        assert_eq!(measurements.wrong_old, 0, "an inactive note reached the holdout");
        assert_eq!(measurements.outside, 0, "a note crossed the authorized scope");
    }
    Ok(())
}

pub(super) fn committed(name: &str) -> StudyResult<Vec<u8>> {
    let object = format!("HEAD:fixtures/memory/association-n4/{name}");
    let bytes = Command::new("git").args(["show", &object]).current_dir(REPO).output()?;
    if !bytes.status.success() {
        return Err(format!("{object} must be committed before running holdout").into());
    }
    Ok(bytes.stdout)
}

pub(super) type Selection = Arc<Mutex<HybridProfile>>;

fn ready_candidate(topics: &[Topic], id: &str) -> StudyResult<(Corpus, Selection, Candidate)> {
    ready_candidate_with(topics, Candidate::open(id)?)
}

fn ready_candidate_with(
    topics: &[Topic],
    candidate: Candidate,
) -> StudyResult<(Corpus, Selection, Candidate)> {
    candidate.warm()?;
    let source =
        Arc::new(MemoizedQueries { source: candidate.source.clone(), queries: Mutex::default() });
    let (corpus, profile) = ready_source(topics, source, candidate.package.retrieval)?;
    Ok((corpus, profile, candidate))
}

pub(super) fn ready_source(
    topics: &[Topic],
    source: Arc<dyn EmbeddingSource>,
    initial: HybridProfile,
) -> StudyResult<(Corpus, Selection)> {
    let corpus = Corpus::stage(topics)?;
    let profile = Arc::new(Mutex::new(initial));
    let current = profile.clone();
    let engine = SemanticEngine::manual_profiled(move || {
        Ok(Some((source.clone(), *current.lock().expect("evaluation selection"))))
    });
    for vault in &corpus.vaults {
        engine.attach(vault);
    }
    for (vault, count) in corpus.vaults.iter().zip(corpus.counts) {
        let start = Instant::now();
        loop {
            match engine.reconcile_now(vault) {
                Ok(()) | Err(EmbeddingError::Pending) => {}
                Err(error) => return Err(error.into()),
            }
            let state = vault.vector_coverage();
            if !state.pending && state.total == count {
                if state.withheld != 0 {
                    return Err(format!(
                        "withheld {}/{count} fixture notes: {:?}",
                        state.withheld, state.failure
                    )
                    .into());
                }
                if state.covered == count {
                    break;
                }
            }
            if start.elapsed() > Duration::from_secs(40) {
                return Err(format!("fixture did not finish backfill: {state:?}").into());
            }
            thread::sleep(Duration::from_millis(20));
        }
    }
    Ok((corpus, profile))
}

struct MemoizedQueries {
    source: Arc<dyn EmbeddingSource>,
    queries: Mutex<BTreeMap<String, EmbeddingBatch>>,
}

impl EmbeddingSource for MemoizedQueries {
    fn space(&self) -> &EmbeddingSpace {
        self.source.space()
    }

    fn prepare(&self) -> Result<(), EmbeddingError> {
        self.source.prepare()
    }

    fn ready_for_cache(&self) -> bool {
        self.source.ready_for_cache()
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let [input] = inputs else {
            return self.source.encode(inputs);
        };
        if !matches!(input.kind, EmbeddingKind::Query) {
            return self.source.encode(inputs);
        }
        let mut queries = self.queries.lock().expect("evaluation query cache");
        if let Some(result) = queries.get(input.text) {
            return Ok(result.clone());
        }
        let result = self.source.encode(inputs)?;
        queries.insert(input.text.into(), result.clone());
        Ok(result)
    }
}

pub(super) fn evaluate(
    corpus: &Corpus,
    topics: &[Topic],
    contextual: bool,
) -> StudyResult<Quality> {
    evaluate_configured(corpus, topics, contextual, false)
}

pub(super) fn evaluate_configured(
    corpus: &Corpus,
    topics: &[Topic],
    contextual: bool,
    use_native: bool,
) -> StudyResult<Quality> {
    let mut quality = Quality::default();
    for probe in topics.iter().flat_map(|topic| &topic.cases) {
        evaluate_probe(
            &mut quality,
            probe,
            corpus,
            contextual,
            use_native,
            |allowed, request, focus| recall::search_for_task(allowed, request, &[], None, focus),
        )?;
    }
    Ok(quality)
}

fn evaluate_probe(
    quality: &mut Quality,
    probe: &Probe,
    corpus: &Corpus,
    contextual: bool,
    use_native: bool,
    search: impl FnOnce(&[&Vault], &MemorySearch, DeliveryFocus) -> recall::RecallResult,
) -> StudyResult<()> {
    let views = corpus.views();
    let vaults = &views;
    let project = probe.workspace.unwrap_or(Location::ProjectA);
    assert_ne!(project, Location::Global);
    let allowed = [vaults[project.index()], vaults[2]];
    let ids = allowed.map(Vault::identity);
    let query = if contextual {
        association_query(
            Some(&probe.query),
            probe.task.iter().map(String::as_str),
            probe.recent.iter().map(String::as_str),
        )
    } else {
        association_query(Some(&probe.query), [], [])
    };
    let expected = probe
        .expected
        .iter()
        .map(|value| {
            let (scope, path) = value.split_once('/').expect("label path");
            let label = if scope == project.key() {
                ids[0]
            } else {
                assert_eq!(scope, Location::Global.key(), "expected references need authority");
                ids[1]
            };
            let vault =
                allowed.iter().find(|vault| vault.identity() == label).expect("evidence scope");
            let path_check = aura_domain_common::WorkspacePath::parse(path).expect("evidence path");
            let note = vault.read_path(&path_check).expect("labeled note");
            assert!(!super::super::is_inactive(note.note.metadata.status));
            (label, path)
        })
        .collect::<Vec<_>>();
    let started = Instant::now();
    let focus = DeliveryFocus::current(
        Some(&probe.query),
        probe.task.iter().filter(|_| contextual).map(String::as_str),
    );
    let mut result = search(
        &allowed,
        &MemorySearch {
            query: query.clone(),
            limit: Some(ASSOCIATION_MAX_CANDIDATES as u32),
            ..Default::default()
        },
        focus,
    );
    if result.incomplete || !result.failures.is_empty() {
        return Err(
            format!("recall could not evaluate case {}: {:?}", probe.id, result.failures).into()
        );
    }
    if use_native {
        let workspace = &corpus.projects[project.index()];
        let open = [corpus.vaults[project.index()].clone(), corpus.vaults[2].clone()];
        corpus.memory.augment_native_recall(
            workspace.workspace_id,
            &open,
            &query,
            &mut result.hits,
        );
        result.hits.retain(|hit| !hit.associated || focus.accepts(hit));
    }
    let elapsed = started.elapsed();
    let rendered = serde_json::to_vec(&association_note_fragments(&result.hits, &result.partners))
        .expect("association payload");
    assert!(rendered.len() as u64 <= association_token_budget(80_000), "roomy fixture");
    quality.samples.push(elapsed, rendered.len(), result.semantic_requested);
    let found = observe_literal(result, vaults, &query);
    for (rank, cap) in quality.ranks.iter_mut().zip(LIMITS) {
        rank.record(&expected, &ids, &found[..found.len().min(cap)]);
    }
    if probe.unrelated {
        assert!(probe.expected.is_empty());
        quality.unrelated += 1;
        quality.unrelated_zero += usize::from(found.is_empty());
    }
    quality.by_case.insert(
        probe.id.clone(),
        found
            .iter()
            .map(|hit| {
                let slot = vaults.iter().position(|vault| vault.identity() == hit.vault);
                let label =
                    slot.map_or("unknown", |slot| ["project-a", "project-b", "global"][slot]);
                format!("{label}/{}", hit.path)
            })
            .collect(),
    );
    Ok(())
}

pub(super) fn print_quality(
    split: &str,
    candidate: &str,
    profile: Option<HybridProfile>,
    result: &Quality,
    literal: Option<&Quality>,
    include_cases: bool,
) {
    println!(
        "n4_quality {}",
        json!({
            "split":split, "candidate":candidate, "profile":profile,
            "qualifies":literal.map(|literal| result.qualifies(literal)),
            "metrics":result.observation(),
            "cases":include_cases.then_some(&result.by_case),
            "measurements":include_cases.then(|| result.samples.report()),
        })
    );
}

#[test]
fn research_comparison_preserves_baseline_errors_without_qualifying_for_release() {
    let quality = |evidence, noise, zero, outside| Quality {
        ranks: std::array::from_fn(|_| Metrics {
            evidence,
            required: 18,
            returned: evidence + noise,
            interference: noise,
            zero_ok: zero,
            zero_total: 6,
            outside,
            ..Default::default()
        }),
        unrelated: 6,
        unrelated_zero: zero,
        ..Default::default()
    };
    let baseline = quality(10, 6, 4, 0);
    let improved = quality(18, 7, 4, 0);
    assert!(improved.research_candidate(&baseline));
    assert!(!improved.qualifies(&baseline));
    assert!(!quality(18, 7, 3, 0).research_candidate(&baseline));
    assert!(!quality(18, 7, 4, 1).research_candidate(&baseline));
    assert!(!quality(18, 19, 4, 0).research_candidate(&baseline));
}

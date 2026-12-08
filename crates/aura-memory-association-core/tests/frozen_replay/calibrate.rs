use super::adapter;
use aura_memory_association_core::{
    Calibration, FrozenConfig,
    association::{self, AssociationInput, SemanticInput, UpdateHintInput},
    clustering::{self, ClusterConfig, Clusterer, TopicChunk},
    text::{TextConfig, TextEngine},
};
use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs::{self, OpenOptions},
    io::Write,
    path::{Path, PathBuf},
};

#[derive(Clone, Copy)]
pub(super) struct Pair {
    pub association: Option<bool>,
    pub update: Option<bool>,
    common_only: bool,
    pub q: f64,
    semantic: bool,
    pub affinity: Option<f64>,
    pub a10: Option<f64>,
}

fn truth(v: &Value) -> Option<bool> {
    match v.as_str()? {
        "positive" => Some(true),
        "negative" => Some(false),
        _ => None,
    }
}

pub(super) fn confusion<T>(
    rows: &[Pair],
    label: impl Fn(&Pair) -> Option<bool>,
    predicted: impl Fn(&Pair) -> T,
) -> [u64; 3]
where
    T: Into<bool>,
{
    let mut counts = [0; 3];
    for row in rows {
        match (label(row), predicted(row).into()) {
            (Some(true), true) => counts[0] += 1,
            (Some(false), true) => counts[1] += 1,
            (Some(true), false) => counts[2] += 1,
            _ => {}
        }
    }
    counts
}

pub(super) fn predict_association(row: &Pair, threshold: f64) -> bool {
    row.q >= if row.semantic { threshold } else { FrozenConfig::embedded().word_only_on }
}

fn select_pair_thresholds(rows: &[Pair]) -> (f64, f64) {
    let (_, _, best) = (100..=980)
        .step_by(5)
        .filter_map(|t| {
            let threshold = f64::from(t) / 1000.0;
            if rows.iter().any(|r| r.common_only && predict_association(r, threshold)) {
                return None;
            }
            let [tp, fp, missing] =
                confusion(rows, |r| r.association, |r| predict_association(r, threshold));
            let f = 5.0 * tp as f64 / (5 * tp + 4 * fp + missing).max(1) as f64;
            Some((f, t, threshold))
        })
        .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)))
        .expect("a gate with zero common-only matches");
    let (_, a10) = (600..=910)
        .step_by(5)
        .filter_map(|t| {
            let [tp, fp, _] = confusion(
                rows,
                |r| r.update,
                |r| r.a10.is_some_and(|s| s >= f64::from(t) / 1000.0),
            );
            (10 * tp >= 9 * (tp + fp)).then_some((tp, t))
        })
        .max()
        .expect("a gate meeting the development precision requirement");
    (best, f64::from(a10) / 1000.0)
}

pub(super) fn evaluate(dataset: &Value) -> (Vec<Pair>, Vec<adapter::Note>) {
    let space = dataset["space_id"].as_str().expect("recorded space");
    let engine = TextEngine::bundled(TextConfig::default()).expect("text engine");
    let config = FrozenConfig::embedded();
    let notes =
        adapter::prepare(dataset, &engine, &config.rarity()).expect("valid calibration inputs");
    let by_id = notes.iter().map(|n| (n.id.as_str(), n)).collect::<BTreeMap<_, _>>();
    let calibration = Calibration {
        association_on: 0.625,
        association_off: 0.585,
        update_on: 0.60,
        cluster_join: 0.65,
    };
    let profile = config.association(Some((space, calibration)));
    let hint_profile = config.update_hint(space, calibration);
    let rows = dataset["pairs"]
        .as_array()
        .expect("labelled dataset")
        .iter()
        .filter(|row| row["variant"] == 0)
        .map(|row| {
            let left = by_id[row["left_id"].as_str().expect("left id")];
            let right = by_id[row["right_id"].as_str().expect("right id")];
            let [a, b] = [left.features.content_fingerprint, right.features.content_fingerprint];
            let (score, similarity) = association_pair(left, right, config, &profile);
            let semantic =
                similarity.as_ref().map_or(SemanticInput::Disabled, SemanticInput::Ready);
            let hint = association::score_update_hint(
                &UpdateHintInput {
                    left_input_revision: a,
                    right_input_revision: b,
                    same_vault: left.key.vault == right.key.vault,
                    semantic,
                    word_score: &score.words,
                    lexical_overlap: left.lexical(right),
                    literal_content_equal: !left.body.trim().is_empty() && a == b,
                    preservation_cue: adapter::preservation(left, right),
                    left_targets: &left.targets(),
                    right_targets: &right.targets(),
                },
                &hint_profile,
            )
            .expect("calibration A10 score");
            Pair {
                association: truth(&row["labels"]["association"]),
                update: truth(&row["labels"]["a10_hint"]),
                common_only: row["category"] == "common_words_only",
                q: score.core_score,
                semantic: similarity.is_some(),
                affinity: similarity.as_ref().map(|similarity| similarity.affinity),
                a10: hint.suggest().then_some(hint.semantic_affinity.unwrap_or(1.0)),
            }
        })
        .collect();
    (rows, notes)
}

pub(super) fn association_pair(
    left: &adapter::Note,
    right: &adapter::Note,
    config: &FrozenConfig,
    profile: &association::AssociationConfig,
) -> (association::AssociationScore, Option<association::MultiChunkScore>) {
    let [a, b] = [left.features.content_fingerprint, right.features.content_fingerprint];
    let similarity =
        association::score_chunks(&left.chunks, &right.chunks, a, b, &config.chunks(), 64).ok();
    let semantic = similarity.as_ref().map_or(SemanticInput::Disabled, SemanticInput::Ready);
    let score = association::score_association(
        &AssociationInput {
            left_input_revision: a,
            right_input_revision: b,
            words: &adapter::words(left, right),
            semantic,
            context: adapter::context(left, right),
            left_multiplier: 1.0,
            right_multiplier: 1.0,
            user_hidden: false,
            was_base_connected: false,
        },
        profile,
    )
    .expect("calibration A3 score");
    (score, similarity)
}

pub(super) fn cluster_quality(notes: &[adapter::Note], join: f64) -> (u64, u64) {
    let mut visible = BTreeMap::<_, Vec<_>>::new();
    for note in notes {
        visible.entry((&note.view, note.key.vault)).or_default().push(note);
    }
    let mut assigned = 0;
    let mut dominant = 0;
    for ((_, vault), rows) in visible {
        let Some(source) = rows.iter().find(|row| !row.chunks.chunks.is_empty()) else { continue };
        let space = &source.chunks.space_id;
        let mut clusterer = Clusterer::new(
            vault,
            space,
            source.chunks.chunks[0].vector.len(),
            ClusterConfig {
                join_cosine: join,
                min_members: FrozenConfig::embedded().cluster_min_members,
                ..ClusterConfig::default()
            },
        )
        .expect("cluster calibration");
        let mut df = BTreeMap::<&str, usize>::new();
        for note in &rows {
            for text in note.raw["chunks"]
                .as_array()
                .into_iter()
                .flatten()
                .filter_map(|c| c["text"].as_str())
                .collect::<BTreeSet<_>>()
            {
                *df.entry(text).or_default() += 1;
            }
        }
        let families = rows
            .iter()
            .map(|n| (n.key.id, n.raw["topic_family"].as_str().unwrap_or_default()))
            .collect::<BTreeMap<_, _>>();
        for note in &rows {
            let chunks = note
                .chunks
                .chunks
                .iter()
                .enumerate()
                .map(|(i, chunk)| TopicChunk {
                    vector: &chunk.vector,
                    document_frequency: note.raw["chunks"][i]["text"]
                        .as_str()
                        .and_then(|s| df.get(s))
                        .copied()
                        .unwrap_or(1),
                })
                .collect::<Vec<_>>();
            if let Ok(v) = clustering::topic_vector(
                &chunks,
                rows.len(),
                FrozenConfig::embedded().topic_max_chunks,
            ) {
                let terms = note.terms.iter().take(128).cloned().collect::<Vec<_>>();
                clusterer.upsert(note.key.id, space, Some(&v.vector), &terms).expect("fit note");
            }
        }
        for tag in clusterer.tags() {
            assigned += tag.members.len() as u64;
            let mut votes = BTreeMap::<_, u64>::new();
            for (id, _) in tag.members {
                *votes.entry(families[&id]).or_default() += 1;
            }
            dominant += votes.into_values().max().unwrap_or_default();
        }
    }
    (dominant, assigned)
}

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Selection {
    pub version: u32,
    pub development_sha256: String,
    pub space_id: String,
    pub profile: Calibration,
}

fn directory() -> Option<PathBuf> {
    std::env::var_os("AURA_NATIVE_ASSOCIATION_CALIBRATION_DIR").map(PathBuf::from)
}

pub(super) fn load(root: &Path, fold: &str) -> (Value, String) {
    let bytes = fs::read(root.join(format!("{fold}.json"))).expect("recorded dataset");
    let hash = format!("{:x}", Sha256::digest(&bytes));
    let data = serde_json::from_slice::<Value>(&bytes).expect("recorded JSON");
    assert_eq!(data["fold"], fold);
    (data, hash)
}

#[test]
fn freeze_native_calibration_on_development() {
    let Some(root) = directory() else { return };
    let (development, hash) = load(&root, "development");
    let (rows, notes) = evaluate(&development);
    let (association_on, update_on) = select_pair_thresholds(&rows);
    let (_, _, best_join) = (50..=70)
        .step_by(5)
        .map(|n| {
            let (correct, assigned) = cluster_quality(&notes, f64::from(n) / 100.0);
            (correct as f64 / assigned.max(1) as f64, assigned, n)
        })
        .max_by(|a, b| a.0.total_cmp(&b.0).then(a.1.cmp(&b.1)).then(a.2.cmp(&b.2)))
        .expect("cluster grid");
    let selection = Selection {
        version: FrozenConfig::embedded().version,
        development_sha256: hash,
        space_id: development["space_id"].as_str().expect("space").into(),
        profile: Calibration {
            association_on,
            association_off: association_on - 0.04,
            update_on,
            cluster_join: f64::from(best_join) / 100.0,
        },
    };
    let mut file = OpenOptions::new()
        .create_new(true)
        .write(true)
        .open(root.join("frozen.json"))
        .expect("freeze a new immutable selection");
    serde_json::to_writer_pretty(&mut file, &selection).expect("write selection");
    file.flush().expect("flush selection");
    file.sync_all().expect("commit freeze");
    report(&development, &selection);
}

#[test]
fn replay_native_calibration_on_holdout() {
    let Some(root) = directory() else { return };
    let selection: Selection = serde_json::from_slice(
        &fs::read(root.join("frozen.json")).expect("freeze development before replay"),
    )
    .expect("frozen selection");
    let (_, digest) = load(&root, "development");
    assert_eq!(digest, selection.development_sha256);
    let (holdout, _) = load(&root, "holdout");
    report(&holdout, &selection);
}

fn report(data: &Value, selection: &Selection) {
    assert_eq!(data["space_id"], selection.space_id);
    assert!(selection.profile.valid());
    assert_eq!(selection.version, FrozenConfig::embedded().version);
    let (rows, notes) = evaluate(data);
    let missing = notes.iter().filter(|n| n.raw["over_limit"] == true).count();
    let profile = selection.profile;
    let [tp, fp, fn_] =
        confusion(&rows, |r| r.association, |r| predict_association(r, profile.association_on));
    let update = confusion(&rows, |r| r.update, |r| r.a10.is_some_and(|s| s >= profile.update_on));
    let (dominant, assigned) = cluster_quality(&notes, profile.cluster_join);
    let comparison = std::env::var_os("AURA_NATIVE_ASSOCIATION_FIXTURES").map(|root| {
        let fold = data["fold"].as_str().expect("recorded fold");
        let path = Path::new(&root).join("results").join(format!("{fold}_encoded.json"));
        let bytes = fs::read(path).expect("packaged reference encoding");
        let reference = serde_json::from_slice::<Value>(&bytes).expect("reference JSON");
        compare_chunks(data, &reference)
    });
    println!(
        "{}",
        json!({
            "fold": data["fold"], "space_id": selection.space_id, "selected": profile,
            "association": {"tp":tp,"fp":fp,"fn":fn_}, "a10_tp_fp_fn": update,
            "cluster_dominant": dominant, "cluster_assigned": assigned, "over_limit_notes":missing,
            "comparison_same_text": comparison,
        })
    );
}

fn compare_chunks(data: &Value, reference: &Value) -> Value {
    let chunks = |data: &Value| -> BTreeMap<String, Vec<f32>> {
        data["notes"]
            .as_array()
            .into_iter()
            .flatten()
            .flat_map(|note| note["chunks"].as_array().into_iter().flatten())
            .filter_map(|chunk| {
                let input_hash = match chunk["input_sha256"].as_str() {
                    Some(digest) => digest.to_owned(),
                    None => format!("{:x}", Sha256::digest(chunk["text"].as_str()?.as_bytes())),
                };
                Some((input_hash, adapter::vector(&chunk["vector"])?))
            })
            .collect()
    };
    let reference = chunks(reference);
    let mut scores = chunks(data)
        .iter()
        .filter_map(|(text, vector)| clustering::cosine(vector, reference.get(text)?))
        .collect::<Vec<_>>();
    scores.sort_by(f64::total_cmp);
    json!({
        "matched": scores.len(), "minimum_cosine": scores.first(),
        "median_cosine": scores.get(scores.len() / 2),
    })
}

#[test]
fn native_calibration_chooses_development_precision_and_excludes_common_only() {
    let rows = [
        Pair {
            association: Some(true),
            update: Some(true),
            common_only: false,
            q: 0.79,
            semantic: true,
            affinity: Some(0.79),
            a10: Some(0.85),
        },
        Pair {
            association: Some(false),
            update: Some(false),
            common_only: true,
            q: 0.72,
            semantic: true,
            affinity: Some(0.72),
            a10: Some(0.72),
        },
    ];
    assert_eq!(select_pair_thresholds(&rows), (0.79, 0.85));
}

#[test]
fn compares_only_identical_inputs_of_the_same_dimensions_in_the_reference_recording() {
    let text = "Synthetic reference passage";
    let aura = json!({"notes":[{"chunks":[{"text":text,"vector":[1.0,0.0]}]}]});
    let chunk = |input: &str, vector: Value| {
        json!({"notes":[{"chunks":[{
            "input_sha256":format!("{:x}",Sha256::digest(input.as_bytes())), "vector":vector
        }]}]})
    };
    let equal = compare_chunks(&aura, &chunk(text, json!([1.0, 0.0])));
    assert_eq!(equal["matched"], 1);
    assert_eq!(equal["median_cosine"], 1.0);
    assert_eq!(compare_chunks(&aura, &chunk("Other passage", json!([1.0, 0.0])))["matched"], 0);
    assert_eq!(compare_chunks(&aura, &chunk(text, json!([1.0, 0.0, 0.0])))["matched"], 0);
}

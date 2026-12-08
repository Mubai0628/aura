use super::{adapter, calibrate};
use aura_memory_association_core::{
    Calibration, FrozenConfig,
    index::{Budget, CandidateIndex},
};
use serde_json::{Value, json};
use sha2::{Digest, Sha256};
use std::{
    collections::{BTreeMap, BTreeSet},
    fs,
    path::Path,
};

const MODELS: [(&str, &str); 3] = [
    (
        "minilm-int8-vnni",
        include_str!("../../../../fixtures/memory/native-association/frozen/minilm-int8-vnni.json"),
    ),
    (
        "openai",
        include_str!(
            "../../../../fixtures/memory/native-association/frozen/text-embedding-3-small.json"
        ),
    ),
    (
        "alibaba-cn",
        include_str!(
            "../../../../fixtures/memory/native-association/frozen/qwen3.7-text-embedding-flash.json"
        ),
    ),
];

#[test]
#[ignore = "replays both frozen folds from the saved synthetic recordings"]
fn report_relationship_quality_from_saved_recordings() {
    let recording = std::env::var_os("AURA_NATIVE_ASSOCIATION_RECORDINGS").expect("recording root");
    let reference = std::env::var_os("AURA_NATIVE_ASSOCIATION_FIXTURES").expect("reference root");
    let results = Path::new(&reference).join("results");
    for fold in ["development", "holdout"] {
        let reference_data = load_json(&results.join(format!("{fold}_encoded.json")));
        let mut literal = reference_data.clone();
        for note in literal["notes"].as_array_mut().expect("notes") {
            let fields = note.as_object_mut().expect("note");
            fields.remove("mean_vector");
            fields.remove("chunks");
        }
        literal["space_id"] = "literal".into();
        report(fold, "literal", &literal, None);
        for (model, frozen) in MODELS {
            let frozen: calibrate::Selection =
                serde_json::from_str(frozen).expect("checked-in freeze");
            let path = Path::new(&recording).join(model).join("native");
            let (data, digest) = calibrate::load(&path, fold);
            let receipt = load_json(&path.join(format!("{fold}.json.report.json")));
            assert_eq!(receipt["sha256"], digest, "{model} {fold} recording");
            if fold == "development" {
                assert_eq!(digest, frozen.development_sha256);
            }
            assert_eq!(data["space_id"], frozen.space_id);
            assert_eq!(frozen.version, FrozenConfig::embedded().version);
            assert!(frozen.profile.valid());
            assert_eq!(data["pairs"], reference_data["pairs"], "identical annotations");
            report(fold, model, &data, Some(frozen.profile));
            if fold == "holdout" && model == "minilm-int8-vnni" {
                let selected = load_json(&results.join("holdout_primary.json"));
                let metrics = load_json(&results.join("FINAL_METRICS.json"));
                contrast_minilm(&data, &reference_data, &selected, &metrics, frozen.profile);
            }
        }
    }
}

fn load_json(path: &Path) -> Value {
    let bytes = fs::read(path).unwrap_or_else(|e| panic!("{}: {e}", path.display()));
    serde_json::from_slice(&bytes).expect("recorded JSON")
}

fn report(fold: &str, model: &str, dataset: &Value, profile: Option<Calibration>) {
    let (pairs, notes) = calibrate::evaluate(dataset);
    let config = FrozenConfig::embedded();
    let a3 = |p: &calibrate::Pair| {
        calibrate::predict_association(p, profile.map_or(config.word_only_on, |p| p.association_on))
    };
    let a10 = |p: &calibrate::Pair| {
        p.a10.is_some_and(|score| profile.map_or(score == 1.0, |p| score >= p.update_on))
    };
    let (dominant, assigned) =
        profile.map_or((0, 0), |p| calibrate::cluster_quality(&notes, p.cluster_join));
    let mut association = classification(calibrate::confusion(&pairs, |p| p.association, a3));
    let space = dataset["space_id"].as_str().expect("recorded space");
    let covered = automatically_connected(&notes, config, profile.map(|p| (space, p)));
    association["coverage"] = rate(covered as u64, notes.len() as u64);
    println!(
        "relationship_quality {}",
        json!({
            "fold":fold, "model":model, "association":association,
            "a10":classification(calibrate::confusion(&pairs, |p| p.update, a10)),
            "a4":{"purity":rate(dominant,assigned),"coverage":rate(assigned,notes.len() as u64)},
        })
    );
}

fn automatically_connected(
    notes: &[adapter::Note],
    config: &FrozenConfig,
    profile: Option<(&str, Calibration)>,
) -> usize {
    let mut index = BTreeMap::new();
    let mut lookup = BTreeMap::new();
    for note in notes.iter().filter(|n| active(n)) {
        index
            .entry(&note.view)
            .or_insert_with(|| CandidateIndex::new(None))
            .upsert(note.record())
            .expect("candidate index");
        lookup.insert((&note.view, note.key), note);
    }
    let profile = config.association(profile);
    let mut connected = BTreeSet::new();
    let mut seen = BTreeSet::new();
    for note in notes.iter().filter(|n| active(n)) {
        for candidate in index[&note.view].query(&note.record(), Budget::default()).candidates {
            let peer = lookup[&(&note.view, candidate.key)];
            if note.id == peer.id || (connected.contains(&note.id) && connected.contains(&peer.id))
            {
                continue;
            }
            let [left, right] =
                if note.id < peer.id { [&note.id, &peer.id] } else { [&peer.id, &note.id] };
            if seen.insert((left, right))
                && calibrate::association_pair(note, peer, config, &profile).0.connected()
            {
                // The union of up to eight proposals per endpoint preserves whether its degree is zero.
                connected.extend([left, right]);
            }
        }
    }
    connected.len()
}

fn active(note: &adapter::Note) -> bool {
    matches!(note.raw["status"].as_str(), None | Some("active" | "conflicted"))
}

fn classification([tp, fp, missing]: [u64; 3]) -> Value {
    let total = 5 * tp + 4 * fp + missing;
    let f05 = (total > 0).then(|| 5.0 * tp as f64 / total as f64);
    json!({"tp":tp,"fp":fp,"fn":missing,"precision":rate(tp,tp+fp),"recall":rate(tp,tp+missing),"f05":f05})
}

fn rate(count: u64, total: u64) -> Value {
    if total == 0 {
        return json!({"count":count,"total":total,"value":null,"wilson_95":null});
    }
    let n = total as f64;
    let p = count as f64 / n;
    let z: f64 = 1.959_963_984_540_054;
    let z2 = z * z;
    let scale = 1.0 + z2 / n;
    let centre = (p + z2 / (2.0 * n)) / scale;
    let radius = z * (p * (1.0 - p) / n + z2 / (4.0 * n * n)).sqrt() / scale;
    json!({"count":count,"total":total,"value":p,"wilson_95":[(centre-radius).max(0.0),(centre+radius).min(1.0)]})
}

fn contrast_minilm(
    aura: &Value,
    reference: &Value,
    selected: &Value,
    official: &Value,
    profile: Calibration,
) {
    let (aura_rows, aura_notes) = calibrate::evaluate(aura);
    let (ref_rows, ref_notes) = calibrate::evaluate(reference);
    let lookup = |notes: Vec<adapter::Note>| {
        notes
            .into_iter()
            .map(|n| (n.id.clone(), chunk_fingerprints(&n.raw)))
            .collect::<BTreeMap<_, _>>()
    };
    let aura_notes = lookup(aura_notes);
    let ref_notes = lookup(ref_notes);
    let pairs: Vec<_> = selected["pairs"]
        .as_array()
        .expect("published reference pairs")
        .iter()
        .filter(|row| row["fixture"]["variant"] == 0)
        .collect();
    assert_eq!(pairs.len(), aura_rows.len());
    let mut actual = [0, 0, 0];
    for ((package, aura), reference) in pairs.into_iter().zip(aura_rows).zip(ref_rows) {
        let expected = package["in_graph"].as_bool().expect("package graph admission");
        match (aura.association, expected) {
            (Some(true), true) => actual[0] += 1,
            (Some(false), true) => actual[1] += 1,
            (Some(true), false) => actual[2] += 1,
            _ => (),
        }
        let accepted = calibrate::predict_association(&aura, profile.association_on);
        if expected == accepted {
            continue;
        }
        let fixture = &package["fixture"];
        let ref_under_aura_rule =
            calibrate::predict_association(&reference, profile.association_on);
        let segments: Vec<_> = ["left_id", "right_id"].iter().map(|key| {
            let id = fixture[key].as_str().expect("labelled endpoint");
            let same = aura_notes[id].iter().filter(|h| ref_notes[id].contains(h)).count();
            json!({"id":id,"aura":aura_notes[id].len(),"reference":ref_notes[id].len(),"same_input":same,
                "same_segmentation": aura_notes[id] == ref_notes[id]})
        }).collect();
        let reason = if ref_under_aura_rule == accepted {
            "admission"
        } else if segments.iter().all(|item| item["same_segmentation"] == true) {
            "numerics"
        } else {
            "segmentation_or_numerics"
        };
        println!(
            "minilm_disagreement {}",
            json!({
                "id":fixture["id"],"label":fixture["labels"]["association"],"aura":accepted,
                "reference": expected, "category":fixture["category"],"reason":reason,
                "aura_q":aura.q,"aura_s":aura.affinity,"ref_q":reference.q,"ref_s":reference.affinity,
                "ref_weighted_q":package["weighted"],"ref_candidate":package["candidate_found"],
                "ref_under_aura_rule":ref_under_aura_rule,"inputs":segments,
            })
        );
    }
    let metric = &official["holdout"]["primary"]["selected_graph"];
    assert_eq!(actual, ["tp", "fp", "fn"].map(|k| metric[k].as_u64().expect("reference counts")));
}

fn chunk_fingerprints(raw: &Value) -> Vec<String> {
    raw["chunks"]
        .as_array()
        .into_iter()
        .flatten()
        .map(|part| {
            part["input_sha256"].as_str().map(str::to_owned).unwrap_or_else(|| {
                format!(
                    "{:x}",
                    Sha256::digest(part["text"].as_str().expect("Aura input").as_bytes())
                )
            })
        })
        .collect()
}

#[test]
fn relationship_confusion_reports_wilson_intervals_and_undefined_rates() {
    let row = classification([30, 6, 14]);
    assert_eq!(row["recall"]["total"], 44);
    let lower = row["precision"]["wilson_95"][0].as_f64().expect("Wilson lower bound");
    let upper = row["precision"]["wilson_95"][1].as_f64().expect("Wilson upper bound");
    assert!((lower - 0.681).abs() < 0.002 && (upper - 0.921).abs() < 0.002, "{row}");
    assert_eq!(classification([0, 0, 0])["precision"]["wilson_95"], Value::Null);
    assert_eq!(rate(0, 100)["value"], 0.0);
}

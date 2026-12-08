use super::*;
use serde_json::Value;
use std::{collections::BTreeMap, path::Path, time::Instant};

#[test]
fn native_candidate_coverage_replays_the_frozen_splits() {
    let Some(root) = std::env::var_os("AURA_NATIVE_ASSOCIATION_FIXTURES") else { return };
    let data = Path::new(&root).join("results");
    let read = |name: &str| {
        serde_json::from_slice::<Value>(&std::fs::read(data.join(name)).expect("replay data"))
            .expect("valid replay JSON")
    };
    let config = read("frozen_config.json");
    let calibration: aura_memory_association_core::Calibration =
        serde_json::from_value(serde_json::json!({
            "association_on": config["association_on"],
            "association_off": config["association_off"],
            "update_on": config["update_on"],
            "cluster_join": config["cluster_join"],
        }))
        .expect("frozen profile");
    for fold in ["development", "holdout"] {
        let records = read(&format!("{fold}_encoded.json"));
        let space = records["space_id"].as_str().expect("space");
        let policy = Policy {
            topic: Some(TopicPolicy { space: space.into(), calibration }),
            ..Policy::default()
        };
        let mut graphs = BTreeMap::new();
        let mut keys = BTreeMap::new();
        for note in records["notes"].as_array().expect("notes") {
            let id = note["id"].as_str().expect("note id");
            let view = note["view"].as_str().expect("view");
            let key = NoteKey { scope: Scope::Global, vault: view.into(), id: id.into() };
            let mut row = Note::new(key.clone(), id.into(), true);
            row.extract(
                note["title"].as_str().unwrap_or_default(),
                note["body"].as_str().unwrap_or_default(),
            );
            if let Ok(unit) = serde_json::from_value::<Vec<f32>>(note["mean_vector"].clone()) {
                row.vector = VectorEvidence::Current {
                    space: space.into(),
                    revision: id.into(),
                    unit,
                    segments: Vec::new().into(),
                };
            }
            graphs
                .entry(view)
                .or_insert_with(|| Projection::new(Scope::Global, policy.clone()))
                .upsert(row);
            keys.insert(id, key);
        }
        let mut positive = 0;
        let mut found = 0;
        for pair in records["pairs"].as_array().expect("pairs") {
            if pair["variant"] != 0 || pair["labels"]["association"] != "positive" {
                continue;
            }
            let a = &keys[pair["left_id"].as_str().expect("left note")];
            let b = &keys[pair["right_id"].as_str().expect("right note")];
            let graph = &graphs[a.vault.as_str()];
            positive += 1;
            let has = |a, b| graph.candidate_work(a).expect("query note").0.contains(b);
            found += usize::from(has(a, b) || has(b, a));
        }
        assert!(positive > 0);
        println!("{fold} N7 index with native word evidence coverage {found}/{positive}");
    }
}

#[test]
fn measure_projection_at_1000_10000_20000() {
    for count in [1_000, 10_000, 20_000] {
        let start = Instant::now();
        let mut graph = Projection::new(Scope::Global, Policy::default());
        for i in 0..count {
            let key =
                NoteKey { scope: Scope::Global, vault: "probe".into(), id: format!("n-{i:05}") };
            let mut note = Note::new(key, format!("{i}"), true);
            note.extract("", &format!("Evidence `src/group-{}.rs`", i / 2));
            graph.upsert(note);
        }
        let first = Instant::now();
        let batch = graph.advance();
        let first_ms = first.elapsed().as_secs_f64() * 1000.0;
        while graph.pending() {
            graph.advance();
        }
        eprintln!(
            "corpus={count} elapsed_ms={} first_batch_ms={first_ms} first_postings={} edges={}",
            start.elapsed().as_secs_f64() * 1000.0,
            batch.candidates.postings,
            graph.edges().count()
        );
        assert_eq!(graph.key_count(), count);
    }
}

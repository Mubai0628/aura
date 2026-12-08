mod adapter;
mod calibrate;
mod experiment;
mod quality;

use serde_json::Value;
use std::path::Path;

#[test]
fn frozen_release_reproduces_development_and_holdout_precision_tables() {
    let Some(root) = std::env::var_os("AURA_NATIVE_ASSOCIATION_FIXTURES") else {
        eprintln!("offline replay is opt-in via AURA_NATIVE_ASSOCIATION_FIXTURES");
        return;
    };
    let results = Path::new(&root).join("results");
    let read = |name: &str| -> Value {
        let bytes = std::fs::read(results.join(name)).expect("offline native-association fixture");
        serde_json::from_slice(&bytes).expect("valid replay JSON")
    };
    let config = read("frozen_config.json");
    let frozen = aura_memory_association_core::FrozenConfig::embedded();
    assert_eq!(config["chunk_top_two_weight"].as_f64(), Some(frozen.chunks().top_two_weight));
    let expected = read("FINAL_METRICS.json");
    for fold in ["development", "holdout"] {
        let data = read(&format!("{fold}_encoded.json"));
        let actual = experiment::evaluate(&data, &config).expect("score the frozen records");
        let pairs = actual["pairs"].as_array().expect("pair results");
        let base = pairs.iter().filter(|p| p["fixture"]["variant"] == 0).collect::<Vec<_>>();
        for (method, field, score) in [
            ("combined_pair", "predicted", false),
            ("selected_graph", "in_graph", false),
            ("word_only", "word_only_predicted", false),
            ("mean_cosine", "mean_cosine", true),
            ("max_cosine", "max_cosine", true),
            ("balanced", "balanced", true),
            ("a10_primary", "update_suggest", false),
        ] {
            let expected = if method == "a10_primary" {
                &expected[fold]["a10"]
            } else {
                &expected[fold]["primary"][method]
            };
            let mut counts = [0u64; 3];
            for pair in &base {
                let label = if method == "a10_primary" { "a10_hint" } else { "association" };
                let predicted = if score {
                    let threshold =
                        config[format!("{field}_threshold")].as_f64().expect("frozen gate");
                    pair[field].as_f64().is_some_and(|v| v >= threshold)
                } else {
                    pair[field].as_bool().expect("pair prediction")
                };
                match (pair["fixture"]["labels"][label].as_str(), predicted) {
                    (Some("positive"), true) => counts[0] += 1,
                    (Some("negative"), true) => counts[1] += 1,
                    (Some("positive"), false) => counts[2] += 1,
                    _ => {}
                }
            }
            let packaged = ["tp", "fp", "fn"].map(|k| {
                // Sparse confusion tables omit zero cells.
                expected[k].as_u64().unwrap_or(0)
            });
            println!("{fold} {method} TP/FP/FN={counts:?}");
            assert_eq!(counts, packaged, "{fold} {method}");
        }
        let positive = base
            .iter()
            .filter(|p| p["fixture"]["labels"]["association"] == "positive")
            .collect::<Vec<_>>();
        let found = positive.iter().filter(|p| p["candidate_found"] == true).count();
        println!("{fold} reference candidate coverage {found}/{}", positive.len());
        assert_eq!(
            Some(found as f64 / positive.len() as f64),
            expected[fold]["candidate_positive_recall"].as_f64()
        );
    }
}

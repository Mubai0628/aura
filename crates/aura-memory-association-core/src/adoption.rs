use crate::{FrozenConfig, visibility_tiers};
use sha2::{Digest, Sha256};

#[test]
fn frozen_configuration_uses_top_two_and_separate_degraded_thresholds() {
    let frozen = FrozenConfig::embedded();
    assert_eq!(frozen.chunks().top_two_weight, 1.0);
    let words = frozen.association(None);
    assert_eq!((words.word_only_threshold_on, words.word_only_threshold_off), (0.86, 0.82));
    assert!(words.semantic_profile.is_none());
}

#[test]
fn display_tiers_keep_all_edges_and_reserve_explicit_neighbors() {
    let explicit = [(0, 9)];
    let automatic = (1..9).map(|i| (0, i, 1.0 - f64::from(i) / 20.0)).collect::<Vec<_>>();
    let output = visibility_tiers(&automatic, &explicit);
    assert_eq!(output.tiers.len(), 8);
    assert_eq!(output.tiers[&(0, 1)], 1);
    assert_eq!(output.tiers[&(0, 2)], 2);
    assert_eq!(output.tiers[&(0, 4)], 3);
    assert_eq!(output.tiers[&(0, 8)], 4);
    let overfull = visibility_tiers(&[(0, 4, 0.9)], &[(0, 1), (0, 2), (0, 3)]);
    assert_eq!(overfull.tiers[&(0, 4)], 2);
    assert_eq!(overfull.explicit_overflow[&0], [1, 0, 0]);
}

#[test]
fn bundled_dictionary_and_license_match_upstream_hashes() {
    let dict = include_bytes!("../resources/jieba/dict.txt");
    let license = include_bytes!("../resources/jieba/LICENSE");
    assert_eq!(format!("{:x}", Sha256::digest(dict)), crate::text::DICTIONARY_SHA256);
    assert_eq!(
        format!("{:x}", Sha256::digest(license)),
        "18ba0984839f85853b29fadaf992f7dba8fd0ca0fbeae34de2b8735222dc7a37"
    );
}

#[test]
fn all_preprocessing_examples_match_frozen_offsets() {
    let inputs: Vec<String> =
        serde_json::from_str(include_str!("../resources/preprocess_inputs.json"))
            .expect("frozen preprocessing inputs");
    let expected: serde_json::Value =
        serde_json::from_str(include_str!("../resources/preprocess_rust.json"))
            .expect("frozen preprocessing output");
    let actual = inputs
        .iter()
        .map(|body| {
            let (clean, excluded) = crate::text::strip_managed_wikilink_lines(body);
            serde_json::json!({
                "clean": clean,
                "excluded": excluded.iter().map(|span| serde_json::json!({
                    "start": span.start, "end": span.end,
                })).collect::<Vec<_>>(),
            })
        })
        .collect::<Vec<_>>();
    assert_eq!(actual.len(), 12);
    assert_eq!(serde_json::Value::Array(actual), expected);
}

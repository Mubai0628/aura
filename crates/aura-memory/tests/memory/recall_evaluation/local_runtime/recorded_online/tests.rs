use super::*;
use serde_json::{Value, json};

const CORPUS: &str = "0a62ef280a91ced22d19de221abad58ed36f893a7228e3ebdf8f4a49111747580";

fn topics() -> Vec<Topic> {
    serde_json::from_value(json!([{
        "id": "synthetic-replay",
        "notes": [
            {"vault":"project-a","path":"rules/restore.md","body":"Quartz restore procedure"},
            {"vault":"project-b","path":"rules/other.md","body":"Raven imprints protocol"},
            {"vault":"global","path":"rules/old.md","body":"Inactive body","status":"forgotten"}
        ],
        "cases": [
            {"id":"intent","query":"Restart after outage","expected":["project-a/rules/restore.md"]},
            {"id":"unrelated","query":"Which citrus fruit is yellow?","expected":[],"unrelated":true}
        ]
    }])).expect("synthetic topics")
}

fn recording() -> Vec<u8> {
    fs::read(fixture("recorded-online-fixture.json")).expect("synthetic offline recording")
}

#[test]
fn strict_replay_runs_the_same_quality_and_scope_gates_as_local_models() -> StudyResult<()> {
    let topics = topics();
    let recording = recording();
    let source = Arc::new(Replay::open(&recording, Split::Development, CORPUS, None)?);
    let compiled = capture_inputs(&topics, usize::from(source.identity.max_input_bytes))?;
    let recording: Value = serde_json::from_slice(&recording)?;
    assert_eq!(compiled.len(), 4, "only the four current inputs are needed");
    for input in compiled {
        assert_eq!(input.sha256, digest(input.text.as_bytes()));
        assert!(recording["vectors"].get(&input.sha256).is_some(), "hash for {}", input.text);
    }
    let baseline = evaluate(&Corpus::stage(&topics)?, &topics, true)?;
    let (corpus, _) = stage_replay(&topics, &source, first_profile())?;
    let hybrid = evaluate_replay(&corpus, &topics, &source)?;
    let before = baseline.observation();
    let after = hybrid.observation();
    assert_eq!(before["at_3"]["evidence"], json!([0, 1]));
    assert_eq!(after["at_3"]["evidence"], json!([1, 1]));
    assert_eq!(after["unrelated_zero"], json!([1, 1]));
    assert!(hybrid.qualifies(&baseline), "{after}");
    Ok(())
}

#[test]
fn missing_note_or_query_vector_fails_the_study_even_if_recall_falls_back() -> StudyResult<()> {
    let topics = topics();
    for (text, note) in [("Quartz restore procedure", true), ("Restart after outage", false)] {
        let sha256 = digest(text.as_bytes());
        let mut value: Value = serde_json::from_slice(&recording())?;
        assert!(
            value["vectors"].as_object_mut().expect("fixture vectors").remove(&sha256).is_some()
        );
        let bytes = serde_json::to_vec(&value)?;
        let source = Arc::new(Replay::open(&bytes, Split::Development, CORPUS, None)?);
        let stage = stage_replay(&topics, &source, first_profile());
        let error = if note {
            stage.err().expect("missing note aborts backfill")
        } else {
            let (corpus, _) = stage.expect("note vectors are complete");
            evaluate_replay(&corpus, &topics, &source)
                .err()
                .expect("missing query aborts evaluation")
        };
        assert!(error.to_string().contains(&sha256));
    }
    Ok(())
}

#[test]
fn recording_cannot_be_substituted_across_models_endpoints_or_splits() -> StudyResult<()> {
    let bytes = recording();
    let source = Replay::open(&bytes, Split::Development, CORPUS, None)?;
    assert!(Replay::open(&bytes, Split::Holdout, CORPUS, Some(&source.identity)).is_err());
    assert!(
        Replay::open(&bytes, Split::Development, "different-corpus", Some(&source.identity))
            .is_err()
    );
    let mut changed = source.identity.clone();
    changed.endpoint_fingerprint = ContentHash::blake3(b"different endpoint");
    assert!(Replay::open(&bytes, Split::Development, CORPUS, Some(&changed)).is_err());
    changed = source.identity.clone();
    changed.dimensions += 1;
    assert!(Replay::open(&bytes, Split::Development, CORPUS, Some(&changed)).is_err());
    changed = source.identity.clone();
    changed.model = "different model".into();
    assert!(Replay::open(&bytes, Split::Development, CORPUS, Some(&changed)).is_err());
    let mut malformed: Value = serde_json::from_slice(&bytes)?;
    let vector =
        malformed["vectors"].get_mut(digest(b"Quartz restore procedure")).expect("fixture vector");
    *vector = json!([1.0]);
    assert!(
        Replay::open(&serde_json::to_vec(&malformed)?, Split::Development, CORPUS, None).is_err()
    );
    Ok(())
}

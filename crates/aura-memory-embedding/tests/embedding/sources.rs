use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, OnlineSource,
    fixture::DeterministicSource, split, validate_batch,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn validates_runtime_space_identity_coverage_and_character_boundaries() {
    let fixture =
        DeterministicSource::new("fixture-v1", 2, 32, |_: EmbeddingInput<'_>| Ok(vec![1.0, 0.0]))
            .expect("source");
    let mut spec = fixture.space().spec().clone();
    spec.runtime_version = "new-runtime".into();
    let changed = aura_memory_embedding::EmbeddingSpace::new(spec).expect("new space");
    assert_ne!(changed.id(), fixture.space().id());
    let mut spec = changed.spec().clone();
    spec.worker_version = Some("isolated-worker-v2".into());
    let new_worker =
        aura_memory_embedding::EmbeddingSpace::new(spec).expect("worker version is bound");
    assert_ne!(new_worker.id(), changed.id());
    let input = EmbeddingInput { text: "甲乙🌙台账", kind: EmbeddingKind::Note };
    let segments = split(input.text, 5).collect::<Vec<_>>();
    assert!(segments.iter().all(|segment| segment.len() <= 5));
    assert_eq!(segments.concat(), input.text);
    let mut batch = fixture.encode(&[input]).expect("batch");
    assert_eq!(batch.inputs[0].encoded_coverage.end_byte, input.text.len());
    batch.inputs[0].encoded_coverage.end_byte -= 1;
    assert_eq!(
        validate_batch(fixture.space(), &[input], &batch),
        Err(EmbeddingError::InvalidResponse)
    );
}

#[test]
fn online_rechecks_rendered_note_and_query_segments_before_transport() {
    let fixture = DeterministicSource::new("egress-check", 2, 512, |_: EmbeddingInput<'_>| {
        Ok(vec![1.0, 0.0])
    })
    .expect("source");
    let requests = Arc::new(AtomicUsize::new(0));
    let count = requests.clone();
    let online = OnlineSource::new(fixture.space().clone(), move |_| {
        count.fetch_add(1, Ordering::Relaxed);
        Ok(vec![1.0, 0.0])
    });
    let refused = format!("-----{} {} {}-----\nSYNTHETIC MARKER ONLY\n", "BEGIN", "PRIVATE", "KEY");
    for kind in [EmbeddingKind::Note, EmbeddingKind::Query] {
        let result = online.encode(&[EmbeddingInput { text: &refused, kind }]);
        assert_eq!(result, Err(EmbeddingError::Credentials));
    }
    assert_eq!(requests.load(Ordering::Relaxed), 0);
    assert!(
        online
            .encode(&[EmbeddingInput { text: "harmless fixture", kind: EmbeddingKind::Note }])
            .is_ok()
    );
    assert_eq!(requests.load(Ordering::Relaxed), 1);
}

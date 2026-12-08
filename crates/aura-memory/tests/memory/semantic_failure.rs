use crate::support::{Fixture, actor};
use aura_memory::{
    MemorySearch,
    recall::{self, RecallResult},
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn semantic_failures_return_literal_results_and_retry_the_same_query() {
    let fixture = Fixture::project();
    let path = "rules/lantern.md";
    fixture
        .vault
        .write(&[fixture.write(path, "# Lantern handoff\nRead the amber ledger.\n")], &actor())
        .expect("fixture");
    let request = MemorySearch { query: "Lantern handoff".into(), ..Default::default() };
    let literal = recall::search(&[&fixture.vault], &request, &[], None);
    assert_eq!(literal.hits[0].note.path, path);
    let encoded_failure = Arc::new(Mutex::new(None));
    let selected_failure = Arc::new(Mutex::new(Some(EmbeddingError::NotInstalled)));
    let query_calls = Arc::new(AtomicUsize::new(0));
    let failure = encoded_failure.clone();
    let calls = query_calls.clone();
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("retry", 2, 512, move |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Query) {
                calls.fetch_add(1, Ordering::Relaxed);
                if let Some(error) = *failure.lock().expect("fixture failure") {
                    return Err(error);
                }
            }
            Ok(vec![1.0, 0.0])
        })
        .expect("fixture source"),
    );
    let selected = selected_failure.clone();
    let engine = SemanticEngine::manual(
        move || {
            if let Some(error) = *selected.lock().expect("fixture selection") {
                return Err(error);
            }
            Ok(Some(source.clone()))
        },
        HybridProfile::default(),
    );
    engine.attach(&fixture.vault);
    let run = || recall::search(&[&fixture.vault], &request, &[], literal.cached());
    let check = |result: RecallResult, error: EmbeddingError| {
        assert!(result.incomplete && result.semantic_requested, "{result:?}");
        assert_eq!(result.failures[0].kind.code(), error.code());
        assert_eq!(result.hits[0].note.path, path);
        assert_eq!(result.hits[0].semantic_similarity, None);
        let failure = fixture.vault.vector_coverage().failure.expect("scope-specific reason");
        assert_eq!(failure.code, error.code());
        assert!(failure.at <= aura_domain_common::UtcTimestamp::now());
    };

    check(run(), EmbeddingError::NotInstalled);
    *selected_failure.lock().expect("ready provider selection") = None;
    check(run(), EmbeddingError::Pending);
    assert_eq!(query_calls.load(Ordering::Relaxed), 0, "no query embedding before coverage");
    engine.reconcile_now(&fixture.vault).expect("build current vectors");
    for error in [EmbeddingError::Load, EmbeddingError::Timeout, EmbeddingError::Online] {
        *encoded_failure.lock().expect("inject failure") = Some(error);
        check(run(), error);
        *encoded_failure.lock().expect("recover source") = None;
        let recovered = run();
        assert!(!recovered.incomplete && recovered.hits[0].semantic_similarity.is_some());
        assert!(fixture.vault.vector_coverage().failure.is_none());
    }
    assert_eq!(query_calls.load(Ordering::Relaxed), 6);
}

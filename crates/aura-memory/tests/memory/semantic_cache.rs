use crate::support::{Fixture, actor};
use aura_memory::{
    MemorySearch, recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn complete_semantic_recall_reuses_verified_results_without_encoding_again() {
    let fixture = Fixture::project();
    let path = "rules/saffron.md";
    fixture
        .vault
        .write(&[fixture.write(path, "# Saffron status\nUse the ochre folder.\n")], &actor())
        .expect("fixture note");
    let queries = Arc::new(AtomicUsize::new(0));
    let count = Arc::clone(&queries);
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("cache", 2, 512, move |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Query) {
                count.fetch_add(1, Ordering::Relaxed);
            }
            Ok(vec![1.0, 0.0])
        })
        .expect("fixture source"),
    );
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("complete coverage");
    let query = MemorySearch { query: "Saffron status".into(), ..Default::default() };
    let first = recall::search(&[&fixture.vault], &query, &[], None);
    assert_eq!(first.hits[0].note.path, path);
    assert!(first.hits[0].semantic_similarity.is_some() && !first.incomplete);
    let next = recall::search(&[&fixture.vault], &query, &[], first.cached());
    assert_eq!(next.hits[0].note.path, path);
    assert!(next.hits[0].semantic_similarity.is_some() && !next.incomplete);
    assert_eq!(
        queries.load(Ordering::Relaxed),
        1,
        "the complete revision reused the cached evidence"
    );

    let lexical_revision = fixture.vault.recall_revision().expect("lexical cache version");
    fixture.vault.request_vector_rebuild().expect("rebuild requested");
    let pending = recall::search(&[&fixture.vault], &query, &[], first.cached());
    assert!(pending.incomplete && pending.cached().is_none());
    assert_eq!(pending.hits[0].semantic_similarity, None);
    assert_eq!(queries.load(Ordering::Relaxed), 1);

    engine.reconcile_now(&fixture.vault).expect("rebuilt coverage");
    assert_eq!(lexical_revision, fixture.vault.recall_revision().expect("same lexical revision"));
    let changed = recall::search(&[&fixture.vault], &query, &[], first.cached());
    assert_ne!(changed.vector_revision, first.vector_revision);
    assert!(changed.hits[0].semantic_similarity.is_some() && !changed.incomplete);
    assert_eq!(queries.load(Ordering::Relaxed), 2, "vector-only revision invalidates memo");
}

#[test]
fn long_mixed_query_keeps_semantic_recall_within_the_embedding_budget() {
    let fixture = Fixture::project();
    fixture
        .vault
        .write(&[fixture.write("rules/saffron.md", "# Saffron\nUse ochre.\n")], &actor())
        .expect("fixture note");
    struct TokenBounded(Arc<dyn EmbeddingSource>);
    impl EmbeddingSource for TokenBounded {
        fn space(&self) -> &aura_memory_embedding::EmbeddingSpace {
            self.0.space()
        }
        fn encode(
            &self,
            inputs: &[EmbeddingInput<'_>],
        ) -> Result<aura_memory_embedding::EmbeddingBatch, EmbeddingError> {
            let mut batch = self.0.encode(inputs)?;
            for (input, encoded) in inputs.iter().zip(&mut batch.inputs) {
                if matches!(input.kind, EmbeddingKind::Query) && input.text.len() > 100 {
                    encoded.encoded_coverage.end_byte = input.text.floor_char_boundary(100);
                    encoded.truncated = true;
                }
            }
            Ok(batch)
        }
    }
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("mixed", 2, 128, |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Query) {
                if input.text.len() > 128 {
                    return Err(EmbeddingError::InputLimit);
                }
                assert!(input.text.starts_with("Saffron"));
                assert!(input.text.contains("归档"));
            }
            Ok(vec![1.0, 0.0])
        })
        .expect("bounded fixture"),
    );
    let source: Arc<dyn EmbeddingSource> = Arc::new(TokenBounded(source));
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("indexed notes");
    let query = MemorySearch {
        query: format!("Saffron {}\n归档 {}", "文件".repeat(150), "hint ".repeat(100)),
        ..Default::default()
    };
    let recalled = recall::search(&[&fixture.vault], &query, &[], None);
    assert!(!recalled.incomplete && recalled.hits[0].semantic_similarity.is_some());
}

#[test]
fn an_uncovered_note_keeps_the_vault_from_memoizing_hybrid_recall() {
    let fixture = Fixture::project();
    fixture
        .vault
        .write(
            &[
                fixture.write("rules/caption.md", "# Flint survey\nKeep the blue marker.\n"),
                fixture
                    .write("rules/long-form.md", "# Flint survey archive\nUnsupported fragment.\n"),
            ],
            &actor(),
        )
        .expect("both Markdown notes");
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("coverage", 2, 512, |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Note)
                && input.text.contains("Unsupported fragment")
            {
                return Err(EmbeddingError::InputLimit);
            }
            Ok(vec![1.0, 0.0])
        })
        .expect("fixture source"),
    );
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("settled background work");
    let coverage = fixture.vault.vector_coverage();
    assert_eq!((coverage.covered, coverage.withheld), (1, 1));
    assert!(!coverage.pending);

    let query = MemorySearch { query: "Flint survey".into(), ..Default::default() };
    let recalled = recall::search(&[&fixture.vault], &query, &[], None);
    assert!(recalled.hits.iter().any(|hit| hit.semantic_similarity.is_some()));
    assert!(recalled.cached().is_none());
}

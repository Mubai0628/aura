use crate::support::{Fixture, actor};
use aura_memory::{
    MemorySearch, Vault, recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{EmbeddingInput, EmbeddingSource, fixture::DeterministicSource};
use std::sync::Arc;

#[test]
fn automatic_recall_finds_evidence_without_shared_words() {
    const NOTE: &str = "rules/recovery.md";
    let fixture = Fixture::project();
    fixture
        .vault
        .write(
            &[fixture.write(
                NOTE,
                "# Deployment rollback\nRevert faulty rollouts to the most recent verified build.\n",
            )],
            &actor(),
        )
        .expect("write the rollback rule");
    assert!(recalled_paths(&fixture.vault, "Deployment rollback").iter().any(|path| path == NOTE));

    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("deployment", 2, 512, |input: EmbeddingInput<'_>| {
            Ok(
                if input.text.contains("Deployment rollback")
                    || input.text.contains("undo a bad release")
                {
                    vec![1.0, 0.0]
                } else {
                    vec![0.0, 1.0]
                },
            )
        })
        .expect("embedding space"),
    );
    let engine = SemanticEngine::new(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("deterministic vectors");
    let paths = recalled_paths(&fixture.vault, "How can we undo a bad release?");
    assert!(paths.iter().any(|path| path == NOTE), "paraphrase lost {NOTE}: {paths:?}");
}

fn recalled_paths(vault: &Vault, query: &str) -> Vec<String> {
    let request = MemorySearch { query: query.into(), limit: Some(3), ..Default::default() };
    let result = recall::search(&[vault], &request, &[], None);
    assert!(!result.incomplete && result.failures.is_empty(), "{result:?}");
    result.hits.into_iter().map(|hit| hit.note.path).collect()
}

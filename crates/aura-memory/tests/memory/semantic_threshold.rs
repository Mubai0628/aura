use crate::support::{Fixture, actor};
use aura_memory::{
    MemorySearch, recall,
    semantic::{HybridProfile, SegmentAggregation, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::Arc;

#[test]
fn segment_aggregation_can_be_switched_without_allowing_weak_or_out_of_scope_hits() {
    for (aggregation, expected) in
        [(SegmentAggregation::Maximum, 1), (SegmentAggregation::MeanVector, 0)]
    {
        let project = Fixture::project();
        let outside = Fixture::project();
        for (fixture, name) in [(&project, "current"), (&outside, "external")] {
            fixture
                .vault
                .write(
                    &[
                        fixture.write(
                            &format!("rules/{name}.md"),
                            "# segment marker\n\nA separate section continues.\n",
                        ),
                        fixture
                            .write(&format!("rules/{name}-weak.md"), "# irrelevant amber record\n"),
                    ],
                    &actor(),
                )
                .expect("note with two sections");
        }
        let source: Arc<dyn EmbeddingSource> = Arc::new(
            DeterministicSource::new("segments-of-32", 2, 32, |input: EmbeddingInput<'_>| {
                if matches!(input.kind, EmbeddingKind::Query)
                    || input.text.contains("segment marker")
                {
                    Ok(vec![1.0, 0.0])
                } else if input.text.contains("irrelevant") {
                    Ok(vec![0.65, 0.76])
                } else {
                    Ok(vec![0.0, 1.0])
                }
            })
            .expect("space"),
        );
        let engine = SemanticEngine::manual(
            move || Ok(Some(source.clone())),
            HybridProfile { aggregation, ..Default::default() },
        );
        for fixture in [&project, &outside] {
            engine.attach(&fixture.vault);
            engine.reconcile_now(&fixture.vault).expect("prepared notes");
        }
        let request = MemorySearch { query: "cobalt comparison".into(), ..Default::default() };
        let result = recall::search(&[&project.vault], &request, &[], None);
        assert!(!result.incomplete, "{:?}", result.failures);
        assert_eq!(result.hits.len(), expected);
        if let Some(hit) = result.hits.first() {
            assert_eq!(hit.vault_id, project.vault.identity());
            assert_eq!(hit.note.path, "rules/current.md");
            assert_eq!(hit.semantic_similarity, Some(1.0));
        }
    }
}

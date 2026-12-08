use crate::support::{Fixture, actor};
use aura_memory::semantic::{HybridProfile, SemanticEngine};
use aura_memory_embedding::{
    EmbeddingInput, EmbeddingSource, OnlineSource, fixture::DeterministicSource,
};
use std::sync::{
    Arc,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn a_later_remote_batch_checks_its_source_note_after_an_external_change() {
    let fixture = Fixture::project();
    let paths = ["rules/amber.md", "rules/indigo.md"];
    let writes = paths.iter().map(|path| fixture.write(path, path)).collect::<Vec<_>>();
    fixture.vault.write(&writes, &actor()).expect("initial notes");
    let calls = Arc::new(AtomicUsize::new(0));
    let sent = Arc::clone(&calls);
    let dir = fixture.root.clone();
    let template =
        DeterministicSource::new("source-check", 2, 512, |_: EmbeddingInput<'_>| Ok(vec![1., 0.]))
            .expect("fixture space");
    let source: Arc<dyn EmbeddingSource> =
        Arc::new(OnlineSource::new(template.space().clone(), move |_| {
            if sent.fetch_add(1, Ordering::SeqCst) == 0 {
                for path in paths {
                    let file = dir.join(path);
                    let text = std::fs::read_to_string(&file).expect("original document");
                    std::fs::write(file, text + "\nThe source was edited.").expect("external edit");
                }
            }
            Ok(vec![1., 0.])
        }));
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    assert!(engine.reconcile_now(&fixture.vault).is_err(), "stale backfill was accepted");
    assert_eq!(calls.load(Ordering::SeqCst), 1, "stale source reached the second send");
}

use crate::support::{Fixture, actor};
use aura_domain_common::WorkspacePath;
use aura_memory::{
    MemorySearch, Vault, recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::Arc;

#[test]
fn notes_with_current_vectors_stay_semantic_while_others_are_pending() {
    let fixture = Fixture::project();
    let edited = "rules/copper.md";
    let kept = "rules/slate.md";
    let added = "rules/pewter.md";
    fixture
        .vault
        .write(
            &[
                fixture.write(edited, "# Copper notebook\nA cerulean stamp is accepted.\n"),
                fixture.write(kept, "# Slate drawer\nThe amber seal is kept.\n"),
            ],
            &actor(),
        )
        .expect("initial notes");
    let source: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("partial", 2, 512, |input: EmbeddingInput<'_>| {
            let second = input.text.contains("amber") || input.text.contains("golden");
            Ok(if second { vec![0.0, 1.0] } else { vec![1.0, 0.0] })
        })
        .expect("fixture source"),
    );
    let engine = SemanticEngine::manual(move || Ok(Some(source.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("vectors for both notes");
    assert_eq!(semantic_paths(&fixture.vault, "azure approval").1, [edited]);
    assert_eq!(semantic_paths(&fixture.vault, "golden approval").1, [kept]);

    let path = WorkspacePath::parse(edited).expect("note path");
    let current = fixture.vault.read_path(&path).expect("current note");
    let mut edit = fixture.write(edited, "# Copper notebook\nAn amber stamp is accepted.\n");
    edit.note = current.note;
    edit.note.body = "# Copper notebook\nAn amber stamp is accepted.\n".into();
    edit.expected_hash = Some(current.hash);
    fixture
        .vault
        .write(
            &[edit, fixture.write(added, "# Pewter tray\nAn azure ribbon is filed.\n")],
            &actor(),
        )
        .expect("edit one note and add another before vectors catch up");

    // The edited note's stored vector belongs to its old revision and the new note has none
    // yet, so neither is a semantic hit. The unchanged note still is, and the result says
    // the Vault is pending so it is not cached.
    let (pending, azure) = semantic_paths(&fixture.vault, "azure approval");
    assert!(pending.incomplete);
    assert_eq!(pending.failures[0].kind.code(), EmbeddingError::Pending.code());
    assert!(azure.is_empty(), "{azure:?}");
    assert_eq!(semantic_paths(&fixture.vault, "golden approval").1, [kept]);

    engine.reconcile_now(&fixture.vault).expect("vectors catch up");
    let (complete, azure) = semantic_paths(&fixture.vault, "azure approval");
    assert!(!complete.incomplete, "{complete:?}");
    assert_eq!(azure, [added]);
    let mut golden = semantic_paths(&fixture.vault, "golden approval").1;
    golden.sort();
    assert_eq!(golden, [edited, kept]);
}

fn semantic_paths(vault: &Vault, query: &str) -> (recall::RecallResult, Vec<String>) {
    let result = recall::search(
        &[vault],
        &MemorySearch { query: query.into(), ..Default::default() },
        &[],
        None,
    );
    let paths = result
        .hits
        .iter()
        .filter(|hit| hit.semantic_similarity.is_some())
        .map(|hit| hit.note.path.clone())
        .collect();
    (result, paths)
}

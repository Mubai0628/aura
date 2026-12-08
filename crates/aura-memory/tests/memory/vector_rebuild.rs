use crate::support::{Fixture, actor};
use aura_memory::{
    MemorySearch, Vault, recall,
    semantic::{HybridProfile, SemanticEngine},
};
use aura_memory_embedding::{
    EmbeddingInput, EmbeddingKind, EmbeddingSource, fixture::DeterministicSource,
};
use std::sync::{
    Arc, Mutex,
    atomic::{AtomicUsize, Ordering},
};

#[test]
fn body_edits_space_changes_and_missing_vector_files_rebuild_only_current_vectors() {
    let fixture = Fixture::project();
    let path = "rules/cerulean.md";
    let mut write = fixture.write(path, "# Copper notebook\nA cerulean stamp is accepted.\n");
    fixture.vault.write(&[write.clone()], &actor()).expect("write initial note");

    let notes = Arc::new(AtomicUsize::new(0));
    let first = source("source-one", 2, notes.clone());
    let selected = Arc::new(Mutex::new(first.clone()));
    let choice = selected.clone();
    let engine = SemanticEngine::manual(
        move || Ok(Some(choice.lock().expect("selection").clone())),
        HybridProfile::default(),
    );
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("initial vectors");
    assert_eq!(notes.load(Ordering::Relaxed), 1);
    assert_eq!(fixture.vault.vector_coverage().covered, 1);
    assert_eq!(semantic_paths(&fixture.vault, "azure approval"), [path]);
    let vector_file = fixture.vault.vector_path();
    assert!(vector_file.is_file() && !vector_file.starts_with(&fixture.root));

    let original = fixture.vault.read_path(&write.path).expect("current note");
    write.expected_hash = Some(original.hash);
    write.note = original.note;
    write.note.body = "# Copper notebook\nAn amber stamp is accepted.\n".into();
    fixture.vault.write(&[write], &actor()).expect("edit");
    assert!(semantic_paths(&fixture.vault, "azure approval").is_empty());
    engine.reconcile_now(&fixture.vault).expect("changed vectors");
    assert_eq!(notes.load(Ordering::Relaxed), 2);
    assert!(semantic_paths(&fixture.vault, "azure approval").is_empty());
    assert_eq!(semantic_paths(&fixture.vault, "golden approval"), [path]);

    let second = source("source-two", 3, notes.clone());
    *selected.lock().expect("selection") = second.clone();
    engine.settings_changed();
    assert!(fixture.vault.vector_coverage().pending);
    assert!(semantic_paths(&fixture.vault, "golden approval").is_empty());
    engine.reconcile_now(&fixture.vault).expect("new space");
    let coverage = fixture.vault.vector_coverage();
    assert_eq!(coverage.space_id.as_ref(), Some(second.space().id()));
    assert_ne!(coverage.space_id.as_ref(), Some(first.space().id()));
    assert_eq!(notes.load(Ordering::Relaxed), 3);
    assert_eq!(semantic_paths(&fixture.vault, "golden approval"), [path]);

    std::fs::remove_file(&vector_file).expect("only derived vectors removed");
    assert!(fixture.vault.vector_coverage().pending);
    assert!(semantic_paths(&fixture.vault, "golden approval").is_empty());
    engine.reconcile_now(&fixture.vault).expect("rebuild after loss");
    assert_eq!(notes.load(Ordering::Relaxed), 4);
    assert_eq!(semantic_paths(&fixture.vault, "golden approval"), [path]);
    assert!(fixture.root.join(path).is_file());

    fixture.vault.request_vector_rebuild().expect("settings rebuild");
    assert!(fixture.vault.vector_coverage().pending);
    // Vectors due to be discarded do not rank, even though the note itself is unchanged.
    assert!(semantic_paths(&fixture.vault, "golden approval").is_empty());
    engine.reconcile_now(&fixture.vault).expect("user rebuild finishes");
    assert_eq!(notes.load(Ordering::Relaxed), 5);
    assert_eq!(semantic_paths(&fixture.vault, "golden approval"), [path]);

    let _watcher =
        aura_memory::VaultWatcher::start(&fixture.vault).expect("external edits are watched");
    let revision = fixture.vault.recall_revision().expect("literal revision");
    let relative = aura_domain_common::WorkspacePath::parse(path).expect("relative note path");
    let mut note = fixture.vault.read_path(&relative).expect("existing Markdown").note;
    note.body = "# Copper notebook\nA cerulean stamp is accepted again.\n".into();
    std::fs::write(
        fixture.root.join(path),
        aura_memory::render(&note).expect("same note with new body"),
    )
    .expect("external edit");
    let start = std::time::Instant::now();
    while !fixture.vault.recall_revision().is_ok_and(|current| current != revision) {
        assert!(
            start.elapsed() < std::time::Duration::from_secs(5),
            "watcher did not refresh the note"
        );
        std::thread::sleep(std::time::Duration::from_millis(30));
    }
    assert!(semantic_paths(&fixture.vault, "golden approval").is_empty());
    engine.reconcile_now(&fixture.vault).expect("vector refresh after watcher journalled the edit");
    assert_eq!(notes.load(Ordering::Relaxed), 6);
    assert_eq!(semantic_paths(&fixture.vault, "azure approval"), [path]);
}

#[test]
fn long_note_finishes_across_bounded_background_transactions() {
    let fixture = Fixture::project();
    let body = (0..400).map(|n| format!("Cobalt parcel {n:03}.\n")).collect::<String>();
    fixture.vault.write(&[fixture.write("rules/segment.md", &body)], &actor()).expect("long note");
    let calls = Arc::new(AtomicUsize::new(0));
    let count = calls.clone();
    let encoder: Arc<dyn EmbeddingSource> = Arc::new(
        DeterministicSource::new("bounded-backfill", 2, 19, move |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Note) {
                count.fetch_add(1, Ordering::Relaxed);
            }
            Ok(vec![1.0, 0.0])
        })
        .expect("package-shaped fixture"),
    );
    let engine =
        SemanticEngine::manual(move || Ok(Some(encoder.clone())), HybridProfile::default());
    engine.attach(&fixture.vault);
    engine.reconcile_now(&fixture.vault).expect("all batches settle");
    assert!(calls.load(Ordering::Relaxed) > 256);
    let coverage = fixture.vault.vector_coverage();
    assert_eq!(coverage.covered, 1);
    assert!(!coverage.pending, "{coverage:?}");
    assert_eq!(semantic_paths(&fixture.vault, "Azure box"), ["rules/segment.md"]);
}

fn source(revision: &str, dimensions: usize, notes: Arc<AtomicUsize>) -> Arc<dyn EmbeddingSource> {
    Arc::new(
        DeterministicSource::new(revision, dimensions, 512, move |input: EmbeddingInput<'_>| {
            if matches!(input.kind, EmbeddingKind::Note) {
                notes.fetch_add(1, Ordering::Relaxed);
            }
            let mut vector = vec![0.0; dimensions];
            let second = input.text.contains("amber") || input.text.contains("golden");
            vector[usize::from(second)] = 1.0;
            Ok(vector)
        })
        .expect("synthetic version"),
    )
}

fn semantic_paths(vault: &Vault, query: &str) -> Vec<String> {
    recall::search(&[vault], &MemorySearch { query: query.into(), ..Default::default() }, &[], None)
        .hits
        .into_iter()
        .filter(|hit| hit.semantic_similarity.is_some())
        .map(|hit| hit.note.path)
        .collect()
}

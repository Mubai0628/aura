use super::*;
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, Vault, VaultRoots, render};
use std::{fs, time::Instant};

const SAMPLES: usize = 20;
const EXPECTED_STANDING_LIMIT: usize = 12;

#[test]
fn measure_personal_and_standing_layers_at_two_vault_sizes() {
    for size in [1_000, 10_000] {
        measure(size);
    }
}

fn measure(size: usize) {
    let temp = tempfile::tempdir().expect("isolated timing fixture");
    let data = temp.path().join("personal");
    fs::create_dir(&data).expect("data root");
    fs::write(data.join("AGENTS.md"), "Prefer the amber quill for fixture reviews.\n")
        .expect("personal instructions");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("project") };
    let root = VaultRoots::project(&workspace.root);
    fs::create_dir_all(&root).expect("Vault");
    let limit = EXPECTED_STANDING_LIMIT;
    let large_notes = (limit + 1)..(limit + 11);
    for ordinal in 0..size {
        let metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
        let paragraph = if large_notes.contains(&ordinal) {
            "Synthetic field ledger entry. ".repeat(120)
        } else {
            "Use the blue drawer for the fixture.".to_owned()
        };
        let body = format!("# Fixture {ordinal}\n{paragraph}\n");
        fs::write(
            root.join(path(ordinal)),
            render(&MemoryDocument { metadata, body }).expect("Markdown"),
        )
        .expect("synthetic note");
    }
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = service.vault(MemoryScope::Project, &workspace).expect("warmed Vault");
    for (case, marked, removed, added, body_overflow) in [
        ("none", 0, 0..0, 0..0, false),
        ("ten", 10, 0..0, 0..10, false),
        ("count_limit", limit, 0..0, 10..limit, false),
        ("count_overflow", limit + 1, 0..0, limit..(limit + 1), false),
        ("overflow", large_notes.len(), 0..(limit + 1), large_notes, true),
    ] {
        set_standing(&vault, removed, false);
        set_standing(&vault, added, true);
        let count = marked.min(limit);
        let omitted = marked - count;
        let assemble =
            || load_layers(&data, &service, Some(&workspace), Revision::new(1)).around(Vec::new());
        assert_layers(&assemble(), count, omitted, body_overflow);
        let mut samples = [0.0; SAMPLES];
        for elapsed in &mut samples {
            let started = Instant::now();
            let layers = std::hint::black_box(assemble());
            *elapsed = started.elapsed().as_secs_f64() * 1_000.0;
            assert_layers(&layers, count, omitted, body_overflow);
        }
        samples.sort_by(f64::total_cmp);
        println!(
            "standing_assembly size={size} case={case} standing={count} samples={SAMPLES} p50_ms={:.3} p95_ms={:.3} marked={marked}",
            samples[(SAMPLES * 50).div_ceil(100) - 1],
            samples[(SAMPLES * 95).div_ceil(100) - 1]
        );
    }
}

fn assert_layers(layers: &[ContextFragment], count: usize, omitted: usize, body_overflow: bool) {
    assert_eq!(layers.len(), if count == 0 { 1 } else { 2 });
    assert!(layers[0].content.contains("amber quill"));
    if let Some(standing) = layers.get(1) {
        assert_eq!(
            standing.content.matches("- project ").count(),
            count,
            "standing layer begins with {:?}",
            standing.content.lines().next(),
        );
        assert_eq!(standing.content.contains("memory.read"), body_overflow);
        if omitted == 0 {
            assert!(!standing.content.contains("The standing-note limit left"));
        } else {
            assert!(standing.content.contains(&format!(
                "The standing-note limit left {omitted} additional marked entries out of this step."
            )));
        }
    }
}

fn set_standing(vault: &Vault, range: std::ops::Range<usize>, enabled: bool) {
    for ordinal in range {
        let path = WorkspacePath::parse(path(ordinal)).expect("fixture path");
        let read = vault.read_path(&path).expect("fixture note");
        vault
            .set_standing(read.note.metadata.id, &read.hash, enabled)
            .expect("set a standing flag through the writer");
    }
}

fn path(ordinal: usize) -> String {
    format!("fixture-{ordinal:05}.md")
}

use aura_domain_common::{UtcTimestamp, WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryResult, MemoryScope, MemoryStatus, MemoryWrite, Vault,
    VaultScope, WriteActor,
};

type Candidate = (String, String, MemoryStatus, String);

fn selection(vault: &Vault, query: &str) -> MemoryResult<Vec<Candidate>> {
    Ok(vault
        .maintenance_candidates(query)?
        .into_iter()
        .map(|candidate| (candidate.path, candidate.hash, candidate.status, candidate.body))
        .collect())
}

#[test]
fn maintenance_candidates_include_older_relevant_notes_and_three_recents() {
    let temp = tempfile::tempdir().expect("TEMP");
    let root = temp.path().join("vault");
    let vault = Vault::open(
        root,
        VaultScope::Project { workspace_id: WorkspaceId::new() },
        &temp.path().join("cache/vault.db"),
    )
    .expect("isolated Vault");
    let base: UtcTimestamp = "2026-09-01T00:00:00Z".parse().expect("fixture date");
    let writes = (0..20)
        .map(|ordinal| {
            let path = WorkspacePath::parse(format!("facts/entry-{ordinal:02}.md")).expect("path");
            let mut metadata = MemoryMetadata::new(MemoryScope::Project, "facts".into());
            metadata.updated_at =
                UtcTimestamp::from_value(base.value() + time::Duration::seconds(ordinal));
            let body = if ordinal < 9 {
                format!("# Harborphrase {ordinal}\n{}\n", "锚".repeat(1100))
            } else {
                format!("# unrelated report {ordinal}\nOrdinary reading.\n")
            };
            MemoryWrite { path, note: MemoryDocument { metadata, body }, expected_hash: None }
        })
        .collect::<Vec<_>>();
    let hashes = vault.write(&writes, &WriteActor::default()).expect("fixture notes");
    let candidates = selection(&vault, "Harborphrase").expect("bounded candidates");
    let relevant = candidates.iter().filter(|item| item.3.contains("Harborphrase")).count();
    assert_eq!(relevant, 8, "the task must find its older notes");
    assert_eq!(candidates.len(), 11);
    for (ordinal, hash) in hashes.iter().enumerate().skip(17) {
        assert!(candidates.iter().any(|item| item.0 == format!("facts/entry-{ordinal:02}.md")
            && &item.1 == hash
            && item.2 == MemoryStatus::Active));
    }
    assert!(candidates.iter().all(|item| item.3.chars().count() <= 1000));
}

use aura_domain_common::{MemoryId, WorkspaceId, WorkspacePath};
use aura_fs_tools::vault::{VaultChange, VaultFileError, VaultFileSystem};
use aura_memory::{
    MemoryDocument, MemoryHistory, MemoryMetadata, MemoryScope, Vault, VaultScope, render,
};
use std::{fs, path::Path};

#[test]
fn first_open_segments_large_external_history_without_duplicating_it_on_reopen() {
    const NOTE_COUNT: usize = 969;
    let temp = tempfile::tempdir().expect("history fixture TEMP");
    let root = temp.path().join("workspace/.memories");
    let cache = temp.path().join("cache/memory.db");
    let history = cache.with_file_name("memory.records").join("history");
    let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
    fs::create_dir_all(&root).expect("temporary Vault");
    // Four-byte characters fill each stored title to the 200-character limit.
    let title = "𠮷".repeat(200);
    let paths = (0..NOTE_COUNT)
        .map(|ordinal| {
            let path = format!("external-{ordinal:04}.md");
            let document = MemoryDocument {
                metadata: MemoryMetadata::new(MemoryScope::Project, "facts".into()),
                body: format!("# {title}\nOutside Aura.\n"),
            };
            fs::write(root.join(&path), render(&document).expect("valid note"))
                .expect("external note");
            path
        })
        .collect::<Vec<_>>();

    assert!(!cache.exists(), "the index must not exist before the first open");
    let vault = Vault::open(root.clone(), scope, &cache)
        .unwrap_or_else(|error| panic!("first open with {NOTE_COUNT} external notes: {error:?}"));
    assert_eq!(vault.status().expect("index status").valid, NOTE_COUNT as u64);
    assert_eq!(created_paths(&history), paths);
    drop(vault);

    // Replaying a committed journal must recognize a record in an earlier segment.
    let oldest = fs::read_dir(&history)
        .expect("history")
        .map(|file| file.expect("segment").path())
        .min()
        .expect("first segment");
    let first: Vec<MemoryHistory> =
        serde_json::from_slice(&fs::read(oldest).expect("segment bytes")).expect("first records");
    let batch = MemoryId::new().to_string();
    let pending = history.parent().expect("record root").join("pending");
    fs::create_dir_all(&pending).expect("journal directory");
    let journal = pending.join(format!("{batch}.json"));
    fs::write(
        &journal,
        serde_json::to_vec(&serde_json::json!({
            "schema_version": 1, "batch": batch, "committed": true,
            "entries": [], "history": [&first[0], &first[0]]
        }))
        .expect("committed journal"),
    )
    .expect("seed replay");

    let reopened = Vault::open(root, scope, &cache).expect("reopen the indexed Vault");
    assert_eq!(reopened.status().expect("reopened index status").valid, NOTE_COUNT as u64);
    assert_eq!(created_paths(&history), paths, "the reopen recorded additional history");
    assert!(!journal.exists(), "the committed journal was settled");
}

#[test]
fn oversized_publication_reports_the_file_size_limit() {
    let temp = tempfile::tempdir().expect("history fixture TEMP");
    let fs = VaultFileSystem::new(temp.path().to_owned()).expect("isolated files");
    let error = fs
        .apply(&[VaultChange {
            path: WorkspacePath::parse("history/oversized.json").expect("history path"),
            expected_hash: None,
            bytes: Some(vec![b' '; 1_048_577]),
        }])
        .expect_err("oversized file must fail");
    assert!(!matches!(error, VaultFileError::UnsafePath), "{error}");
    assert!(error.to_string().contains("1048576"), "{error}");
    assert!(!temp.path().join("history").exists());
}

fn created_paths(history: &Path) -> Vec<String> {
    let mut paths = vec![];
    let mut segments = 0;
    for segment in fs::read_dir(history).expect("history directory") {
        let path = segment.expect("history segment").path();
        if path.extension().is_none_or(|extension| extension != "json") {
            continue;
        }
        let bytes = fs::read(&path).expect("persisted history segment");
        assert!(bytes.len() <= 1_048_576, "history segment exceeds 1 MiB: {path:?}");
        let history: Vec<MemoryHistory> = serde_json::from_slice(&bytes).expect("history records");
        for record in history {
            assert_eq!(record.action, "external_create");
            paths.push(record.path);
        }
        segments += 1;
    }
    assert!(segments > 1, "the first import requires more than one history segment");
    paths.sort_unstable();
    paths
}

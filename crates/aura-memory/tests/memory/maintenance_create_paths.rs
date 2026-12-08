use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryMaintenanceOutput, MemoryScope, MemoryService, MemoryWorkspace, VaultRoots, WriteActor,
};
use serde_json::{Value, json};

fn proposal(path: &str, body: &str) -> Value {
    json!({"action":"create","scope":"project","path":path,"content":{
        "category":"rules","body":body,"basis":"Verified fixture evidence"
    }})
}

fn output(candidates: Vec<Value>) -> MemoryMaintenanceOutput {
    serde_json::from_value(json!({"schema_version":1,"candidates":candidates,"events":[]}))
        .expect("valid scripted proposals")
}

#[test]
fn occupied_create_paths_preserve_existing_bytes_and_the_rest_of_the_batch() {
    let temp = tempfile::tempdir().expect("TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    std::fs::create_dir(&workspace.root).expect("workspace");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let actor = WriteActor::default();
    let base = "rules/title.md";
    let reserved = "rules/title-2.md";
    let original = "The earlier convention remains a separate note.";
    let first = output(vec![proposal(base, original), proposal(reserved, "Existing variant.")]);
    service
        .apply_maintenance(&first, &workspace, &actor, "first", 30, || true)
        .expect("original notes");
    let vault = service.vault(MemoryScope::Project, &workspace).expect("project Vault");
    let read = |path| vault.read_path(&WorkspacePath::parse(path).expect("note path"));
    let before = read(base).expect("original path");
    let before_reserved = read(reserved).expect("occupied suffix");

    let batch = output(vec![
        proposal("rules/title.MD", "Distinct rule for the newer report."),
        proposal(base, "Distinct rule for the next review."),
        proposal("rules/unrelated.md", "An independent instruction."),
        proposal(base, original),
        proposal(base, "Distinct rule for the next review."),
    ]);
    let saved = service
        .apply_maintenance(&batch, &workspace, &actor, "collision", 30, || true)
        .expect("numbered paths keep the valid batch");

    assert_eq!((saved.created, saved.ignored), (3, 2));
    assert_eq!(read(base).expect("original note").hash, before.hash);
    assert_eq!(read(reserved).expect("occupied suffix").hash, before_reserved.hash);
    assert_eq!(
        read("rules/title-3.md").expect("first free suffix").note.body,
        "Distinct rule for the newer report."
    );
    assert_eq!(
        read("rules/title-4.md").expect("already planned suffix is skipped").note.body,
        "Distinct rule for the next review."
    );
    assert!(read("rules/unrelated.md").is_ok());
    assert!(read("rules/title-5.md").is_err());

    let invalid = output(vec![proposal("README.md", "A layout file is a prohibited target.")]);
    assert!(
        service.apply_maintenance(&invalid, &workspace, &actor, "layout", 30, || true).is_err()
    );
    assert!(read("README-2.md").is_err());
}

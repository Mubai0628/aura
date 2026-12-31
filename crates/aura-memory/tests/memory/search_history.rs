use crate::support::actor;
use aura_domain_common::WorkspaceId;
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryStatus, MemoryWorkspace,
    VaultRoots, WriteActor, render,
};
use serde_json::{Value, json};

#[test]
fn explicit_history_search_only_references_verified_replacements() {
    let temp = tempfile::tempdir().expect("TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    std::fs::create_dir(&workspace.root).expect("workspace");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let writer = WriteActor { session_id: Some(aura_domain_common::SessionId::new()), ..actor() };
    let invoke = |name: &str, args: Value| {
        service.invoke(name, &args, &workspace, &writer).expect("memory tool")
    };
    let create = |path: &str, body: &str, supersedes_ids: Vec<Value>| {
        invoke(
            "memory.create",
            json!({"scope":"project","items":[{
                "path":path,"category":"rules","body":body,"supersedes_ids":supersedes_ids
            }]}),
        )["entries"][0]
            .clone()
    };
    let old = create("rules/a.md", "# Cobalt initial practice\n", vec![]);
    let new = create(
        "rules/b.md",
        "# Amber verified successor\nPrivate excerpt of the replacement.",
        vec![old["id"].clone()],
    );
    let find_old = || {
        invoke("memory.search", json!({"scope":"project","queries":[{"fields":["body"],"query":"cobalt","status":"superseded"}]}))
            ["results"][0]["hits"][0]
            .clone()
    };
    let default = invoke(
        "memory.search",
        json!({"scope":"project","queries":[{"fields":["body"],"query":"cobalt"}]}),
    );
    assert_eq!(default["results"][0]["hits"], json!([]));
    let result = find_old();
    assert_eq!(result["metadata"]["status"], "superseded");
    assert_eq!(
        result["superseded_by"],
        json!([{
            "id":new["id"], "path":"rules/b.md", "title":"Amber verified successor",
            "version":new["hash"], "status":"active"
        }])
    );
    let active = invoke(
        "memory.search",
        json!({"scope":"project","queries":[{"fields":["body"],"query":"amber","status":"active"}]}),
    );
    assert!(active["results"][0]["hits"][0].get("superseded_by").is_none());

    let target = json!({"kind":"path","scope":"project","path":"rules/b.md"});
    invoke("memory.forget", json!({"scope":"project","targets":[{"kind":"id","id":new["id"]}]}));
    let replacement = find_old()["superseded_by"][0].clone();
    assert!(replacement.is_null() || replacement["status"] == "forgotten");
    let current = invoke("memory.read", json!({"target":target}));
    invoke(
        "memory.delete",
        json!({"scope":"project","items":[{
            "target":{"kind":"id","id":new["id"]},"expected_hash":current["hash"]
        }]}),
    );
    let result = find_old();
    assert_eq!(result["metadata"]["status"], "superseded");
    assert!(result.get("superseded_by").is_none());
}

#[test]
fn a_historical_result_withholds_the_identity_of_a_sensitive_replacement() {
    let temp = tempfile::tempdir().expect("isolated workspace");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("project") };
    std::fs::create_dir(&workspace.root).expect("workspace");
    let global = temp.path().join("global");
    std::fs::create_dir(&global).expect("isolated Vault");
    let mut old = MemoryMetadata::new(MemoryScope::Global, "rule".into());
    old.status = MemoryStatus::Superseded;
    let mut successor = MemoryMetadata::new(MemoryScope::Global, "rule".into());
    successor.supersedes_ids.push(old.id);
    let marker = ["ghp_", &"f0XQ91vZ".repeat(5)].concat();
    // Both revisions must already be indexed when a stable history result is requested.
    for (name, metadata, body) in [
        ("old.md", old, "# Mauve convention".to_owned()),
        ("revised.md", successor, format!("# Amber convention\n{marker}")),
    ] {
        let bytes = render(&MemoryDocument { metadata, body }).expect("synthetic Markdown");
        std::fs::write(global.join(name), bytes).expect("fixture");
    }
    let service = MemoryService::new(VaultRoots::new(global, temp.path().join("cache")));
    let writer = aura_memory::WriteActor {
        session_id: Some(aura_domain_common::SessionId::new()),
        ..actor()
    };
    let result = service
        .invoke_native(
            "memory.search",
            &json!({"scope":"global","queries":[{"fields":["body"],"query":"mauve","status":"superseded"}]}),
            &workspace,
            &writer,
        )
        .expect("history search");
    assert_eq!(result["results"][0]["incomplete"], false);
    assert_eq!(result["results"][0]["hits"].as_array().expect("source matches").len(), 1);
    assert_eq!(result["results"][0]["hits"][0]["path"], "old.md");
    assert!(result["results"][0]["hits"][0].get("superseded_by").is_none());
    assert_eq!(result["results"][0]["withheld_for_credentials"], 1);
    assert!(!result.to_string().contains("revised.md"));
}

use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::*;
use serde_json::json;

const TOPIC: &str = "conventions/monthly-report-title.md";

/// A correction names the topic it corrects, so the replacement often comes with the path of the
/// note it supersedes. The earlier note keeps that path, marked superseded, and the replacement
/// takes the next free numbered path instead of failing the whole batch.
#[test]
fn a_supersede_on_the_superseded_notes_path_keeps_both_notes() {
    let temp = tempfile::tempdir().expect("TEMP");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    std::fs::create_dir(&workspace.root).expect("workspace");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let actor = WriteActor { kind: "automatic_maintenance".into(), ..Default::default() };
    let rule = |action: serde_json::Value| -> MemoryMaintenanceOutput {
        serde_json::from_value(json!({"schema_version":1,"candidates":[action],"events":[]}))
            .expect("scripted output")
    };
    let first = rule(json!({"action":"create","scope":"project","path":TOPIC,"content":{
        "category":"conventions","body":"- 月报题名统一使用「项目名 · 月报」。\n","basis":"用户的决定"}}));
    service.apply_maintenance(&first, &workspace, &actor, "first", 30, || true).expect("rule A");
    let vault = service.vault(MemoryScope::Project, &workspace).expect("project Vault");
    let topic = WorkspacePath::parse(TOPIC).expect("topic path");
    let old = vault.read_path(&topic).expect("rule A");

    let correction = rule(json!({"action":"supersede","scope":"project",
        "target":old.note.metadata.id,"expected_hash":old.hash,"path":TOPIC,"content":{
        "category":"conventions","body":"- 自 2026 年 9 月起，月报题名使用「月份 · 项目名」。\n",
        "basis":"用户的更正"}}));
    let saved = service
        .apply_maintenance(&correction, &workspace, &actor, "correction", 30, || true)
        .expect("the correction is stored");
    assert_eq!((saved.created, saved.updated), (1, 1));

    let earlier = vault.read_path(&topic).expect("rule A keeps its path");
    assert_eq!(earlier.note.metadata.id, old.note.metadata.id);
    assert_eq!(earlier.note.metadata.status, MemoryStatus::Superseded);
    let next = WorkspacePath::parse("conventions/monthly-report-title-2.md").expect("next path");
    let current = vault.read_path(&next).expect("rule B under the next free path");
    assert_eq!(current.note.metadata.status, MemoryStatus::Active);
    assert_eq!(current.note.metadata.supersedes_ids, [old.note.metadata.id]);
    assert!(current.note.body.contains("月份 · 项目名"));
}

use aura_domain_common::{MemoryId, WorkspaceId, WorkspacePath};
use aura_memory::*;
use serde_json::json;
use std::fs;

#[test]
fn standing_current_checks_current_revisions_and_scope() {
    let temp = tempfile::tempdir().expect("isolated Vaults");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let project = workspace(temp.path(), "kingfisher");
    let other = workspace(temp.path(), "woodlark");
    let vault = service.vault(MemoryScope::Project, &project).expect("project Vault");
    let global = service.vault(MemoryScope::Global, &project).expect("global Vault");

    let unmarked = seed(&vault, MemoryScope::Project, "unmarked");
    let forgotten = mark(&vault, &seed(&vault, MemoryScope::Project, "forgotten"));
    let deleted = mark(&vault, &seed(&vault, MemoryScope::Project, "deleted"));
    let cancelled = mark(&vault, &seed(&vault, MemoryScope::Project, "cancelled"));
    let personal = mark(&global, &seed(&global, MemoryScope::Global, "global"));
    let expected = [forgotten.id, deleted.id, cancelled.id, personal.id];
    let selected = ids(&service, &project);
    assert_eq!(selected.len(), expected.len());
    assert!(expected.iter().all(|id| selected.contains(id)));
    assert!(!selected.contains(&unmarked.note.metadata.id));
    assert_eq!(ids(&service, &other), [personal.id]);

    let mut latest = vault.read_id(forgotten.id).expect("current note");
    latest.note.body = "# Larkspur cart\nCurrent violet revision.\n".into();
    let disk_path = VaultRoots::project(&project.root).join(latest.path.as_str());
    fs::write(&disk_path, render(&latest.note).expect("edit Markdown")).expect("external edit");
    let entries = service.standing_for_context(Some(&project)).notes;
    let current = entries.iter().find(|entry| entry.note.id == forgotten.id).expect("edited note");
    assert_ne!(current.note.hash, forgotten.hash);
    assert_eq!(current.body.as_deref(), Some(latest.note.body.as_str()));

    latest.note.metadata.status = MemoryStatus::Forgotten;
    fs::write(&disk_path, render(&latest.note).expect("forgotten Markdown")).expect("forget");
    assert!(!ids(&service, &project).contains(&forgotten.id));
    vault.delete(&[(deleted.id, deleted.hash)], &WriteActor::default()).expect("delete");
    assert!(!ids(&service, &project).contains(&deleted.id));
    vault.set_standing(cancelled.id, &cancelled.hash, false).expect("cancel");
    assert_eq!(ids(&service, &project), [personal.id]);
}

#[test]
fn standing_current_survives_maintenance_update_but_not_replacement() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let project = workspace(temp.path(), "snowfinch");
    let vault = service.vault(MemoryScope::Project, &project).expect("project Vault");
    let marked = mark(&vault, &seed(&vault, MemoryScope::Project, "topic"));
    let actor = WriteActor { kind: "automatic_maintenance".into(), ..Default::default() };
    let apply = |candidate, run| {
        let output: MemoryMaintenanceOutput = serde_json::from_value(json!({
            "schema_version": 1, "candidates": [candidate], "events": []
        }))
        .expect("maintenance fixture");
        service
            .apply_maintenance(&output, &project, &actor, run, 30, || true)
            .expect("maintenance write");
    };
    apply(
        json!({
            "action": "update", "scope": "project", "target": marked.id, "expected_hash": marked.hash,
            "content": {"category": "rules", "body": "# Violet plan\nRevise the second tray.", "basis": "Synthetic change"}
        }),
        "update",
    );
    let current = vault.read_id(marked.id).expect("revised note");
    assert!(current.note.metadata.always_applies());
    assert_eq!(current.note.metadata.schema_version, 1);
    let entries = service.standing_for_context(Some(&project)).notes;
    assert_eq!(entries.len(), 1);
    assert_eq!(entries[0].note.hash, current.hash);
    assert!(entries[0].body.as_deref().expect("updated body").contains("second tray"));

    apply(
        json!({
            "action": "supersede", "scope": "project", "target": marked.id, "expected_hash": current.hash,
            "path": "replacement.md",
            "content": {"category": "rules", "body": "# Jade procedure\nUse a third box.", "basis": "Synthetic replacement"}
        }),
        "replace",
    );
    assert!(ids(&service, &project).is_empty());
    let replacement = vault
        .read_path(&WorkspacePath::parse("replacement.md").expect("path"))
        .expect("replacement");
    assert!(!replacement.note.metadata.always_applies());
    let listed = vault.standing_page(None).expect("settings list").notes;
    assert_eq!(listed.len(), 1);
    assert_eq!(listed[0].id, marked.id);
    assert_eq!(listed[0].status, MemoryStatus::Superseded);

    let marked_replacement = mark(&vault, &replacement);
    let old = vault.read_id(marked.id).expect("superseded note retains its file");
    assert_eq!(old.hash, listed[0].hash, "marking the replacement only writes that note");
    vault.rebuild().expect("rebuild from Markdown");
    assert_eq!(ids(&service, &project), [marked_replacement.id]);
}

#[test]
fn standing_current_uses_the_body_budget_in_importance_and_confidence_order() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let project = workspace(temp.path(), "goldcrest");
    let vault = service.vault(MemoryScope::Project, &project).expect("project Vault");
    let notes = [("a-ordinary", 3, 0.95), ("b-preferred", 4, 0.9), ("c-strongest", 4, 0.99)];
    for (name, importance, confidence) in notes {
        let mut metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
        metadata.importance = importance;
        metadata.confidence = confidence;
        let id = metadata.id;
        let path = WorkspacePath::parse(format!("{name}.md")).expect("path");
        let body = format!("# {name}\n{}\n", "鸥".repeat(3_000));
        vault
            .write(
                &[MemoryWrite {
                    path,
                    note: MemoryDocument { metadata, body },
                    expected_hash: None,
                }],
                &WriteActor::default(),
            )
            .expect("note");
        mark(&vault, &vault.read_id(id).expect("saved note"));
    }

    let list = service.standing_for_context(Some(&project)).notes;
    assert_eq!(
        list.iter().map(|entry| entry.note.path.as_str()).collect::<Vec<_>>(),
        ["c-strongest.md", "b-preferred.md", "a-ordinary.md"]
    );
    assert!(list[0].body.as_ref().expect("highest priority body").len() <= STANDING_BODY_MAX_BYTES);
    assert!(list[1..].iter().all(|entry| entry.body.is_none()));
    assert_eq!(list[1].note.title, "b-preferred");

    let promoted = WorkspacePath::parse("a-ordinary.md").expect("path");
    let mut note = vault.read_path(&promoted).expect("current note").note;
    note.metadata.importance = 5;
    fs::write(
        VaultRoots::project(&project.root).join(promoted.as_str()),
        render(&note).expect("promoted note"),
    )
    .expect("external priority edit");
    let reordered = service.standing_for_context(Some(&project)).notes;
    assert_eq!(reordered[0].note.path, promoted);
    assert!(reordered[0].body.is_some());
    assert!(reordered[1..].iter().all(|entry| entry.body.is_none()));
}

#[test]
fn standing_current_counts_credential_suspicions_without_including_the_notes() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let project = workspace(temp.path(), "brindle-wren");
    let root = VaultRoots::project(&project.root);
    fs::create_dir_all(&root).expect("fixture Vault");
    let synthetic = format!("{}{}", "ghp_", "bP4cH0j3".repeat(4));
    for (path, body) in [
        ("body.md".to_owned(), format!("# Ordinary title\n{synthetic}\n")),
        ("title.md".to_owned(), format!("# {synthetic}\nOrdinary body.\n")),
        (format!("{synthetic}.md"), "# Ordinary title\nOrdinary body.\n".to_owned()),
    ] {
        let mut metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
        metadata.set_always_applies(true);
        fs::write(root.join(path), render(&MemoryDocument { metadata, body }).expect("Markdown"))
            .expect("simulate a previously marked note changed outside Aura");
    }
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let vault = service.vault(MemoryScope::Project, &project).expect("project Vault");
    let safe = mark(&vault, &seed(&vault, MemoryScope::Project, "always-safe"));
    let context = service.standing_for_context(Some(&project));
    assert!(context.failures.is_empty());
    assert_eq!(context.withheld_credentials, 3);
    assert_eq!(context.notes.len(), 1);
    assert_eq!(context.notes[0].note.id, safe.id);
    let page = vault.standing_page(None).expect("standing settings list");
    assert_eq!(page.notes.len(), 4);
    for note in page.notes {
        if note.id == safe.id {
            let legacy_wire = serde_json::to_value(note).expect("settings note");
            assert!(legacy_wire.get("withheld_for_credentials").is_none());
            let decoded: MemoryStandingNote =
                serde_json::from_value(legacy_wire).expect("old representation");
            assert_eq!(decoded.withheld_for_credentials, None);
        } else {
            assert_eq!(note.withheld_for_credentials, Some(true));
        }
    }
}

#[test]
fn context_caps_standing_notes_in_priority_order_without_limiting_the_settings_list() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service =
        MemoryService::new(VaultRoots::new(temp.path().join("global"), temp.path().join("cache")));
    let project = workspace(temp.path(), "flaxcrest");
    let vault = service.vault(MemoryScope::Project, &project).expect("project Vault");
    for ordinal in 0..15 {
        let name = format!("test-{ordinal:02}");
        let note = seed(&vault, MemoryScope::Project, &name);
        mark(&vault, &note);
    }
    let context = service.standing_for_context(Some(&project));
    assert_eq!(context.notes.len(), 12);
    assert_eq!(context.over_limit, 3);
    assert!(context.notes.iter().all(|note| note.note.path.as_str() < "test-12.md"));
    assert_eq!(vault.standing_page(None).expect("settings entries").notes.len(), 15);
}

fn workspace(temp: &std::path::Path, name: &str) -> MemoryWorkspace {
    let root = temp.join(name);
    fs::create_dir(&root).expect("workspace");
    MemoryWorkspace { workspace_id: WorkspaceId::new(), root }
}

fn seed(vault: &Vault, scope: MemoryScope, name: &str) -> MemoryRead {
    let path = WorkspacePath::parse(format!("{name}.md")).expect("path");
    let metadata = MemoryMetadata::new(scope, "rules".into());
    vault
        .write(
            &[MemoryWrite {
                path: path.clone(),
                note: MemoryDocument { metadata, body: format!("# {name}\nSynthetic rule.") },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("new note");
    vault.read_path(&path).expect("saved note")
}

fn mark(vault: &Vault, read: &MemoryRead) -> MemoryStandingNote {
    vault.set_standing(read.note.metadata.id, &read.hash, true).expect("settings mark")
}

fn ids(service: &MemoryService, workspace: &MemoryWorkspace) -> Vec<MemoryId> {
    let context = service.standing_for_context(Some(workspace));
    assert!(context.failures.is_empty());
    context.notes.into_iter().map(|entry| entry.note.id).collect()
}

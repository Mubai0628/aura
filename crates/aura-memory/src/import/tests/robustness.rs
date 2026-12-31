use super::*;

#[test]
fn aura_native_preserves_valid_metadata_and_remaps_scope_and_id() {
    let fixture = Fixture::new();
    let mut meta = MemoryMetadata::new(MemoryScope::Project, "conventions".into());
    let original_id = meta.id;
    let original_created = "2026-03-14T09:26:53Z".parse::<UtcTimestamp>().expect("timestamp");
    meta.created_at = original_created;
    meta.updated_at = original_created;
    meta.tags = vec!["rust".into(), "style".into()];
    meta.importance = 5;
    meta.confidence = 0.92;
    meta.recall_weight = 1.4;
    meta.source_sessions.push(aura_domain_common::SessionId::new());
    meta.related_ids.push(MemoryId::new());
    meta.user_properties.push("aura_standing: true".into());
    let doc =
        MemoryDocument { metadata: meta, body: "# Rust Conventions\n- Use Edition 2024.\n".into() };
    fixture.write("valid-aura.md", render_with_weights(&doc, true, true).expect("render"));

    let memory = fixture.memory();
    let vault = memory.global_vault().expect("global vault");
    let preview = fixture.preview(&memory, &vault);
    assert_eq!(preview.mode, MemoryImportMode::AuraNative);
    assert_eq!(preview.non_standard_count, 0);
    assert_eq!(preview.selected, 1);
    assert!(preview.entries[0].selected);
    assert!(preview.entries[0].issue.is_none());
    assert!(!preview.entries[0].suggest_model_organize);

    fixture.confirm(&vault, &preview, vec![]);
    let done = memory.advance_import(&vault, preview.task_id).expect("advance").task.expect("task");
    assert_eq!(done.phase, MemoryImportPhase::Complete);
    assert_eq!(done.imported, 1);
    assert_eq!(done.notes_created, Some(1));

    let files = vault.lock().index.files().expect("files");
    assert_eq!(files.len(), 1);
    let (rel_path, _) = &files[0];
    assert!(rel_path.starts_with("conventions/"), "expected conventions/ folder, got {rel_path}");
    let saved = vault
        .read_id(
            vault
                .timeline(&Default::default())
                .expect("timeline")
                .entries
                .into_iter()
                .find(|e| e.event.action == "import")
                .expect("import event")
                .event
                .id
                .expect("id"),
        )
        .expect("read saved")
        .note;
    assert_ne!(saved.metadata.id, original_id);
    assert_eq!(saved.metadata.scope, MemoryScope::Global);
    assert_eq!(saved.metadata.category, "conventions");
    assert_eq!(saved.metadata.tags, vec!["rust", "style"]);
    assert_eq!(saved.metadata.importance, 5);
    assert!((saved.metadata.confidence - 0.92).abs() < 1e-6);
    assert_eq!(saved.metadata.created_at, original_created);
    assert!(saved.metadata.source_sessions.is_empty());
    assert!(saved.metadata.related_ids.is_empty());
    assert!(saved.metadata.user_properties.iter().any(|p| p == "aura_standing: true"));
}

#[test]
fn aura_native_rejects_non_standard_files_with_model_fallback_hint_and_switches_mode() {
    let fixture = Fixture::new();
    fixture.write("01-plain.md", "# Claude MEMORY\n- Always run cargo xtask test.\n");
    fixture.write(
        "02-broken-fm.md",
        "---\nschema_version: 99\ncategory: nope\n---\nSome useful note.\n",
    );
    fixture.write("03-codex.txt", "Codex note: prefer PowerShell 5.1 syntax.");
    fixture.write("04-empty.md", "   \n  ");
    fixture.write("05-binary.md", [0xff, 0xfe, 0x00, 0x01]);
    fixture.write_aura("06-valid.md", "# Valid Aura Note\n- Ready for native import.");

    let memory = fixture.memory();
    let vault = memory.global_vault().expect("vault");
    let preview = fixture.preview(&memory, &vault);

    assert_eq!(preview.mode, MemoryImportMode::AuraNative);
    assert_eq!(preview.total, 6);
    assert_eq!(preview.selected, 1);
    assert_eq!(preview.non_standard_count, 3);
    assert_eq!(vault.status().expect("status").valid, 0);

    let by_name = |name: &str| preview.entries.iter().find(|e| e.name == name).expect("entry");
    for non_std in ["01-plain.md", "02-broken-fm.md", "03-codex.txt"] {
        let row = by_name(non_std);
        assert!(!row.selected, "{non_std} must not be selected in AuraNative");
        assert!(row.issue.is_some(), "{non_std} must carry an issue");
        assert!(row.suggest_model_organize, "{non_std} must suggest model organize");
    }
    for unrecoverable in ["04-empty.md", "05-binary.md"] {
        let row = by_name(unrecoverable);
        assert!(!row.selected);
        assert!(row.issue.is_some());
        assert!(!row.suggest_model_organize, "{unrecoverable} must not suggest model organize");
    }
    assert!(by_name("06-valid.md").selected);

    // One-click switch to OtherAgent re-scans the same files without re-picking.
    let mut switched = memory
        .switch_import_mode(
            &vault,
            &MemoryImportSwitchMode {
                vault: MemoryVaultRequest { scope: MemoryScope::Global, workspace_id: None },
                task_id: preview.task_id,
                mode: MemoryImportMode::OtherAgent,
            },
        )
        .expect("task op")
        .task
        .expect("task view");
    assert_eq!(switched.mode, MemoryImportMode::OtherAgent);
    while switched.phase == MemoryImportPhase::Scanning {
        switched = memory
            .scan_import(&vault, switched.task_id, 0)
            .expect("scan switched")
            .task
            .expect("scanned task");
    }
    assert_eq!(switched.phase, MemoryImportPhase::Preview);
    assert_eq!(switched.total, 6);
    assert_eq!(switched.selected, 4);
    assert_eq!(switched.non_standard_count, 0);
}

#[test]
fn other_agent_commit_handles_multiple_notes_secrets_transient_errors_and_cancel() {
    let fixture = Fixture::new();
    fixture.write("01-multi.md", "# Mixed Agent Notes\nTopic A and Topic B.");
    fixture.write("02-second.md", "Second file waiting after transient error.");

    let memory = fixture.memory();
    let vault = memory.global_vault().expect("vault");
    let preview = fixture.preview_mode(&memory, &vault, MemoryImportMode::OtherAgent);
    fixture.confirm(&vault, &preview, vec![]);

    let NextModelImportItem::Item { index, filename, .. } =
        memory.next_model_import_item(&vault, preview.task_id).expect("next item")
    else {
        panic!("expected pending item 0");
    };
    assert_eq!((index, filename.as_str()), (0, "01-multi.md"));

    // Transient error preserves pending item and records last_error.
    let err_view = memory
        .commit_model_import_item(
            &vault,
            preview.task_id,
            index,
            ModelImportItemOutcome::TransientError { message: "模型限流（429）".into() },
        )
        .expect("task op")
        .task
        .expect("task view");
    assert_eq!(err_view.phase, MemoryImportPhase::Running);
    assert_eq!(err_view.imported, 0);
    assert_eq!(err_view.last_error.as_deref(), Some("模型限流（429）"));

    // Resume commits 2 safe notes + drops 1 secret-bearing draft.
    let secret = format!("key {} value", ["sk-", &"a1b2c3d4".repeat(5)].concat());
    let after_first = memory
        .commit_model_import_item(
            &vault,
            preview.task_id,
            index,
            ModelImportItemOutcome::Notes(vec![
                StagedImportDocument {
                    title: "Topic A".into(),
                    body: "# Topic A\n- Build with pnpm.".into(),
                    category: "commands".into(),
                    tags: vec!["pnpm".into()],
                    importance: 4,
                    standing: false,
                },
                StagedImportDocument {
                    title: "Topic B".into(),
                    body: "# Topic B\n- Reply concisely.".into(),
                    category: "conventions".into(),
                    tags: vec!["style".into()],
                    importance: 5,
                    standing: true,
                },
                StagedImportDocument {
                    title: "Leak".into(),
                    body: secret,
                    category: "project".into(),
                    tags: vec![],
                    importance: 1,
                    standing: false,
                },
            ]),
        )
        .expect("task op")
        .task
        .expect("task view");
    assert_eq!(after_first.phase, MemoryImportPhase::Running);
    assert_eq!(after_first.imported, 1);
    assert_eq!(after_first.notes_created, Some(2));
    assert!(after_first.last_error.is_none());

    // Cancelling preserves already-imported notes from file 1.
    let stopped = vault.cancel_import(preview.task_id).expect("cancel").task.expect("stopped");
    assert_eq!(stopped.phase, MemoryImportPhase::Cancelled);
    assert_eq!(stopped.imported, 1);
    assert_eq!(vault.status().expect("status").valid, 2);
}

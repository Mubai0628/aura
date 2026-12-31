use super::*;

fn approve(task_id: ArtifactId) -> MemoryImportConfirm {
    MemoryImportConfirm {
        vault: MemoryVaultRequest { scope: MemoryScope::Global, workspace_id: None },
        task_id,
        include: vec![],
        exclude: vec![],
    }
}

fn finish(memory: &MemoryService, vault: &Vault, mut view: MemoryImportView) -> MemoryImportView {
    while view.phase == MemoryImportPhase::Scanning {
        view = memory.scan_import(vault, view.task_id, 0).expect("scan batch").task.expect("task");
    }
    view
}

#[test]
fn scan_cannot_write_or_revive_after_cancel_and_deduplicates_across_pages() {
    let fixture = Fixture::new();
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    for i in 0..PAGE {
        fixture.write_aura(&format!("{i:03}.md"), format!("Ledger entry number {i}"));
    }
    fixture.write_aura("999.md", "Ledger entry number 0");
    let start =
        || memory.prepare_import(&vault, &fixture.request()).expect("manifest").task.expect("task");
    let first = start();
    assert_eq!(first.phase, MemoryImportPhase::Scanning);
    assert_v1_receipt(&vault, "cancelled");
    assert_eq!(first.checked, Some(0));
    assert!(first.entries.iter().all(|row| !row.selected && row.title.is_empty()));
    let batch =
        memory.scan_import(&vault, first.task_id, 0).expect("first page").task.expect("task");
    assert!(batch.checked.is_some_and(|n| n > 0 && n < first.total));
    assert!(vault.confirm_import(&approve(first.task_id)).is_err());
    assert!(memory.advance_import(&vault, first.task_id).is_err());
    vault.cancel_import(first.task_id).expect("stop");
    assert_v1_receipt(&vault, "cancelled");
    let late = memory.scan_import(&vault, first.task_id, 0).expect("late page").task.expect("task");
    assert_eq!(late.phase, MemoryImportPhase::Cancelled);
    assert_eq!(vault.status().expect("no writes").valid, 0);
    let second = finish(&memory, &vault, start());
    assert_v1_receipt(&vault, "preview");
    assert_eq!(second.selected as usize, PAGE);
    let next = vault.import_status(second.next_after).expect("next page").task.expect("task");
    assert!(next.entries[0].duplicate && !next.entries[0].selected);
    let mut request = approve(second.task_id);
    request.exclude = (1..PAGE as u32).collect();
    vault.confirm_import(&request).expect("one selection");
    let late = memory
        .scan_import(&vault, second.task_id, 0)
        .expect("late scan after confirmation")
        .task
        .expect("task");
    assert_eq!((late.phase, late.imported), (MemoryImportPhase::Running, 0));
    assert_eq!(vault.status().expect("no premature writes").valid, 0);
}

#[test]
fn a_new_exact_match_invalidates_only_the_changed_risk_and_rejects_the_old_confirmation() {
    let fixture = Fixture::new();
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let shared = "# Cherry orchard\nInspect the copper trellis.";
    fixture.write_aura("a.md", shared);
    fixture.write_aura("b.md", "Whalewatch lighthouse tides");
    let preview = fixture.preview(&memory, &vault);
    let existing = MemoryWrite {
        path: WorkspacePath::parse("experience/known.md").expect("safe path"),
        note: MemoryDocument {
            metadata: MemoryMetadata::new(MemoryScope::Global, "experience".into()),
            body: shared.into(),
        },
        expected_hash: None,
    };
    vault.write(&[existing], &WriteActor::default()).expect("new duplicate");
    let old = approve(preview.task_id);
    let recheck = vault.confirm_import(&old).expect("review again").task.expect("task");
    assert_ne!(recheck.task_id, old.task_id);
    let ready = finish(&memory, &vault, recheck);
    assert!(ready.entries[0].duplicate && !ready.entries[0].selected);
    assert_eq!(ready.entries[0].review, Some(true));
    assert_v1_receipt(&vault, "preview");
    assert_eq!(
        vault.import_task(ready.task_id).expect("reopen warning").candidates[0].entry.review,
        Some(true)
    );
    assert!(ready.entries[1].selected && ready.entries[1].review.is_none());
    assert!(vault.confirm_import(&old).is_err());
    fixture.confirm(&vault, &ready, vec![]);
    assert_v1_receipt(&vault, "running");
    fs::remove_file(fixture.source.join("b.md")).expect("delete chosen file");
    let end = memory.advance_import(&vault, ready.task_id).expect("receipt").task.expect("task");
    assert_eq!(end.imported, 0);
    assert_eq!(end.entries[0].issue.as_deref(), Some(SOURCE_CHANGED));
    assert_v1_receipt(&vault, "complete");
}

fn assert_v1_receipt(vault: &Vault, phase: &str) {
    let receipt: serde_json::Value =
        serde_json::from_slice(&fs::read(vault.import_path()).expect("v1 receipt")).expect("json");
    assert_eq!(receipt["phase"], phase);
    assert!(receipt.as_object().expect("v1 fields").contains_key("mode"));
    for candidate in receipt["candidates"].as_array().expect("candidate rows") {
        assert_eq!(candidate.as_object().expect("v1 candidate").len(), 6);
        let entry = candidate["entry"].as_object().expect("v1 entry");
        assert!(!entry.contains_key("review"));
    }
}

#[test]
fn restart_recovers_a_scan_but_a_legacy_running_receipt_supersedes_its_progress() {
    let fixture = Fixture::new();
    let body = aura_note("Synthetic checkpoint");
    fixture.write("old.md", &body);
    let first = {
        let memory = fixture.memory();
        let vault = memory.global_vault().expect("initial Vault");
        memory
            .prepare_import(&vault, &fixture.request())
            .expect("accepted scan")
            .task
            .expect("task")
    };
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("reopen");
    let pending = vault.import_status(None).expect("scan status").task.expect("task");
    assert_eq!(pending.phase, MemoryImportPhase::Scanning);
    assert_eq!(pending.task_id, first.task_id);
    assert!(vault.confirm_import(&approve(pending.task_id)).is_err());
    let id = ArtifactId::new();
    let old = serde_json::json!({
        "id": id, "owner": {"kind": "global"}, "timestamp": "2026-12-05T00:00:00Z", "phase": "running",
        "candidates": [{
            "entry": {"index":0, "name":"old.md", "title":"old", "similar":false, "duplicate":false,
                "credentials":false, "selected":true, "issue":null, "created_at":null, "time_unknown":true},
            "path":fixture.source.join("old.md"), "id":MemoryId::new(),
            "raw_hash":blake3::hash(body.as_bytes()).to_hex().to_string(),
            "body_hash":import_body_hash(&body), "imported":false
        }]
    });
    persistence::save(&vault.import_path(), &old).expect("legacy task");
    assert!(memory.scan_import(&vault, first.task_id, 0).is_err());
    let result =
        memory.advance_import(&vault, id).expect("resume a legacy batch").task.expect("receipt");
    assert_eq!((result.phase, result.imported), (MemoryImportPhase::Complete, 1));
    assert_v1_receipt(&vault, "complete");
}

#[test]
fn warmed_features_revalidate_the_title_body_and_file_location() {
    let fixture = Fixture::new();
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let mut existing = MemoryDocument {
        metadata: MemoryMetadata::new(MemoryScope::Global, "experience".into()),
        body: "# Original\nWind patterns around the lunar crater.".into(),
    };
    let path = WorkspacePath::parse("experience/known.md").expect("safe path");
    vault
        .write(
            &[MemoryWrite { path: path.clone(), note: existing.clone(), expected_hash: None }],
            &WriteActor::default(),
        )
        .expect("create note");
    fixture.write_aura("a.md", &existing.body);
    let inspect = |hits| {
        let row = fixture.preview(&memory, &vault);
        assert_eq!(vault.import_lock.lock().expect("preview state").metrics.reused, hits);
        vault.cancel_import(row.task_id).expect("next preview");
        row.entries[0].duplicate
    };
    assert!(inspect(0));
    assert!(inspect(1));
    let original = vault.root().join(path.as_str());
    existing.body = "# Different\nNew evidence at the solar laboratory.".into();
    fs::write(&original, render(&existing).expect("edited Markdown")).expect("edit outside Aura");
    assert!(!inspect(0));
    assert!(!inspect(1));
    fs::rename(&original, vault.root().join("renamed.md")).expect("move outside Aura");
    assert!(!inspect(0));
    fs::remove_file(vault.root().join("renamed.md")).expect("remove outside Aura");
    assert!(!inspect(0));
}

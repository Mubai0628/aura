use aura_domain_common::{SessionId, WorkspaceId};
use aura_memory::{
    MemorySearch, MemoryService, MemoryWorkspace, VaultRoots, WriteActor, parse, recall::search,
};
use serde_json::json;
use std::fs;

use crate::support::baseline::{CURRENT_REPORT, PREVIOUS_REPORT, REPORT_QUERY, Sample};

#[test]
fn deleting_a_superseded_note_preserves_read_and_recall_for_its_successor() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let current_path = sample.project_a.root.join(CURRENT_REPORT);
    let bytes = fs::read_to_string(&current_path).expect("current Markdown");
    let current = parse(&bytes).expect("current note");
    let id = current.metadata.id;
    assert_eq!(current.metadata.supersedes_ids.len(), 1);
    assert!(vault.read_id(id).is_ok(), "successor is valid before the external deletion");
    fs::remove_file(sample.project_a.root.join(PREVIOUS_REPORT)).expect("delete superseded note");
    let report = vault.validation_details().expect("reconcile external deletion");

    let read = vault.read_id(id);
    let recalled = vault
        .search_related(&MemorySearch { query: REPORT_QUERY.into(), ..Default::default() })
        .expect("recall successor");
    assert_eq!(fs::read_to_string(current_path).expect("current Markdown"), bytes);
    assert!(
        read.is_ok() && recalled.hits.iter().any(|hit| hit.path == CURRENT_REPORT),
        "successor dropped after deleting its superseded ancestor, read={read:?}, validation={report:?}"
    );
    assert!(report.files.invalid.iter().all(|file| file.path != CURRENT_REPORT));
    assert!(report.dangling_relations.iter().any(|warning| {
        warning.source_path == CURRENT_REPORT
            && warning.relation == "supersedes"
            && warning.target == current.metadata.supersedes_ids[0].to_string()
    }));
}

#[test]
fn duplicate_targets_are_excluded_and_do_not_invalidate_the_source() {
    let sample = Sample::new();
    let root = &sample.project_a.root;
    fs::copy(root.join("rules/audit-omit.md"), root.join("rules/audit-copy.md"))
        .expect("duplicate the partner ID");
    let vault = sample.project_a.open();
    let report = vault.validation_details().expect("duplicate validation");
    assert_eq!(
        report.files.invalid.iter().filter(|file| file.reason == "duplicate memory id").count(),
        2,
    );
    assert!(
        report
            .dangling_relations
            .iter()
            .any(|warning| warning.source_path == "rules/audit-keep.md")
    );
    let result = search(
        &[&vault],
        &MemorySearch { query: "Audit export".into(), limit: Some(3), ..Default::default() },
        &[],
        None,
    );
    assert_eq!(result.hits[0].note.path, "rules/audit-keep.md");
    assert!(result.partners.is_empty());
}

#[test]
fn explicit_history_recall_includes_the_replacement_reference() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let result = search(
        &[&vault],
        &MemorySearch {
            query: PREVIOUS_REPORT.into(),
            limit: Some(3),
            include_inactive: true,
            ..Default::default()
        },
        &[],
        None,
    );
    assert!(result.failures.is_empty() && !result.incomplete);
    assert!(result.hits.iter().all(|hit| hit.note.path != PREVIOUS_REPORT));
    assert!(result.partners.iter().all(|row| row.source_path != PREVIOUS_REPORT));
    drop(vault);

    let workspace = MemoryWorkspace {
        workspace_id: WorkspaceId::new(),
        root: sample.project_a.root.parent().expect("fixed project root").to_owned(),
    };
    let service = MemoryService::new(VaultRoots::new(
        sample.global.root.clone(),
        workspace.root.join("history-cache"),
    ));
    let writer = WriteActor { session_id: Some(SessionId::new()), ..crate::support::actor() };
    let history = service
        .invoke(
            "memory.search",
            &json!({"scope":"project", "queries":[
                {"fields":["filename"], "query":"report-a.md"},
                {"fields":["filename"], "query":"report-a.md", "status":"superseded"}
            ]}),
            &workspace,
            &writer,
        )
        .expect("explicit history query");
    let groups = &history["results"];
    assert_eq!(groups[0]["hits"], json!([]));
    let historic = &groups[1]["hits"][0];
    assert_eq!(historic["path"], PREVIOUS_REPORT);
    assert_eq!(historic["metadata"]["status"], "superseded");
    assert_eq!(historic["superseded_by"][0]["path"], CURRENT_REPORT);
    assert_eq!(historic["superseded_by"][0]["status"], "active");
}

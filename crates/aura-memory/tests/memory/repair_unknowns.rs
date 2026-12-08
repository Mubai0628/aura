use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_memory::{MemoryDocument, MemoryWrite};
use std::fs;

use crate::support::{actor, baseline::Sample};

fn repair(path: &str) -> MemoryDocument {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let on_disk = sample.project_a.root.join(path);
    let old = fs::read_to_string(&on_disk).expect("legacy sample");
    let actor = actor();
    let preview = vault.preview_repair(&actor).expect("legacy repair preview");
    let path = WorkspacePath::parse(path).expect("legacy path");
    assert!(preview.changes.iter().any(|change| change.path == path));
    assert_eq!(fs::read_to_string(&on_disk).expect("unmodified preview input"), old);
    vault.apply_repair(&preview.preview_token, &actor).expect("approved repair");
    let note = vault.read_path(&path).expect("repaired v1 note").note;
    assert_eq!(note.metadata.schema_version, 1);
    assert!(old.ends_with(&note.body));
    note
}

fn unknown_fields(note: &MemoryDocument) -> &str {
    note.metadata
        .user_properties
        .iter()
        .find(|property| property.starts_with("aura_unknown_fields:"))
        .expect("repair must mark placeholder values as unknown in the Markdown")
}

#[test]
fn repair_without_frontmatter_marks_dates_and_confidence_unknown() {
    let note = repair("experience/plain.md");
    let unknown = unknown_fields(&note);
    for field in ["created_at", "updated_at", "confidence", "source_sessions", "source_events"] {
        assert!(unknown.contains(field), "missing unknown field {field}: {unknown}");
    }
    assert!(note.metadata.source_sessions.is_empty() && note.metadata.source_events.is_empty());
}

#[test]
fn repair_keeps_custom_properties_and_marks_only_missing_values_unknown() {
    let note = repair("experience/partial.md");
    assert_eq!(note.metadata.created_at.to_string(), "2026-09-12T10:00:00Z");
    assert!(note.metadata.user_properties.iter().any(|p| p == "review_owner: \"fixture editor\""));
    assert!(note.metadata.user_properties.iter().any(|p| p.contains("\"legacy-card\"")));
    let unknown = unknown_fields(&note);
    assert!(unknown.contains("updated_at") && unknown.contains("confidence"), "{unknown}");
    assert!(!unknown.contains("created_at"), "{unknown}");
}

#[test]
fn repair_previews_time_placeholders_and_populates_the_v3_cache_after_rebuild() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let actor = actor();
    let path = WorkspacePath::parse("experience/partial.md").expect("legacy path");
    let preview = vault.preview_repair(&actor).expect("preview");
    let change = preview.changes.iter().find(|change| change.path == path).expect("repair");
    assert!(
        change
            .changes
            .iter()
            .any(|line| line.contains("updated_at") && line.contains("按修复时间占位")),
        "{:?}",
        change.changes
    );
    vault.apply_repair(&preview.preview_token, &actor).expect("approved repair");
    vault.rebuild().expect("rebuild from authoritative Markdown");
    let db = aura_persistence_core::Connection::open(&sample.project_a.cache).expect("v3 cache");
    let raw: String = db
        .query_row(
            "SELECT unknown_fields FROM memory_entries WHERE relative_path=?1",
            [path.as_str()],
            |row| row.get(0),
        )
        .expect("unknown_fields");
    let fields: Vec<String> = serde_json::from_str(&raw).expect("cached names");
    assert_eq!(fields, ["confidence", "updated_at"]);
    let repaired = vault.read_path(&path).expect("read").note.metadata;
    assert_eq!(repaired.unknown_fields(), fields);
    let original = vault
        .read_path(&WorkspacePath::parse("rules/report-b.md").expect("current path"))
        .expect("original note")
        .note
        .metadata;
    let batch = vault.read_many(&[repaired.id, original.id]).expect("desktop source view");
    assert_eq!(batch.notes.len(), 2);
    assert_eq!(batch.unknown_fields.get(&repaired.id), Some(&fields));
    assert!(!batch.unknown_fields.contains_key(&original.id));
    let single = serde_json::to_value(vault.read_id(repaired.id).expect("tool read"))
        .expect("original read shape");
    assert!(single.get("unknown_fields").is_none());
}

#[test]
fn repair_merges_an_existing_marker_and_keeps_the_original_body_bytes() {
    let sample = Sample::new();
    let path = WorkspacePath::parse("experience/partial.md").expect("legacy path");
    let file = sample.project_a.root.join(path.as_str());
    let original = fs::read_to_string(&file).expect("legacy note").replace("\r\n", "\n");
    let (frontmatter, body) = original.split_once("\n---\n").expect("frontmatter and body");
    let body = body.replace('\n', "\r\n");
    let input =
        format!("{frontmatter}\naura_unknown_fields:\n  - importance\n---\n").replace('\n', "\r\n");
    fs::write(&file, format!("{input}{body}")).expect("legacy file with a placeholder marker");
    let vault = sample.project_a.open();
    let actor = actor();
    let preview = vault.preview_repair(&actor).expect("preview");
    vault.apply_repair(&preview.preview_token, &actor).expect("approved repair");
    let repaired = fs::read(&file).expect("repaired bytes");
    assert!(repaired.ends_with(body.as_bytes()));
    assert_eq!(
        vault.read_path(&path).expect("read").note.metadata.unknown_fields(),
        ["confidence", "importance", "updated_at"],
    );
}

/// A value Aura writes after a repair is known: an update keeps only the placeholder names whose
/// value it left as the repair wrote it, and drops the marker once none is left.
#[test]
fn an_update_drops_the_placeholder_names_whose_value_it_replaced() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let actor = actor();
    let path = WorkspacePath::parse("experience/partial.md").expect("legacy path");
    let preview = vault.preview_repair(&actor).expect("preview");
    vault.apply_repair(&preview.preview_token, &actor).expect("approved repair");
    let update = |change: &dyn Fn(&mut MemoryDocument)| {
        let current = vault.read_path(&path).expect("current note");
        let mut note = current.note;
        change(&mut note);
        let write = MemoryWrite { path: path.clone(), note, expected_hash: Some(current.hash) };
        vault.write(&[write], &actor).expect("Aura update");
        vault.read_path(&path).expect("updated note").note.metadata.unknown_fields()
    };
    let cached = || -> String {
        let db = aura_persistence_core::Connection::open(&sample.project_a.cache).expect("cache");
        db.query_row(
            "SELECT unknown_fields FROM memory_entries WHERE relative_path=?1",
            [path.as_str()],
            |row| row.get(0),
        )
        .expect("unknown_fields")
    };

    let body_only = update(&|note| note.body.push_str("\n- 只改正文，占位值不变\n"));
    assert_eq!(body_only, ["confidence", "updated_at"]);
    let dated = update(&|note| {
        note.metadata.updated_at = UtcTimestamp::now();
        note.body.push_str("\n- 本次更新的事实\n");
    });
    assert_eq!(dated, ["confidence"]);
    assert_eq!(cached(), r#"["confidence"]"#);
    let confirmed = update(&|note| note.metadata.confidence = 0.8);
    assert!(confirmed.is_empty(), "{confirmed:?}");
    assert_eq!(cached(), "[]");
    let text = fs::read_to_string(sample.project_a.root.join(path.as_str())).expect("Markdown");
    assert!(!text.contains("aura_unknown_fields"), "{text}");
}

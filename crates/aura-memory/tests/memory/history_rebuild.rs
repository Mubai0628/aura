use crate::support;
use support::{Fixture, actor};

#[test]
fn history_rebuild_preserves_aura_authorship_as_flat_markdown() {
    let fixture = Fixture::project();
    let write = fixture.write("rules/attributed.md", "# Authored note\n");
    let actor = aura_memory::WriteActor {
        session_id: Some(aura_domain_common::SessionId::new()),
        session_name: Some("Same name".into()),
        ..actor()
    };
    let hashes = fixture.vault.write(std::slice::from_ref(&write), &actor).expect("write");
    let text = std::fs::read_to_string(fixture.root.join(write.path.as_str())).expect("Markdown");
    assert!(text.contains("aura_creation_stamp:"), "the creator is missing from Markdown");
    let renamed =
        aura_memory::WriteActor { session_name: Some("After rename".into()), ..actor.clone() };
    let id = write.note.metadata.id;
    let edit = aura_memory::MemoryWrite { expected_hash: Some(hashes[0].clone()), ..write };
    fixture.vault.write(&[edit], &renamed).expect("update");
    let Fixture { temp, root, vault } = fixture;
    let scope = vault.scope();
    drop(vault);
    let cache = temp.path().join("cache/memory.db");
    std::fs::remove_file(&cache).expect("derived cache only");
    let reopened = aura_memory::Vault::open(root, scope, &cache).expect("rebuild");
    let page_query = aura_memory::MemoryTimelineQuery {
        author_session_id: actor.session_id,
        category: Some("conventions".into()),
        limit: Some(1),
        ..Default::default()
    };
    let page = reopened.timeline(&page_query).expect("isolated fixture state");
    assert_eq!(page.entries[0].session_name_at_write.as_deref(), Some("After rename"));
    let older = reopened
        .timeline(&aura_memory::MemoryTimelineQuery { before: page.before, ..page_query })
        .expect("isolated fixture state");
    assert_eq!(older.entries[0].session_name_at_write.as_deref(), Some("Same name"));
    let read = reopened
        .read_many(&[id, aura_domain_common::MemoryId::new()])
        .expect("isolated fixture state");
    assert_eq!(read.missing_ids.len(), 1);
    let provenance = read.notes[0].provenance.as_ref().expect("isolated fixture state");
    assert_eq!(
        provenance.creator.as_ref().expect("isolated fixture state").session_id,
        actor.session_id
    );
    assert_eq!(provenance.modifiers[0].session_id, actor.session_id);
}

#[test]
fn legacy_notes_keep_honest_authorship_and_bytes_after_index_rebuild() {
    let fixture = Fixture::project();
    let primary = aura_domain_common::SessionId::new();
    let contributor = aura_domain_common::SessionId::new();
    let mut unknown = fixture.write("rules/contributed.md", "# 不推测创建者\n");
    unknown.note.metadata.source_sessions = vec![primary, contributor];
    let custom = "reviewer_annotation: \"keep this extension\"";
    unknown.note.metadata.user_properties.push(custom.into());
    let unknown_path = fixture.root.join(unknown.path.as_str());
    let unknown_text = aura_memory::render(&unknown.note).expect("old-format note");
    std::fs::create_dir_all(unknown_path.parent().expect("fixture category")).expect("category");
    std::fs::write(&unknown_path, &unknown_text).expect("write external fixture");

    let known = fixture.write("rules/audited.md", "# 有原始创建记录\n");
    let author = aura_memory::WriteActor {
        session_id: Some(primary),
        session_name: Some("名字只有新字段记录".into()),
        ..actor()
    };
    fixture.vault.write(std::slice::from_ref(&known), &author).expect("create audit row");
    let known_path = fixture.root.join(known.path.as_str());
    let mut old_format =
        aura_memory::parse(&std::fs::read_to_string(&known_path).expect("note")).expect("Markdown");
    old_format.metadata.user_properties.retain(|p| !p.starts_with("aura_creation_stamp:"));
    let known_text = aura_memory::render(&old_format).expect("old-format note with create audit");
    std::fs::write(&known_path, &known_text).expect("write external fixture");
    fixture.vault.rebuild().expect("index seed");

    let ids = [unknown.note.metadata.id, known.note.metadata.id];
    let compare = |vault: &aura_memory::Vault| {
        let batch = vault.read_many(&ids).expect("legacy notes");
        assert!(batch.missing_ids.is_empty());
        let notes = &batch.notes;
        assert_eq!(notes.len(), 2);
        assert_eq!(notes[0].note.metadata.source_sessions, vec![primary, contributor]);
        assert_eq!(notes[0].note.body, unknown.note.body);
        assert!(notes[0].note.metadata.user_properties.iter().any(|property| property == custom));
        assert!(notes[0].provenance.as_ref().and_then(|p| p.creator.as_ref()).is_none());
        let creator = notes[1]
            .provenance
            .as_ref()
            .and_then(|p| p.creator.as_ref())
            .expect("original create audit, not the contribution list");
        assert_eq!(creator.session_id, Some(primary));
        assert_eq!(creator.session_name_at_write, None);
        assert_eq!(notes[1].note.body, known.note.body);
        assert!(notes[1].history.iter().any(|row| row.actor == "external"));
    };
    compare(&fixture.vault);
    let Fixture { temp, root, vault } = fixture;
    let scope = vault.scope();
    drop(vault);
    let cache = temp.path().join("cache/memory.db");
    std::fs::rename(&cache, temp.path().join("cache/index-before-rebuild.db"))
        .expect("move only the derived index");
    let reopened = aura_memory::Vault::open(root, scope, &cache).expect("rebuild from files");
    compare(&reopened);
    assert_eq!(std::fs::read_to_string(unknown_path).expect("unchanged note"), unknown_text);
    assert_eq!(std::fs::read_to_string(known_path).expect("unchanged note"), known_text);
}

#[test]
fn deleting_only_derived_sqlite_rebuilds_notes_and_metadata_only_history_from_files() {
    let fixture = Fixture::project();
    let write =
        fixture.write("rules/a.md", "# Original title\nBody must not be in the history journal.\n");
    let Fixture { temp, root, vault } = fixture;
    let id = write.note.metadata.id;
    let scope = vault.scope();
    let hashes = vault.write(&[write], &actor()).expect("create");
    vault.delete(&[(id, hashes[0].clone())], &actor()).expect("delete");
    assert_eq!(vault.history(Some(id), 10).expect("history").len(), 2);
    drop(vault);
    let records = temp.path().join("cache/memory.records/history");
    for file in std::fs::read_dir(records).expect("metadata journal") {
        let text = std::fs::read_to_string(file.expect("entry").path()).expect("metadata only");
        assert!(!text.contains("Body must not be"));
        assert!(text.contains("Original title"));
    }
    std::fs::remove_file(temp.path().join("cache/memory.db")).expect("delete derived cache only");
    let reopened = aura_memory::Vault::open(root, scope, &temp.path().join("cache/memory.db"))
        .expect("rebuild");
    let history = reopened.history(Some(id), 10).expect("replayed metadata history");
    assert_eq!(history.len(), 2);
    assert_eq!(history[0].action, "delete");
    assert_eq!(reopened.status().expect("status").valid, 0);
}

#[test]
fn upgrading_an_owned_v3_cache_keeps_markdown_and_the_authoritative_history_segments() {
    check_cache_upgrade(3);
}

#[test]
fn upgrading_an_owned_v4_cache_keeps_markdown_and_the_authoritative_history_segments() {
    check_cache_upgrade(4);
}

#[test]
fn upgrading_an_owned_v5_cache_recovers_standing_notes_from_markdown() {
    check_cache_upgrade(5);
}

#[test]
fn upgrading_an_owned_v6_cache_recovers_structure_from_markdown() {
    check_cache_upgrade(6);
}

#[test]
fn upgrading_an_owned_v7_cache_keeps_markdown_and_history_for_imports() {
    check_cache_upgrade(7);
}

fn check_cache_upgrade(legacy_version: i32) {
    use aura_domain_common::{WorkspaceId, WorkspacePath};
    use aura_memory::{
        MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryWorkspace, MemoryWrite,
        StructureState, StructuredEvidenceProposal, VaultRoots,
    };
    use aura_persistence_core::Connection;
    use aura_persistence_v2::memory::CACHE_SCHEMA_VERSION;
    use std::fs;

    let temp = tempfile::tempdir().expect("isolated cache upgrade");
    let workspace =
        MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().join("workspace") };
    fs::create_dir(&workspace.root).expect("workspace");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let service = MemoryService::new(roots.clone());
    let vault = service.vault(MemoryScope::Project, &workspace).expect("create owned Vault");
    let confirmation = "2026-01-01T00:00:00Z".parse().expect("original confirmation");
    let path = WorkspacePath::parse("rules/upgrade.md").expect("fixture path");
    let mut metadata = MemoryMetadata::new(MemoryScope::Project, "rules".into());
    metadata.last_confirmed_at = Some(confirmation);
    let marked = legacy_version == 5;
    metadata.set_always_applies(marked);
    let id = metadata.id;
    let body = "# Keep the original history\n";
    let leaf = vault.root().join(path.as_str());
    let mut note = MemoryDocument { metadata, body: body.into() };
    if legacy_version == 6 {
        let proposal: StructuredEvidenceProposal = serde_json::from_value(serde_json::json!({
            "subjects":[{"local_mention_id":"history","kind_hint":"document","label":"original history",
            "role":"primary","evidence":[{"field":"body","quote":"original history"}]}],
        })).expect("legacy Markdown structure");
        assert!(note.apply_structure_proposal(vault.scope(), &proposal, None).is_empty());
    }
    vault
        .write(&[MemoryWrite { path, note, expected_hash: None }], &actor())
        .expect("authoritative write");
    let markdown = fs::read(&leaf).expect("published Markdown");
    let cache = roots.cache.join(format!("{}.db", vault.identity()));
    let records = cache.with_extension("records").join("history");
    drop(vault);
    drop(service);

    let segments = || {
        fs::read_dir(&records)
            .expect("history directory")
            .map(|entry| {
                let entry = entry.expect("segment");
                (entry.file_name(), fs::read(entry.path()).expect("history bytes"))
            })
            .collect::<std::collections::BTreeMap<_, _>>()
    };
    let before = segments();
    let db = Connection::open(&cache).expect("temporary sqlite");
    db.execute_batch("ALTER TABLE memory_history DROP COLUMN import_source_json;")
        .expect("old caches did not store import receipts");
    if legacy_version <= 6 {
        db.execute_batch(
            "ALTER TABLE memory_entries DROP COLUMN structured_json;
             ALTER TABLE memory_vaults DROP COLUMN source_generation;",
        )
        .expect("old caches did not index the structure property");
    }
    if legacy_version < 6 {
        db.execute_batch(
            "DROP INDEX IF EXISTS memory_entries_high_priority_prefs;
             DROP INDEX memory_entries_standing;
             ALTER TABLE memory_entries DROP COLUMN standing;",
        )
        .expect("older caches did not index the standing property");
    }
    if legacy_version < 5 {
        db.execute_batch(
            "DROP TABLE memory_fts_vocab; DROP TABLE memory_fts;
             CREATE VIRTUAL TABLE memory_fts USING fts5(relative_path, title, body, short_terms, tokenize='trigram');
             CREATE VIRTUAL TABLE memory_fts_vocab USING fts5vocab(memory_fts,'instance');",
        )
        .expect("old full-text layout");
    }
    if legacy_version == 3 {
        db.execute_batch("ALTER TABLE memory_entries DROP COLUMN last_confirmed_at;")
            .expect("v3 had no confirmation column");
    }
    db.pragma_update(None, "user_version", legacy_version).expect("prior version");
    db.execute_batch("DELETE FROM memory_history; CREATE TABLE discarded_cache_rows(id INTEGER);")
        .expect("derived rows only");
    drop(db);

    let service = MemoryService::new(roots);
    let reopened = service.vault(MemoryScope::Project, &workspace).expect("replace owned cache");
    assert_eq!(reopened.history(Some(id), 10).expect("replayed history").len(), 1);
    assert_eq!(fs::read(leaf).expect("Markdown after upgrade"), markdown);
    assert_eq!(segments(), before);
    let db = Connection::open(cache).expect("rebuilt cache");
    let version: i32 =
        db.pragma_query_value(None, "user_version", |row| row.get(0)).expect("revision");
    assert_eq!(version, CACHE_SCHEMA_VERSION);
    if marked {
        let standing: i32 = db
            .query_row(
                "SELECT standing FROM memory_entries WHERE relative_path='rules/upgrade.md'",
                [],
                |row| row.get(0),
            )
            .expect("standing index rebuilt from the original Markdown");
        assert_eq!(standing, 1);
        let context = service.standing_for_context(Some(&workspace));
        assert!(context.failures.is_empty());
        assert_eq!(context.notes.len(), 1);
        assert_eq!(context.notes[0].note.id, id);
        assert_eq!(context.notes[0].body.as_deref(), Some(body));
    }
    if legacy_version == 6 {
        let indexed = reopened.indexed_structure(id).expect("structure index").expect("note");
        assert_eq!(indexed.evidence.state, StructureState::Bound);
        assert_eq!(
            indexed.evidence.declaration.expect("rebuilt structure").subjects[0].label,
            "original history"
        );
    }
    let indexed: String = db
        .query_row(
            "SELECT last_confirmed_at FROM memory_entries WHERE relative_path='rules/upgrade.md'",
            [],
            |row| row.get(0),
        )
        .expect("confirmation rebuilt from Markdown");
    assert_eq!(indexed.parse().ok(), Some(confirmation));
    let searchable: i32 = db
        .query_row(
            "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH 'eligibility:\"act\"'",
            [],
            |row| row.get(0),
        )
        .expect("visibility index rebuilt from Markdown");
    assert_eq!(searchable, 1);
    let copied: bool = db
        .query_row(
            "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE name='discarded_cache_rows')",
            [],
            |row| row.get(0),
        )
        .expect("derived schema");
    assert!(!copied);
}

#[test]
fn history_stays_in_monthly_segments_instead_of_a_file_per_write() {
    let fixture = Fixture::project();
    for i in 0..40 {
        let write = fixture.write(
            &format!("rules/n{i}.md"),
            &format!(
                "# 第 {i} 条
"
            ),
        );
        fixture.vault.write(&[write], &actor()).expect("write");
    }
    let Fixture { temp, root, vault } = fixture;
    let records = temp.path().join("cache/memory.records/history");
    assert_eq!(
        std::fs::read_dir(&records).expect("history").count(),
        1,
        "one segment, not a file per batch"
    );
    assert_eq!(vault.history(None, 100).expect("history").len(), 40);
    let scope = vault.scope();
    drop(vault);
    // Rebuilding from the segment yields the same records, each once.
    std::fs::remove_file(temp.path().join("cache/memory.db")).expect("derived cache only");
    let reopened = aura_memory::Vault::open(root, scope, &temp.path().join("cache/memory.db"))
        .expect("rebuild");
    assert_eq!(reopened.history(None, 100).expect("history").len(), 40);
}

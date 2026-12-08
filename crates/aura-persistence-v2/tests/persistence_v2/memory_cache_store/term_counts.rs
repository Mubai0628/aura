use aura_memory_domain::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus, VaultScope};
use aura_persistence_v2::{
    memory::{IndexedFile, MemoryIndex},
    retrieval::QueryTerms,
};
use rusqlite::Connection;

fn note(path: &str, body: &str, status: MemoryStatus) -> IndexedFile {
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, "rules".into());
    metadata.status = status;
    IndexedFile {
        path: path.into(),
        hash: format!("fixture-{path}"),
        note: Some(MemoryDocument { metadata, body: body.into() }),
        invalid_reason: None,
        stamp: None,
    }
}

fn assert_counts(db: &Connection, expected: [[u32; 2]; 8]) {
    let clauses = [
        QueryTerms::new("directory").fts(),
        QueryTerms::new("sapphire").fts(),
        QueryTerms::new("title").fts(),
        QueryTerms::new("current").fts(),
        QueryTerms::new("指南").with_synonyms().fts(),
        QueryTerms::new("manual").fts(),
        QueryTerms::new("old act dup").fts(),
        String::new(),
    ];
    for (phrase, [active, valid]) in clauses.iter().zip(expected) {
        for (include_inactive, want) in [(false, active), (true, valid)] {
            let eligibility = if include_inactive {
                "eligibility:(\"act\" OR \"old\")"
            } else {
                "eligibility:\"act\""
            };
            let query = if phrase.is_empty() {
                eligibility.to_owned()
            } else {
                let ineligible = if include_inactive { "dup" } else { "(old OR dup)" };
                format!("({phrase}) NOT eligibility:{ineligible}")
            };
            let indexed: u32 = db
                .query_row(
                    "SELECT count(*) FROM memory_fts WHERE memory_fts MATCH ?1",
                    [&query],
                    |row| row.get(0),
                )
                .expect("count from FTS only");
            let legacy: u32 = if phrase.is_empty() {
                db.query_row(
                    "SELECT count(*) FROM memory_entries WHERE valid=1
                     AND (?1 OR status NOT IN ('forgotten','archived','superseded'))",
                    [include_inactive],
                    |row| row.get(0),
                )
                .expect("total from entries")
            } else {
                db.query_row(
                    "SELECT count(*) FROM memory_fts f JOIN memory_entries e ON e.fts_id=f.rowid
                     WHERE memory_fts MATCH ?1 AND e.valid=1
                     AND (?2 OR e.status NOT IN ('forgotten','archived','superseded'))",
                    (phrase, include_inactive),
                    |row| row.get(0),
                )
                .expect("previous joined count")
            };
            assert_eq!(indexed, legacy, "{query}");
            assert_eq!(indexed, want, "{query}");
        }
    }
}

#[test]
fn fts_counts_follow_status_and_duplicate_id_changes_and_match_the_entry_join() {
    let temp = tempfile::tempdir().expect("TEMP");
    let cache = temp.path().join("term-counts.db");
    let mut writer = MemoryIndex::open(&cache, "terms", VaultScope::Global).expect("index");
    let db = Connection::open(&cache).expect("independent reader");
    let mut changed = [
        note("directory.md", "directory", MemoryStatus::Active),
        note("sapphire.md", "sapphire 指南手册", MemoryStatus::Active),
        note("title.md", "title 指南", MemoryStatus::Active),
    ];
    let current = note("other.md", "current directory 手册", MemoryStatus::Conflicted);
    let invalid = IndexedFile {
        path: "invalid.md".into(),
        hash: "invalid bytes".into(),
        note: None,
        invalid_reason: Some("invalid note".into()),
        stamp: None,
    };
    let mut original = changed.to_vec();
    original.extend([current.clone(), invalid]);
    writer.replace_all(&original).expect("full index");
    assert_counts(&db, [[2, 2], [1, 1], [1, 1], [1, 1], [3, 3], [0, 0], [0, 0], [4, 4]]);

    let next = [MemoryStatus::Forgotten, MemoryStatus::Archived, MemoryStatus::Superseded];
    for (file, status) in changed.iter_mut().zip(next) {
        file.note.as_mut().expect("fixture document").metadata.status = status;
    }
    writer.update_files(&changed, &[]).expect("index status edits");
    assert_counts(&db, [[1, 2], [0, 1], [0, 1], [1, 1], [1, 3], [0, 0], [0, 0], [1, 4]]);

    let mut duplicate = note("manual.md", "manual sapphire 手册", MemoryStatus::Archived);
    duplicate.note.as_mut().expect("duplicate").metadata.id =
        current.note.as_ref().expect("current").metadata.id;
    writer.update_files(&[duplicate.clone()], &[]).expect("introduce duplicate ID");
    assert_counts(&db, [[0, 1], [0, 1], [0, 1], [0, 0], [0, 2], [0, 0], [0, 0], [0, 3]]);
    writer.update_files(&[], &[current.path]).expect("remove duplicate counterpart");
    assert_counts(&db, [[0, 1], [0, 2], [0, 1], [0, 0], [0, 3], [0, 1], [0, 0], [0, 4]]);

    duplicate.note.as_mut().expect("restored document").metadata.status = MemoryStatus::Active;
    writer.update_files(&[duplicate], &[]).expect("restore an archived note");
    assert_counts(&db, [[0, 1], [1, 2], [0, 1], [0, 0], [1, 3], [1, 1], [0, 0], [1, 4]]);
}

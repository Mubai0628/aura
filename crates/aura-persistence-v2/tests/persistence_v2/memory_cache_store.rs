//! Memory indexes are per-Vault caches. The shared V2 database never holds
//! them, so opening an older database needs no migration at all.
use aura_domain_common::WorkspaceId;
use aura_memory_domain::VaultScope;
use aura_persistence_v2::{
    V2Store,
    memory::{CACHE_SCHEMA_VERSION, MemoryIndex},
};
use rusqlite::Connection;

mod term_counts;
mod tool_window;

fn inventory(c: &Connection) -> Vec<(String, String)> {
    c.prepare("SELECT type,name FROM sqlite_master ORDER BY type,name")
        .expect("schema")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("names")
}
fn owners(c: &Connection) -> Vec<(String, String)> {
    c.prepare("SELECT owner,digest FROM v2_schema_metadata ORDER BY owner")
        .expect("metadata")
        .query_map([], |r| Ok((r.get(0)?, r.get(1)?)))
        .expect("rows")
        .collect::<Result<_, _>>()
        .expect("owners")
}

#[test]
fn mixed_length_queries_find_old_short_terms_and_synonyms_in_the_body()
-> Result<(), Box<dyn std::error::Error>> {
    use aura_memory_domain::{MemoryDocument, MemoryMetadata, MemoryScope};
    use aura_persistence_v2::memory::{IndexedFile, MemorySearch};
    let temp = tempfile::tempdir()?;
    let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
    let mut index = MemoryIndex::open(&temp.path().join("vault.db"), "test-vault", scope)?;
    let note = |path: String, body: &str, old: bool| {
        let mut metadata = MemoryMetadata::new(MemoryScope::Project, "notes".into());
        if old {
            metadata.updated_at = "2020-01-01T00:00:00Z".parse().expect("fixture timestamp");
        }
        IndexedFile {
            path,
            hash: "sample".into(),
            note: Some(MemoryDocument { metadata, body: body.into() }),
            invalid_reason: None,
            stamp: None,
        }
    };
    let mut files = vec![note("first.md".into(), "# 资料\n手册里有封面和题名。", true)];
    files.extend((0..140).map(|i| note(format!("new-{i}.md"), "# 其他\n无关", false)));
    index.replace_all(&files)?;
    let request = MemorySearch { query: "unmatched 封面 题名".into(), ..Default::default() };
    let ranked = |index: &MemoryIndex, request: &MemorySearch| {
        let terms = aura_persistence_v2::retrieval::QueryTerms::new(&request.query).with_synonyms();
        index.ranked_candidates(request, &terms, 64)
    };
    let hits = ranked(&index, &request)?;
    assert_eq!(hits.first().map(|hit| hit.path.as_str()), Some("first.md"));
    let synonym = MemorySearch { query: "指南".into(), ..Default::default() };
    assert_eq!(ranked(&index, &synonym)?[0].path, "first.md");
    index.update_files(&[note("first.md".into(), "# 资料\n更新后的无关文字。", false)], &[])?;
    assert!(ranked(&index, &request)?.is_empty());
    assert!(ranked(&index, &synonym)?.is_empty());
    Ok(())
}

#[test]
fn ranked_search_reaches_eligible_notes_past_a_filtered_prefix()
-> Result<(), Box<dyn std::error::Error>> {
    use aura_memory_domain::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryStatus};
    use aura_persistence_v2::{
        memory::{IndexedFile, MemorySearch},
        retrieval::QueryTerms,
    };
    let temp = tempfile::tempdir()?;
    let mut index = MemoryIndex::open(&temp.path().join("owned.db"), "vault", VaultScope::Global)?;
    let files = (0..180)
        .map(|ordinal| {
            let eligible = ordinal >= 170;
            let mut metadata = MemoryMetadata::new(
                MemoryScope::Global,
                if eligible { "facts" } else { "notes" }.into(),
            );
            if !eligible {
                metadata.status = MemoryStatus::Archived;
            }
            IndexedFile {
                path: format!("example-{ordinal:03}.md"),
                hash: format!("fixture-{ordinal:03}"),
                note: Some(MemoryDocument {
                    metadata,
                    body: "# Signature\nEqual lexical weight.".into(),
                }),
                invalid_reason: None,
                stamp: None,
            }
        })
        .collect::<Vec<_>>();
    index.replace_all(&files)?;
    let search = MemorySearch {
        query: "Signature".into(),
        category: Some("facts".into()),
        ..Default::default()
    };
    let candidates = index.ranked_candidates(&search, &QueryTerms::new(&search.query), 16)?;
    assert_eq!(candidates.len(), 10);
    assert!(candidates.iter().all(|hit| hit.path.as_str() >= "example-170.md"));
    let expected = candidates.iter().map(|c| &c.path).collect::<Vec<_>>();
    for _ in 0..2 {
        let tool = index.ranked_tool_candidates(&search, &QueryTerms::new(&search.query), 16)?;
        assert_eq!(tool.iter().map(|c| &c.path).collect::<Vec<_>>(), expected);
    }
    Ok(())
}

#[test]
fn the_shared_database_holds_no_memory_tables_or_owner() {
    let temp = tempfile::tempdir().expect("TEMP");
    let store = V2Store::create(&temp.path().join("v2")).expect("new store");
    let c = store.database.connection();
    assert!(inventory(c).iter().all(|(_, name)| !name.starts_with("memory_")));
    assert!(owners(c).iter().all(|(owner, _)| owner != "memory"));
}

#[test]
fn cache_schema_version_tracks_memory_sql() {
    // Changing memory.sql without bumping CACHE_SCHEMA_VERSION would keep old
    // caches whose structure no longer matches the queries.
    let digest = blake3::Hasher::new()
        .update(include_bytes!("../../src/memory.sql"))
        .update(include_bytes!("../../src/memory/search_index.sql"))
        .finalize()
        .to_hex()
        .to_string();
    assert_eq!(
        (CACHE_SCHEMA_VERSION, digest.as_str()),
        (8, "8a454a09aaf31f5cec118c43f5706c5adf0d37a662c9c21b059dc17ededeb53a"),
        "bump CACHE_SCHEMA_VERSION together with memory.sql"
    );
}

#[test]
fn owned_old_caches_are_discarded_only_after_checking_the_vault_and_scope()
-> Result<(), Box<dyn std::error::Error>> {
    let temp = tempfile::tempdir()?;
    let workspace_id = WorkspaceId::new();
    let scope = VaultScope::Project { workspace_id };
    for version in [1, 2, 3, 4] {
        let path = temp.path().join(format!("old-{version}.db"));
        let db = Connection::open(&path)?;
        db.execute_batch(
            "CREATE TABLE memory_vaults(vault_id TEXT,scope TEXT,workspace_id TEXT);
             CREATE TABLE memory_entries(relative_path TEXT,content_hash TEXT);
             INSERT INTO memory_entries VALUES ('stale.md','obsolete');",
        )?;
        db.execute(
            "INSERT INTO memory_vaults VALUES('right','project',?1)",
            [workspace_id.to_string()],
        )?;
        db.pragma_update(None, "user_version", version)?;
        drop(db);
        assert!(MemoryIndex::open(&path, "wrong", scope).is_err());
        assert!(MemoryIndex::open(&path, "right", VaultScope::Global).is_err());
        assert!(
            MemoryIndex::open(
                &path,
                "right",
                VaultScope::Project { workspace_id: WorkspaceId::new() },
            )
            .is_err()
        );
        let db = Connection::open(&path)?;
        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))?,
            version
        );
        assert_eq!(
            db.query_row("SELECT relative_path FROM memory_entries", [], |r| r
                .get::<_, String>(0))?,
            "stale.md",
        );
        drop(db);
        let rebuilt = MemoryIndex::open(&path, "right", scope)?;
        assert!(rebuilt.files()?.is_empty());
        let db = Connection::open(&path)?;
        assert_eq!(
            db.pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))?,
            CACHE_SCHEMA_VERSION
        );
    }
    let orphan = temp.path().join("unowned-v4.db");
    let db = Connection::open(&orphan)?;
    db.execute_batch("CREATE TABLE memory_entries(relative_path TEXT); PRAGMA user_version=4;")?;
    drop(db);
    assert!(MemoryIndex::open(&orphan, "right", scope).is_err());
    assert_eq!(
        Connection::open(&orphan)?
            .pragma_query_value(None, "user_version", |row| row.get::<_, i32>(0))?,
        4
    );
    Ok(())
}

#[test]
fn body_hash_and_alias_rows_follow_the_entry_revision() -> Result<(), Box<dyn std::error::Error>> {
    use aura_memory_domain::{MemoryDocument, MemoryMetadata, MemoryScope};
    use aura_persistence_v2::memory::{IndexedFile, IndexedFileStamp};
    use aura_persistence_v2::retrieval::QueryTerms;

    let temp = tempfile::tempdir()?;
    let path = temp.path().join("notes.db");
    let mut index = MemoryIndex::open(&path, "fixture", VaultScope::Global)?;
    let body = "# Export\n交付清单又称 Release Manifest。\n";
    let note = |path: &str, body: String| IndexedFile {
        path: path.into(),
        hash: format!("revision-{path}"),
        note: Some(MemoryDocument {
            metadata: MemoryMetadata::new(MemoryScope::Global, "notes".into()),
            body,
        }),
        invalid_reason: None,
        stamp: Some(IndexedFileStamp { size: 230, modified_ns: Some(800) }),
    };
    index
        .replace_all(&[note("lf.md", body.into()), note("crlf.md", body.replace('\n', "\r\n"))])?;
    let terms = QueryTerms::new("交付清单");
    assert!(
        index
            .candidate_aliases("lf.md", &QueryTerms::new("交付"), Some("内部交付记录"))?
            .is_empty()
    );
    assert_eq!(
        index.candidate_aliases("lf.md", &terms, Some("交付清单怎么写"))?,
        vec!["Release Manifest"]
    );
    let reverse = QueryTerms::new("release manifest");
    assert!(index.candidate_aliases("lf.md", &reverse, Some("preRelease Manifesto"))?.is_empty());
    assert_eq!(
        index.candidate_aliases("lf.md", &reverse, Some("Check Release Manifest."))?,
        vec!["交付清单"]
    );
    assert_eq!(index.candidate_aliases("lf.md", &terms, None)?, vec!["Release Manifest"]);
    let db = Connection::open(&path)?;
    let bodies: u32 =
        db.query_row("SELECT count(DISTINCT body_hash) FROM memory_entries", [], |row| row.get(0))?;
    assert_eq!(bodies, 1);
    let stamps: u32 = db.query_row(
        "SELECT count(*) FROM memory_entries WHERE file_size=230 AND file_mtime=800",
        [],
        |row| row.get(0),
    )?;
    assert_eq!(stamps, 2);
    index.update_files(&[note("lf.md", "# Unrelated update\n".into())], &["crlf.md".into()])?;
    assert!(index.candidate_aliases("lf.md", &terms, None)?.is_empty());
    let aliases: u32 = db.query_row("SELECT count(*) FROM memory_aliases", [], |row| row.get(0))?;
    assert_eq!(aliases, 0);
    Ok(())
}

#[test]
fn a_cache_of_another_version_or_partial_creation_is_recreated_not_migrated() {
    let temp = tempfile::tempdir().expect("TEMP");
    let scope = VaultScope::Project { workspace_id: WorkspaceId::new() };
    for (name, setup) in [
        // A cache created before the version stamp existed (user_version 0).
        ("unversioned.db", include_str!("../../src/memory.sql").to_owned()),
        // A different structure carrying the current number cannot exist, but an
        // interrupted creation can: some tables and no stamp.
        ("partial.db", "CREATE TABLE memory_entries(relative_path TEXT);".to_owned()),
        ("future.db", "CREATE TABLE later(value TEXT); PRAGMA user_version=99;".to_owned()),
    ] {
        let path = temp.path().join(name);
        let c = Connection::open(&path).expect("fixture");
        c.execute_batch(&setup).expect("fixture schema");
        c.execute_batch("CREATE TABLE stray(value TEXT); INSERT INTO stray VALUES('x');")
            .expect("stray");
        drop(c);
        drop(MemoryIndex::open(&path, "vault-identity", scope).expect("recreated cache"));
        let c = Connection::open(&path).expect("reopen");
        let version: i32 =
            c.pragma_query_value(None, "user_version", |r| r.get(0)).expect("version");
        assert_eq!(version, CACHE_SCHEMA_VERSION, "{name}");
        assert!(inventory(&c).iter().all(|(_, n)| n != "stray" && n != "later"), "{name}");
        let vaults: i64 =
            c.query_row("SELECT count(*) FROM memory_vaults", [], |r| r.get(0)).expect("vault");
        assert_eq!(vaults, 1, "{name}");
        drop(c);
        // A current cache is reused as it is, and still belongs to one Vault only.
        drop(MemoryIndex::open(&path, "vault-identity", scope).expect("current cache"));
        assert!(MemoryIndex::open(&path, "another-vault", scope).is_err(), "{name}");
    }
}

#[test]
#[ignore = "requires the authorized TEMP COPY in AURA_L05_OWNER_COPY"]
fn owner_copy_opens_without_any_schema_change() {
    let root =
        std::fs::canonicalize(std::env::var_os("AURA_L05_OWNER_COPY").expect("explicit COPY path"))
            .expect("copy");
    assert!(
        root.starts_with(std::fs::canonicalize(std::env::temp_dir()).expect("TEMP"))
            && root
                .file_name()
                .expect("leaf")
                .to_string_lossy()
                .starts_with("aura-l05-owner-copy-")
    );
    let reader = aura_persistence_core::open_reader(&root.join("aura-v2.db")).expect("copy reader");
    let (schema, metadata) = (inventory(&reader), owners(&reader));
    let events: i64 =
        reader.query_row("SELECT count(*) FROM events", [], |r| r.get(0)).expect("events count");
    drop(reader);
    let store = V2Store::open(&root).expect("open copy");
    let c = store.database.connection();
    assert_eq!(inventory(c), schema, "no table, index or trigger added or removed");
    assert_eq!(owners(c), metadata, "no module digest changed");
    let after: i64 = c.query_row("SELECT count(*) FROM events", [], |r| r.get(0)).expect("events");
    assert_eq!(after, events);
    println!(
        "L05 owner COPY: {} schema objects and {} module digests unchanged; events {events}->{after}",
        schema.len(),
        metadata.len()
    );
    drop(store);
    V2Store::open(&root).expect("normal restart");
}

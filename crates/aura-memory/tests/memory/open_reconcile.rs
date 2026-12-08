use std::{
    fs,
    path::Path,
    time::{Duration, SystemTime},
};

use crate::support::baseline::CURRENT_REPORT;
use crate::support::baseline::Sample;

fn indexed_rows(cache: &Path) -> Vec<(String, String)> {
    let db = aura_persistence_core::open_reader(cache).expect("open fixture cache");
    let mut query = db
        .prepare("SELECT relative_path, indexed_at FROM memory_entries ORDER BY relative_path")
        .expect("index row revisions");
    query
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?)))
        .expect("entry timestamps")
        .collect::<Result<_, _>>()
        .expect("indexed rows")
}

#[test]
fn opening_an_unchanged_vault_preserves_its_indexed_rows() {
    let sample = Sample::new();
    drop(sample.project_a.open());
    let original = indexed_rows(&sample.project_a.cache);
    assert!(!original.is_empty());

    // Dropping the last owner forces the next open to load the on-disk cache.
    let _reopened = sample.project_a.open();
    let reopened = indexed_rows(&sample.project_a.cache);
    assert_eq!(original.len(), reopened.len());
    let rewritten =
        original.iter().zip(&reopened).filter(|(before, after)| before != after).count();
    assert_eq!(rewritten, 0, "{rewritten} unchanged entries were reindexed on open");
}

#[test]
fn a_same_hash_edit_updates_only_the_file_stamp() {
    let sample = Sample::new();
    drop(sample.project_a.open());
    let db = aura_persistence_core::Connection::open(&sample.project_a.cache).expect("cache");
    let row = || {
        db.query_row(
            "SELECT indexed_at,file_mtime,content_hash FROM memory_entries WHERE relative_path=?1",
            [CURRENT_REPORT],
            |r| Ok((r.get::<_, String>(0)?, r.get::<_, i64>(1)?, r.get::<_, String>(2)?)),
        )
        .expect("indexed row")
    };
    let before = row();
    fs::OpenOptions::new()
        .write(true)
        .open(sample.project_a.root.join(CURRENT_REPORT))
        .expect("fixture note")
        .set_modified(SystemTime::now() - Duration::from_secs(600))
        .expect("external timestamp change");
    let _reopened = sample.project_a.open();
    let after = row();
    assert_ne!(before.1, after.1);
    assert_eq!(before.2, after.2);
    assert_eq!(before.0, after.0, "the note was reindexed despite an unchanged hash");
}

#[test]
fn validation_and_repair_preview_keep_unchanged_index_rows() {
    let sample = Sample::new();
    let vault = sample.project_a.open();
    let before = indexed_rows(&sample.project_a.cache);
    vault.validation_details().expect("validate");
    assert_eq!(before, indexed_rows(&sample.project_a.cache), "validation replaced rows");
    vault.preview_repair(&crate::support::actor()).expect("repair preview");
    assert_eq!(before, indexed_rows(&sample.project_a.cache), "repair preview replaced rows");
}

#[test]
fn reopen_reads_an_unknown_stamp_and_a_same_stamp_newer_than_the_index() {
    let sample = Sample::new();
    drop(sample.project_a.open());
    let disk_path = sample.project_a.root.join(CURRENT_REPORT);
    let db = aura_persistence_core::Connection::open(&sample.project_a.cache).expect("cache");
    let cache_hash = || {
        db.query_row(
            "SELECT content_hash FROM memory_entries WHERE relative_path=?1",
            [CURRENT_REPORT],
            |row| row.get::<_, String>(0),
        )
        .expect("content hash")
    };
    let bytes = fs::read(&disk_path).expect("fixture note");
    let mut edited = bytes.clone();
    edited.extend_from_slice(b"\nReconciled after a missing stamp.\n");
    db.execute(
        "UPDATE memory_entries SET file_size=NULL,file_mtime=NULL WHERE relative_path=?1",
        [CURRENT_REPORT],
    )
    .expect("unknown stamp");
    fs::write(&disk_path, &edited).expect("edited note");
    drop(sample.project_a.open());
    assert_eq!(cache_hash(), blake3::hash(&edited).to_hex().as_str());

    let mtime = fs::metadata(&disk_path).expect("file stamp").modified().expect("mtime");
    let indexed_at = aura_domain_common::UtcTimestamp::from_value(
        time::OffsetDateTime::from_unix_timestamp_nanos(
            mtime.duration_since(SystemTime::UNIX_EPOCH).expect("file timestamp").as_nanos()
                as i128,
        )
        .expect("indexed timestamp"),
    );
    db.execute(
        "UPDATE memory_entries SET indexed_at=?2 WHERE relative_path=?1",
        (CURRENT_REPORT, indexed_at.to_string()),
    )
    .expect("index and file share a timestamp");
    let mut second = edited;
    let last = second.len() - 2;
    second[last] = b'!';
    fs::write(&disk_path, &second).expect("same size edit");
    fs::OpenOptions::new()
        .write(true)
        .open(&disk_path)
        .expect("fixture note")
        .set_modified(mtime)
        .expect("same timestamp");
    drop(sample.project_a.open());
    assert_eq!(cache_hash(), blake3::hash(&second).to_hex().as_str());
}

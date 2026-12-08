use crate::support::{Fixture, actor};
use aura_memory::{
    MemoryError,
    MemoryForgetAction::{Forget, Restore},
    MemoryStatus, Vault, WriteActor,
};
use std::fs;

#[test]
fn forgetting_round_trips_every_source_state_without_changing_user_bytes_or_age() {
    let f = Fixture::project();
    let user = WriteActor { kind: "user".into(), ..Default::default() };
    for (n, previous) in [
        MemoryStatus::Active,
        MemoryStatus::Conflicted,
        MemoryStatus::Superseded,
        MemoryStatus::Archived,
    ]
    .into_iter()
    .enumerate()
    {
        let mut write = f.write(
            &format!("rules/fold-{n}.md"),
            "# Fold\nstatus: archived\n  keep trailing spaces   \n相关：[[amber]]\n",
        );
        write.note.metadata.status = previous;
        write.note.metadata.set_always_applies(true);
        write.note.metadata.updated_at =
            "2020-01-02T03:04:05Z".parse().expect("fixed content date");
        let id = write.note.metadata.id;
        let path = f.root.join(write.path.as_str());
        f.vault.write(&[write], &actor()).expect("fixture");
        let source = fs::read_to_string(&path).expect("fixture text").replace('\n', "\r\n");
        let source =
            format!("\u{feff}{}", source.replacen("status: ", "# user comment\r\nstatus:   ", 1));
        fs::write(&path, &source).expect("external formatting");
        let original = f.vault.read_id(id).expect("formatted");
        let (forgotten, s) =
            f.vault.change_forgotten(id, &original.hash, Forget, &user).expect("forget");
        assert_eq!(s, MemoryStatus::Forgotten);
        let row = f.vault.forgotten_page(None).expect("page").notes.pop().expect("forgotten note");
        assert_eq!(row.restore_to, previous);
        assert!(row.forgotten_at.is_some());
        let bytes = fs::read_to_string(&path).expect("forgotten file");
        assert_eq!(
            bytes.split_once("---\r\n# Fold").expect("body").1,
            source.split_once("---\r\n# Fold").expect("body").1
        );
        assert_eq!(
            f.vault.read_id(id).expect("forgotten").note.metadata.updated_at,
            original.note.metadata.updated_at
        );
        assert!(
            matches!(f.vault.change_forgotten(id, &original.hash, Restore, &user), Err(MemoryError::Conflict{ current_hash }) if current_hash == forgotten)
        );
        assert_eq!(
            f.vault.change_forgotten(id, &forgotten, Restore, &user).expect("restore"),
            (original.hash, previous)
        );
        assert_eq!(fs::read(&path).expect("original file"), source.as_bytes());
    }
}

#[test]
fn control_survives_cache_deletion_and_external_edits_restore_active() {
    let f = Fixture::project();
    let mut old = f.write("rules/river.md", "# River\nOld reference.");
    old.note.metadata.status = MemoryStatus::Archived;
    let id = old.note.metadata.id;
    let hash = f.vault.write(&[old], &actor()).expect("fixture").remove(0);
    let (forgotten, _) = f.vault.change_forgotten(id, &hash, Forget, &actor()).expect("forget");
    let cache = f.temp.path().join("cache/memory.db");
    let scope = f.vault.scope();
    drop(f.vault);
    fs::remove_file(&cache).expect("remove derived SQLite");
    let vault = Vault::open(f.root.clone(), scope, &cache).expect("regenerated index");
    vault.rebuild().expect("full rebuild");
    assert_eq!(
        vault.forgotten_page(None).expect("page").notes[0].restore_to,
        MemoryStatus::Archived
    );
    let path = f.root.join("rules/river.md");
    let mut bytes = fs::read(&path).expect("forgotten file");
    bytes.extend_from_slice(b"External revision.\n");
    fs::write(&path, &bytes).expect("external edit");
    let page = vault.forgotten_page(None).expect("current page");
    assert_eq!(page.notes[0].restore_to, MemoryStatus::Active);
    let current = &page.notes[0].hash;
    assert_ne!(&forgotten, current);
    assert!(matches!(
        vault.change_forgotten(id, &forgotten, Restore, &actor()),
        Err(MemoryError::Conflict { .. })
    ));
    assert_eq!(
        vault.change_forgotten(id, current, Restore, &actor()).expect("fallback").1,
        MemoryStatus::Active
    );
    assert!(fs::read(&path).expect("restored file").ends_with(b"External revision.\n"));
}

#[test]
fn older_forgotten_files_page_by_path_and_recover_without_a_record() {
    let f = Fixture::project();
    let mut writes = vec![];
    for n in 0..53 {
        let mut note = f.write(&format!("rules/legacy-{n:02}.md"), "# Reed index");
        note.note.metadata.status = MemoryStatus::Forgotten;
        writes.push(note);
    }
    f.vault.write(&writes, &actor()).expect("older files");
    let first = f.vault.forgotten_page(None).expect("first page");
    assert_eq!(first.notes.len(), 50);
    let second = f.vault.forgotten_page(first.after.as_ref()).expect("second page");
    assert_eq!(second.notes.len(), 3);
    assert!(second.after.is_none());
    let all: std::collections::BTreeSet<_> =
        first.notes.iter().chain(&second.notes).map(|n| n.id).collect();
    assert_eq!(all.len(), writes.len());
    let note = &second.notes[0];
    assert_eq!(note.restore_to, MemoryStatus::Active);
    assert!(note.forgotten_at.is_none());
    assert_eq!(
        f.vault.change_forgotten(note.id, &note.hash, Restore, &actor()).expect("legacy restore").1,
        MemoryStatus::Active
    );
}

#[test]
fn unreadable_forget_record_does_not_reset_a_forgotten_note() {
    let f = Fixture::project();
    let seed = f.write("rules/dune.md", "# Dune");
    let id = seed.note.metadata.id;
    let hash = f.vault.write(&[seed], &actor()).expect("seed").remove(0);
    let (forgotten, _) = f.vault.change_forgotten(id, &hash, Forget, &actor()).expect("forget");
    let aura_memory::VaultScope::Project { workspace_id } = f.vault.scope() else { unreachable!() };
    let record = f
        .temp
        .path()
        .join("memory-association-control/forgotten-v1")
        .join(workspace_id.to_string())
        .join(format!("{id}.json"));
    fs::write(&record, b"{").expect("incomplete record fixture");
    assert!(matches!(
        f.vault.change_forgotten(id, &forgotten, Restore, &actor()),
        Err(MemoryError::ForgetRecordInvalid)
    ));
    assert_eq!(f.vault.read_id(id).expect("untouched note").hash, forgotten);
    assert_eq!(fs::read(record).expect("preserve the source of the failure"), b"{");
}

#[test]
fn a_full_size_note_survives_the_writer_journal_rebuild_export_and_restore() {
    let f = Fixture::project();
    let write = f.write("rules/full-folio.md", "# Boundary\n");
    let id = write.note.metadata.id;
    f.vault.write(&[write], &actor()).expect("seed");
    let path = f.root.join("rules/full-folio.md");
    let mut before = fs::read_to_string(&path).expect("initial note");
    let block = "folio record.\n";
    let available = aura_memory::MAX_NOTE_BYTES - before.len();
    before.push_str(&block.repeat(available / block.len()));
    before.push_str(&"x".repeat(available % block.len()));
    fs::write(&path, &before).expect("existing full-sized note");
    f.vault.rebuild().expect("index legacy note");
    let original = f.vault.read_id(id).expect("read full note");
    let (hash, _) = f.vault.change_forgotten(id, &original.hash, Forget, &actor()).expect("forget");
    f.vault.rebuild().expect("index with status reserve");
    assert_eq!(f.vault.forgotten_page(None).expect("list").notes[0].hash, hash);
    let service = aura_memory::MemoryService::new(aura_memory::VaultRoots::new(
        f.temp.path().join("global"),
        f.temp.path().join("export-cache"),
    ));
    let export = service.prepare_export(&f.vault).expect("bounded export");
    assert!(export.total_bytes >= (before.len() + 3) as u64);
    let (restored, _) = f.vault.change_forgotten(id, &hash, Restore, &actor()).expect("restore");
    assert_eq!(restored, original.hash);
    assert_eq!(fs::read(&path).expect("restored content"), before.as_bytes());
}

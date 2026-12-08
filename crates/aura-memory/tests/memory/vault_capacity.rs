use crate::support::{Fixture, actor};
use aura_domain_common::MemoryId;
use aura_memory::render;

#[test]
fn rejects_the_first_excess_note_and_rebuilds_the_full_vault() {
    let f = Fixture::project();
    std::fs::create_dir_all(&f.root).expect("temporary Vault");
    let mut doc = f.write("rules/spare.md", "# Lake chart\nKeep the margin.").note;
    for ordinal in 0..10_000 {
        doc.metadata.id = MemoryId::new();
        std::fs::write(
            f.root.join(format!("lake-{ordinal:05}.md")),
            render(&doc).expect("Markdown"),
        )
        .expect("populate temporary Vault");
    }
    f.vault.rebuild().expect("full, flat Vault");
    let _watcher = aura_memory::VaultWatcher::start(&f.vault).expect("live watcher");
    let extra = f.write("rules/extra.md", "# Excess note");
    let error = f.vault.write(&[extra], &actor()).expect_err("reject before publication");
    assert!(error.to_string().contains("10,000"), "{error}");
    assert!(!f.root.join("rules/extra.md").exists());
    let original = f.vault.read_id(doc.metadata.id).expect("current note at capacity");
    let file = f.root.join(original.path.as_str());
    let mut external = std::fs::read_to_string(&file).expect("file");
    external.push_str("\nlakewatchrevision\n");
    std::fs::write(&file, external).expect("external edit after rejected write");
    let request =
        aura_memory::MemorySearch { query: "lakewatchrevision".into(), ..Default::default() };
    let deadline = std::time::Instant::now() + std::time::Duration::from_secs(15);
    loop {
        if f.vault
            .search(&request)
            .is_ok_and(|r| r.hits.iter().any(|h| h.metadata.id == doc.metadata.id))
        {
            break;
        }
        assert!(std::time::Instant::now() < deadline, "watcher did not publish the external edit");
        std::thread::sleep(std::time::Duration::from_millis(50));
    }
    let existing = f.vault.read_id(doc.metadata.id).expect("existing note at capacity");
    let mut changed = f.write(existing.path.as_str(), "# Edited at capacity\nKeep the margin.");
    changed.note.metadata = existing.note.metadata;
    changed.expected_hash = Some(existing.hash);
    let id = changed.note.metadata.id;
    let hash = f.vault.write(&[changed], &actor()).expect("update at capacity").remove(0);
    f.vault.rebuild().expect("full Vault with writer directories");
    assert_eq!(f.vault.read_id(id).expect("updated note").hash, hash);
    assert!(f.vault.status().expect("healthy index").watcher_error.is_none());
}

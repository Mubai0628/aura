use aura_fs_tools::vault::VaultFileSystem;
#[test]
fn a_full_note_scan_excludes_layout_and_history() {
    let dir = tempfile::tempdir().expect("temporary Vault");
    let root = dir.path().join("vault");
    std::fs::create_dir_all(root.join("rules")).expect("directory");
    std::fs::create_dir_all(root.join(".history")).expect("internal directory");
    for path in ["rules/a.md", "rules/b.md", "README.md", ".history/past.md"] {
        std::fs::write(root.join(path), "fixture").expect("fixture");
    }
    let fs = VaultFileSystem::new(root).expect("isolated filesystem");
    assert_eq!(fs.list_markdown(2).expect("two user notes").len(), 2);
    assert_eq!(fs.list_markdown_stamps(2).expect("two stamped notes").len(), 2);
    assert!(fs.list_markdown(1).is_err());
    assert!(fs.check_markdown_capacity(2).is_ok());
    assert!(matches!(
        fs.check_markdown_capacity(1),
        Err(aura_fs_tools::vault::VaultFileError::NoteLimit { limit: 1 })
    ));
}

#[test]
fn empty_directory_trees_cannot_bypass_the_scan_work_bound() {
    let temp = tempfile::tempdir().expect("scan fixture");
    let root = temp.path().join("vault");
    std::fs::create_dir(&root).expect("Vault");
    for n in 0..320 {
        std::fs::create_dir(root.join(format!("empty-{n}"))).expect("scan fixture");
    }
    let fs = VaultFileSystem::new(root).expect("scan fixture");
    assert!(
        fs.list_markdown(3).is_err(),
        "indexing must bound visited directories, not only matching Markdown files"
    );
}

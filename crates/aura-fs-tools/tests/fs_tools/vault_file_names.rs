use aura_domain_common::WorkspacePath;
use aura_fs_tools::vault::VaultFileSystem;
use std::{fs, process::Command};

#[test]
fn windows_names_keep_the_fixture_file_identity_including_long_vault_paths() {
    let temp = tempfile::tempdir().expect("isolated directory");
    let fs = VaultFileSystem::new(temp.path().to_owned()).expect("Vault");
    let name = "Example Document.md";
    fs::write(temp.path().join(name), b"folio label").expect("ordinary note");
    let read = |path: &str| {
        fs.read(&WorkspacePath::parse(path).expect("relative path")).expect("verified note")
    };
    let first = read(name);
    assert_eq!(first.identity, read("EXAMPLE DOCUMENT.MD").identity);

    // Windows returns the long name on volumes where it did not assign a short name.
    let result = Command::new("cmd.exe")
        .current_dir(temp.path())
        .args(["/d", "/c", "for", "%F", "in", "(*.md)", "do", "@echo", "%~snxF"])
        .output()
        .expect("query the fixture's Windows short name");
    assert!(result.status.success());
    let spelling = std::str::from_utf8(&result.stdout).expect("ASCII fixture").trim();
    let alias = read(spelling);
    assert_eq!(alias.identity, first.identity);
    assert_eq!(alias.hash, first.hash);
    println!("Windows returned a distinct short name: {}", !spelling.eq_ignore_ascii_case(name));

    let part = "folio-section-".repeat(5);
    let relative = [part.as_str(); 4].join("/") + "/record.md";
    let file = temp.path().join(&relative);
    assert!(file.as_os_str().len() > 260);
    fs::create_dir_all(file.parent().expect("subfolder")).expect("long ordinary subfolder");
    fs::write(&file, b"long folio label").expect("long note");
    let original = read(&relative);
    assert_eq!(original.bytes, b"long folio label");
    assert_eq!(original.identity, read(&relative.to_uppercase()).identity);
}

#[test]
fn a_search_batch_rereads_each_leaf_and_releases_its_folder_afterwards() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let folder = temp.path().join("section");
    fs::create_dir(&folder).expect("section");
    let file = folder.join("memo.md");
    fs::write(&file, "first revision").expect("first note");
    let fs = VaultFileSystem::new(temp.path().to_owned()).expect("Vault");
    let path = WorkspacePath::parse("section/memo.md").expect("relative path");
    let mut batch = fs.read_batch();
    let first = batch.read(&path).expect("first read");
    fs::write(&file, "second revision").expect("external edit");
    let second = batch.read(&path).expect("second read");
    assert_ne!(first.hash, second.hash);
    let sibling = WorkspacePath::parse("section/other.md").expect("sibling path");
    let other = folder.join("other.md");
    let origin = temp.path().join("hidden-source");
    fs::write(&origin, "unrelated content").expect("other file");
    fs::hard_link(&origin, &other).expect("invalid sibling");
    assert!(batch.read(&sibling).is_err(), "the held folder does not authorize hard links");
    fs::remove_file(&other).expect("remove alias");
    fs::write(&other, "separate note").expect("replace invalid sibling");
    assert_eq!(batch.read(&sibling).expect("ordinary sibling").bytes, b"separate note");
    assert_eq!(second.bytes, b"second revision");
    assert!(fs::rename(&folder, temp.path().join("moved")).is_err());
    fs::remove_file(&file).expect("external removal");
    assert!(batch.read(&path).is_err());
    drop(batch);
    fs::rename(&folder, temp.path().join("moved")).expect("release the folder");
    fs::create_dir(&folder).expect("new section");
    fs::write(&other, "current folder").expect("new sibling");
    assert_eq!(fs.read_batch().read(&sibling).expect("fresh directory").bytes, b"current folder");
}

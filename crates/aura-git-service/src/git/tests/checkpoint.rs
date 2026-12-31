use super::support::Fixture;
use aura_domain_common::WorkspacePath;

#[test]
fn checkpoint_does_not_stage_untracked_or_dirty_contents_and_detects_index_drift() {
    let repo = Fixture::new("");
    let name = "invoice [en].txt";
    let path = WorkspacePath::parse(name).expect("valid path");
    let missing = repo.reader.checkpoint(&path).expect("missing file");
    assert!(!missing.tracked);
    repo.file(name, b"first");
    let untracked = repo.reader.checkpoint(&path).expect("untracked file");
    assert!(missing.same_base(&untracked));
    assert!(!repo.root.path().join(".git/index").exists());
    repo.git(&["add", "--", name]);
    let snapshot = repo.git(&["ls-files", "--stage"]);
    repo.file(name, b"second");
    let staged = repo.reader.checkpoint(&path).expect("staged snapshot");
    assert!(staged.modified && staged.tracked);
    assert!(!missing.same_base(&staged));
    assert_eq!(snapshot, repo.git(&["ls-files", "--stage"]));
    repo.file(name, b"third");
    assert!(staged.same_base(&repo.reader.checkpoint(&path).expect("dirty contents")));
    repo.git(&["add", "--", name]);
    assert!(!staged.same_base(&repo.reader.checkpoint(&path).expect("new staged entry")));
}

#[test]
fn checkpoint_separates_linked_worktrees_renames_branch_changes_and_merge_states() {
    use super::worktrees::{BRANCH, add, base, outside, reader_at};
    let repo = base();
    let other = outside();
    let root = other.path().join("review");
    add(&repo, &root, BRANCH);
    let path = WorkspacePath::parse("tracked").expect("tracked path");
    let moved = WorkspacePath::parse("renamed").expect("renamed path");
    let origin = repo.reader.checkpoint(&path).expect("primary tree");
    let peer = reader_at(&repo, &root).checkpoint(&path).expect("linked tree");
    assert_eq!(origin.repository, peer.repository);
    assert_eq!(origin.head, peer.head);
    assert_ne!(origin.worktree, peer.worktree);
    assert!(!origin.same_base(&peer));
    let stage = repo.git(&["ls-files", "--stage"]);
    std::fs::rename(repo.root.path().join("tracked"), repo.root.path().join("renamed"))
        .expect("move tracked file");
    let removed = repo.reader.checkpoint(&path).expect("missing tracked file");
    assert!(removed.modified && removed.tracked && origin.same_base(&removed));
    assert!(!repo.reader.checkpoint(&moved).expect("untracked destination").tracked);
    assert_eq!(stage, repo.git(&["ls-files", "--stage"]));
    assert_eq!(reader_at(&repo, &root).checkpoint(&path).expect("unchanged linked tree"), peer);
    repo.git(&["switch", "-c", "other-branch"]);
    let after_switch = repo.reopen().checkpoint(&path).expect("new branch");
    assert_eq!(origin.head, after_switch.head);
    assert!(!origin.same_base(&after_switch));
    repo.file(".git/MERGE_HEAD", format!("{}\n", origin.head).as_bytes());
    let refusal = repo.reopen().checkpoint(&path).expect_err("merge is in progress");
    assert!(refusal.to_string().contains("git.checkpoint_merge"));
}

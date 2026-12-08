use super::{
    memory_fixture::{MemoryFixture, recalled_notes},
    *,
};
use aura_domain_common::WorkspacePath;

#[tokio::test]
async fn recalled_conflict_includes_status_and_the_other_current_revision() {
    let provider = Provider::new(false).await;
    let fixture =
        MemoryFixture::new(&provider.url, "recall-conflict", PermissionMode::ReadOnly).await;
    fixture.include_fixed_tool("memory.read").await;
    fixture.seed_project_a();
    let vault = fixture.project_vault();
    let keep = "rules/audit-keep.md";
    let omit = "rules/audit-omit.md";
    let current = |path: &str| {
        vault.read_path(&WorkspacePath::parse(path).expect("path")).expect("conflicting Markdown")
    };
    let expected = [(keep, current(keep)), (omit, current(omit))];
    let run = fixture.start("审计导出 / Audit export").await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("scripted request");
    let notes = recalled_notes(&requests[0]);
    let mut pairs = notes
        .iter()
        .filter_map(|note| {
            let path = note["path"].as_str()?;
            let [(left, left_note), (right, right_note)] = &expected;
            match path {
                p if p == *left => Some((note, left_note, right_note)),
                p if p == *right => Some((note, right_note, left_note)),
                _ => None,
            }
        })
        .peekable();
    assert!(pairs.peek().is_some(), "expected a recalled conflict, got {notes:?}");
    for (note, own, other) in pairs {
        assert_eq!(note["version"], own.hash);
        assert_eq!(note["status"], "conflicted", "recall dropped the state: {note}");
        let partners = note["conflicts_with"].as_array().expect("conflict references");
        let partner =
            partners.iter().find(|p| p["path"] == other.path.as_str()).expect("conflict partner");
        assert_eq!(partner["id"], other.note.metadata.id.to_string());
        assert_eq!(partner["version"], other.hash);
        assert_eq!(partner["title"], other.note.title());
        assert_eq!(partner["status"], "conflicted");
        assert!(partner.get("quote").is_none() && partner.get("body").is_none());
        assert_eq!(current(own.path.as_str()).hash, own.hash);
        assert_eq!(current(other.path.as_str()).hash, other.hash);
    }
}

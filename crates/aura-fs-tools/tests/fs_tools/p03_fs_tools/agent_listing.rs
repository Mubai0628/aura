use super::*;
use aura_workspace_domain::AgentFileListInput;

#[test]
fn model_root_pages_skip_vault_without_a_hole_but_keep_explicit_and_ui_access() {
    let h = Harness::new(|root| {
        for dir in [".memories", ".memories-copy", "app", "notes"] {
            std::fs::create_dir_all(root.join(dir)).expect("create fixture directory");
        }
        std::fs::write(root.join(".memories/fact.md"), "known source").expect("write fixture note");
    });
    for limit in [1, 2, 3, 100] {
        let mut cursor = None;
        let mut seen = vec![];
        loop {
            let page =
                h.fs.list_for_agent(
                    h.workspace_id,
                    h.session_a,
                    AgentFileListInput { path: h.agent_path("."), limit, cursor },
                )
                .expect("list project root page");
            assert_eq!(page.truncated, page.next_cursor.is_some());
            assert!(!page.entries.is_empty(), "empty page for {limit}");
            seen.extend(page.entries.into_iter().map(|entry| entry.path));
            assert!(seen.len() <= 3);
            cursor = page.next_cursor;
            if cursor.is_none() {
                break;
            }
        }
        assert_eq!(seen, [h.path(".memories-copy"), h.path("app"), h.path("notes")]);
    }
    let explicit =
        h.fs.list_for_agent(
            h.workspace_id,
            h.session_a,
            AgentFileListInput { path: h.agent_path(".memories"), limit: 1, cursor: None },
        )
        .expect("list explicit memory directory");
    assert_eq!(explicit.entries[0].path, h.path(".memories/fact.md"));
    let ui =
        h.fs.list(FsListRequest::first_page(h.workspace_id, h.session_a, h.target(".")))
            .expect("list root for the UI");
    assert!(ui.entries.iter().any(|e| e.path == h.path(".memories")));
}

#[test]
fn agent_directory_pages_preserve_unicode_and_reject_wrong_scope_or_cursor() {
    let harness = Harness::new(|root| {
        std::fs::create_dir(root.join("空目录")).expect("empty directory");
        for index in 0..125 {
            std::fs::write(root.join(format!("文件-{index:03}.txt")), "sample").expect("file");
        }
    });
    let input = AgentFileListInput { path: harness.agent_path("."), limit: 50, cursor: None };
    let mut names = std::collections::BTreeSet::new();
    let mut cursor = None;
    loop {
        let page = harness
            .fs
            .list_for_agent(
                harness.workspace_id,
                harness.session_a,
                AgentFileListInput { cursor: cursor.clone(), ..input.clone() },
            )
            .expect("page");
        assert!(page.entries.len() <= 50);
        for entry in page.entries {
            assert!(names.insert(entry.path));
        }
        cursor = page.next_cursor;
        if cursor.is_none() {
            assert!(!page.truncated);
            break;
        }
    }
    assert_eq!(names.len(), 126);
    assert!(names.contains(&harness.path("文件-124.txt")));
    let empty = harness
        .fs
        .list_for_agent(
            harness.workspace_id,
            harness.session_a,
            AgentFileListInput { path: harness.agent_path("空目录"), ..input.clone() },
        )
        .expect("empty");
    assert!(empty.entries.is_empty() && !empty.truncated && empty.next_cursor.is_none());
    assert!(
        harness.fs.list_for_agent(harness.workspace_id, SessionId::new(), input.clone()).is_err()
    );
    for limit in [0, 101] {
        assert!(matches!(
            harness.fs.list_for_agent(
                harness.workspace_id,
                harness.session_a,
                AgentFileListInput { limit, ..input.clone() }
            ),
            Err(FsToolError::InvalidRequest(_))
        ));
    }
    let first = harness
        .fs
        .list_for_agent(harness.workspace_id, harness.session_a, input.clone())
        .expect("first");
    let cursor = first.next_cursor.expect("cursor");
    assert!(
        harness
            .fs
            .list_for_agent(
                harness.workspace_id,
                harness.session_a,
                AgentFileListInput {
                    path: harness.agent_path("空目录"),
                    cursor: Some(cursor),
                    ..input
                }
            )
            .is_err()
    );
}

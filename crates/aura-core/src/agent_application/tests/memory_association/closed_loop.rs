use super::*;
use aura_domain_common::WorkspacePath;
use aura_memory::{MemoryDocument, MemoryMetadata, MemoryScope, MemoryWrite, WriteActor};

fn seed_high_priority_pref(
    fixture: &MemoryFixture,
    scope: MemoryScope,
    path: &str,
    category: &str,
    title: &str,
    rule_line: &str,
) {
    let mut metadata = MemoryMetadata::new(scope, category.into());
    metadata.importance = 5;
    metadata.set_always_applies(false);
    let note = MemoryDocument { metadata, body: format!("# {title}\n\n- {rule_line}\n") };
    let write =
        MemoryWrite { path: WorkspacePath::parse(path).expect("path"), note, expected_hash: None };
    let vault = match scope {
        MemoryScope::Project => fixture.project_vault(),
        MemoryScope::Global => fixture
            .app
            .execution
            .journal
            .memory()
            .vault(MemoryScope::Global, &fixture.workspace)
            .expect("global vault"),
    };
    vault.write(&[write], &WriteActor::default()).expect("seed pref");
}

#[tokio::test]
async fn high_priority_preferences_deliver_on_unrelated_query_and_respect_greeting_and_global_off()
{
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "active-prefs-loop", PermissionMode::ReadOnly).await;
    seed_high_priority_pref(
        &fixture,
        MemoryScope::Project,
        "conventions/no-tables.md",
        "conventions",
        "回复格式硬约束",
        "技术对比一律使用要点列表，严禁使用 Markdown 表格。",
    );
    seed_high_priority_pref(
        &fixture,
        MemoryScope::Global,
        "conventions/recycle-bin.md",
        "conventions",
        "删除安全红线",
        "清理文件默认走回收站，禁止静默永久删除。",
    );

    // Unrelated substantive query receives both project and global active_preferences.
    let run = fixture.start("Explain the difference between TCP and UDP.").await;
    fixture.completed(run).await;
    let first = provider.requests.lock().expect("requests")[0].to_string();
    assert!(first.contains("active_preferences"), "missing active_preferences: {first}");
    assert!(first.contains("严禁使用 Markdown 表格"), "missing project pref");
    assert!(first.contains("清理文件默认走回收站"), "missing global pref");

    // Disable automatic global recall: global preference must be withheld while project stays.
    super::super::memory_recall_scope::disable_global_recall(&fixture).await;
    let run2 = fixture.start("Summarize how HTTP keep-alive works.").await;
    fixture.completed(run2).await;
    let second = provider.requests.lock().expect("requests").last().expect("second").to_string();
    assert!(second.contains("严禁使用 Markdown 表格"), "project pref should remain");
    assert!(!second.contains("清理文件默认走回收站"), "global pref should be withheld");
}

#[tokio::test]
async fn greeting_only_still_sends_no_active_preferences() {
    let provider = Provider::scenario(provider_fixture::Scenario::Plain).await;
    let fixture =
        MemoryFixture::new(&provider.url, "active-prefs-greeting", PermissionMode::ReadOnly).await;
    seed_high_priority_pref(
        &fixture,
        MemoryScope::Project,
        "conventions/no-tables.md",
        "conventions",
        "回复格式硬约束",
        "技术对比一律使用要点列表，严禁使用 Markdown 表格。",
    );
    let run = fixture.start("你好").await;
    fixture.completed(run).await;
    let first = provider.requests.lock().expect("requests")[0].to_string();
    assert!(!first.contains("active_preferences"), "greeting must not carry preferences");
}

#[tokio::test]
async fn failed_shell_call_surfaces_matching_pitfall_note_on_next_step() {
    let provider = Provider::scenario(provider_fixture::Scenario::Sequence {
        calls: &[("shell.powershell", r#"{"script":"node scripts/build_check_probe.mjs"}"#)],
    })
    .await;
    let fixture = MemoryFixture::new(
        &provider.url,
        "shell-pitfall-signal",
        PermissionMode::WorkspaceReadWrite,
    )
    .await;
    fixture.include_fixed_tool("shell.powershell").await;
    let mut metadata = MemoryMetadata::new(MemoryScope::Project, "known-issues".into());
    metadata.importance = 4;
    metadata.tags = vec!["windows".into(), "build".into()];
    fixture
        .project_vault()
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("known-issues/build-check-pitfall.md").expect("path"),
                note: MemoryDocument {
                    metadata,
                    body: "# build_check_probe.mjs 报错规避\n\n- Windows 上运行 `scripts/build_check_probe.mjs` 触发 `ERR_WIN_PATH` 时必须传 `--windows-safe`。\n".into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("seed pitfall");

    let run = fixture.start("请检查当前工程的健康状态。").await;
    fixture.completed(run).await;

    let requests = provider.requests.lock().expect("requests");
    assert!(requests.len() >= 2, "expected at least 2 model steps, got {}", requests.len());
    assert!(
        recalled_notes(&requests[0])
            .iter()
            .all(|n| n["path"] != "known-issues/build-check-pitfall.md"),
        "opening generic request should not recall unrelated pitfall"
    );
    assert!(
        recalled_notes(&requests[1])
            .iter()
            .any(|n| n["path"] == "known-issues/build-check-pitfall.md"),
        "next step after shell failure should auto-recall build-check-pitfall.md: {:?}",
        recalled_notes(&requests[1])
    );
}

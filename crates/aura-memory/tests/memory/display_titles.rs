use aura_domain_common::{WorkspaceId, WorkspacePath};
use aura_memory::*;
use aura_persistence_core::Connection;
use std::{fs, time::Instant};

fn roots(temp: &tempfile::TempDir) -> VaultRoots {
    VaultRoots::new(temp.path().join("notes"), temp.path().join("index"))
}

fn note(name: &str, body: impl Into<String>, imported: Option<&str>) -> MemoryWrite {
    let mut metadata = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    if let Some(title) = imported {
        let value = serde_json::to_string(title).expect("fixture property");
        metadata.user_properties.push(format!("aura_import_title: {value}"));
    }
    MemoryWrite {
        path: WorkspacePath::parse(name).expect("relative fixture path"),
        note: MemoryDocument { metadata, body: body.into() },
        expected_hash: None,
    }
}

fn index_labels(roots: &VaultRoots) -> (i64, Vec<(String, String, String)>) {
    let database = fs::read_dir(&roots.cache)
        .expect("cache directory")
        .map(|entry| entry.expect("cache file").path())
        .find(|path| path.extension().is_some_and(|extension| extension == "db"))
        .expect("synthetic Vault database");
    let db = Connection::open(database).expect("read cached labels");
    let version = db.query_row("PRAGMA user_version", [], |row| row.get(0)).expect("version");
    let mut stmt = db
        .prepare("SELECT relative_path, title, indexed_at FROM memory_entries WHERE valid=1 ORDER BY relative_path")
        .expect("canonical title columns");
    let rows = stmt
        .query_map([], |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)))
        .expect("cache rows")
        .collect::<Result<Vec<_>, _>>()
        .expect("cached rows");
    (version, rows)
}

#[test]
fn canvas_projects_display_titles_without_replacing_the_titles_used_by_legacy_readers() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service = MemoryService::new(roots(&temp));
    let vault = service.global_vault().expect("fixture Vault");
    let long = format!("{}。再写一句。", "柚".repeat(50));
    let cases = [
        ("# 一级标题\n## 二级标题", Some("导入标题"), "一级标题".into()),
        ("## 二级标题", Some("导入标题"), "导入标题".into()),
        ("先有正文。\n\n### 小节标题", None, "小节标题".into()),
        ("> 1. **照明**使用[灯带](https://fixture.invalid)。第二句。", None, "照明使用灯带".into()),
        (" \n\t\n", None, "未命名记忆".into()),
        ("~~~markdown\n# 夹具代码\n~~~\n\n正文照常投影。", None, "正文照常投影".into()),
        ("相关：[[别的记忆]]\n\n[附件](./test.md)\n\n[[只有链接]]", None, "未命名记忆".into()),
        (long.as_str(), None, "柚".repeat(40)),
        ("owner:: 夹具属性\n\n正文可以用了！下一句", None, "正文可以用了！".into()),
        ("## 小节\n\n# **真正标题**", Some("导入标题"), "真正标题".into()),
    ];
    let writes: Vec<_> = cases
        .iter()
        .enumerate()
        .map(|(i, (body, imported, _))| note(&format!("case-{i}.md"), *body, *imported))
        .collect();
    vault.write(&writes, &WriteActor::default()).expect("write synthetic notes");
    assert_eq!(
        vault.read_path(&writes[3].path).expect("canonical note").note.title(),
        "未命名记忆"
    );
    drop(vault);
    drop(service);
    let stored = index_labels(&roots(&temp));
    assert_eq!(stored.1[3].1, "未命名记忆");
    let reopened = MemoryService::new(roots(&temp));
    reopened.canvas_view(None, &[]).expect("open warm index");
    while reopened.advance_canvas().expect("publish display projection") {}
    let view = reopened.canvas_view(None, &[]).expect("warm projection");
    assert_eq!(view.nodes.len(), cases.len());
    for (write, (_, _, expected)) in writes.iter().zip(&cases) {
        let row = view.nodes.values().find(|n| n.path == write.path.as_str()).expect("row");
        assert_eq!(&row.title, expected, "{}", write.path.as_str());
        assert!(row.search.contains(expected), "the canvas search finds the shown title");
    }
    assert_eq!(
        index_labels(&roots(&temp)),
        stored,
        "canonical labels and revisions remain on disk"
    );
}

#[test]
fn standing_forgotten_and_timeline_show_titles_while_context_keeps_the_original_title() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service = MemoryService::new(roots(&temp));
    let vault = service.global_vault().expect("fixture Vault");
    let write = note("setting.md", "## 灯罩规格\n正文", None);
    let id = write.note.metadata.id;
    let actor = WriteActor::default();
    let hash = vault.write(&[write], &actor).expect("seed").remove(0);
    let marked = vault.set_standing(id, &hash, true).expect("mark");
    assert_eq!(marked.title, "灯罩规格");
    assert_eq!(vault.standing_page(None).expect("standing page").notes[0].title, "灯罩规格");
    assert_eq!(service.standing_for_context(None).notes[0].note.title, "未命名记忆");
    vault.change_forgotten(id, &marked.hash, MemoryForgetAction::Forget, &actor).expect("forget");
    assert_eq!(vault.forgotten_page(None).expect("forgotten page").notes[0].title, "灯罩规格");
    let page = vault.timeline(&Default::default()).expect("timeline");
    assert_eq!(page.entries[0].event.id, Some(id));
    assert_eq!(page.entries[0].event.title, "灯罩规格");
    assert_eq!(vault.desktop_status().expect("desktop status").recent_changes[0].title, "灯罩规格");
    assert_eq!(vault.read_id(id).expect("canonical note receipt").history[0].title, "未命名记忆");
    assert!(page.entries.len() > 1);
    assert!(page.entries.iter().all(|entry| entry.event.title == "灯罩规格"));
}

#[test]
fn an_earlier_entry_keeps_the_title_it_recorded_and_only_the_placeholder_is_replaced() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service = MemoryService::new(roots(&temp));
    let vault = service.global_vault().expect("fixture Vault");
    let mut write = note("renamed.md", "灯罩先用布面。", None);
    for body in ["# 布面灯罩", "# 纸面灯罩"] {
        let hash = vault.write(&[write.clone()], &WriteActor::default()).expect("write").remove(0);
        write.expected_hash = Some(hash);
        write.note.body = body.into();
    }
    vault.write(&[write], &WriteActor::default()).expect("last title");
    let page = vault.timeline(&Default::default()).expect("timeline");
    let titles: Vec<_> = page.entries.iter().map(|entry| entry.event.title.as_str()).collect();
    assert_eq!(titles, ["纸面灯罩", "布面灯罩", "纸面灯罩"]);
}

#[test]
fn repair_preview_carries_the_title_without_modifying_the_markdown() {
    let temp = tempfile::tempdir().expect("isolated Vault");
    let service = MemoryService::new(roots(&temp));
    let vault = service.global_vault().expect("fixture Vault");
    fs::create_dir_all(vault.root()).expect("fixture folder");
    let path = vault.root().join("plain.md");
    let body = "## 校核顺序\n灯带照常调光。\n";
    fs::write(&path, body).expect("legacy note without properties");
    let preview = vault.preview_desktop_repair(&WriteActor::default()).expect("preview");
    let change = preview.changes.iter().find(|c| c.path.as_str() == "plain.md").expect("note");
    assert_eq!(serde_json::to_value(change).expect("wire change")["title"], "校核顺序");
    let workspace = MemoryWorkspace { workspace_id: WorkspaceId::new(), root: temp.path().into() };
    let legacy = service
        .invoke(
            "memory.repair",
            &serde_json::json!({"scope":"global","phase":"preview"}),
            &workspace,
            &WriteActor::default(),
        )
        .expect("legacy repair tool");
    let changes = legacy["preview"]["changes"].as_array().expect("tool changes");
    assert!(changes.iter().any(|change| change["path"] == "plain.md"));
    assert!(changes.iter().all(|change| change.get("title").is_none()));
    assert_eq!(fs::read_to_string(path).expect("source unchanged"), body);
}

#[test]
#[ignore = "Measures the first desktop projection over an existing 10,000-note index"]
fn measure_reopening_ten_thousand_canonical_titles() {
    const COUNT: usize = 10_000;
    let temp = tempfile::tempdir().expect("isolated Vault");
    let roots = roots(&temp);
    fs::create_dir_all(&roots.global).expect("fixture Vault directory");
    let mut docs = Vec::with_capacity(COUNT);
    for n in 0..COUNT {
        let name = format!("synthetic-{n:05}.md");
        let body = if n % 2 == 0 {
            format!("## 灯带校验 {n:05}\n\n复核亮度与校验记录。\n")
        } else {
            format!("- **灯带校验** {n:05}。复核亮度与校验记录。\n")
        };
        let document = note(&name, body, None).note;
        fs::write(roots.global.join(name), render(&document).expect("fixture Markdown"))
            .expect("synthetic note");
        docs.push(document);
    }
    let parsed_at = Instant::now();
    for document in &docs {
        assert!(document.display_title().starts_with("灯带校验"));
    }
    let parse_time = parsed_at.elapsed();
    let service = MemoryService::new(roots.clone());
    let vault = service.global_vault().expect("populate the canonical title index");
    assert_eq!(vault.status().expect("original cache").valid, COUNT as u64);
    drop(vault);
    drop(service);
    let stored = index_labels(&roots);
    assert_eq!(stored.1.len(), COUNT);
    assert!(stored.1.iter().all(|row| row.1 == "未命名记忆"));

    let start = Instant::now();
    let reopened = MemoryService::new(roots.clone());
    reopened.global_vault().expect("reopen the existing Vault index");
    let index_time = start.elapsed();
    let first = reopened.canvas_view(None, &[]).expect("first projection");
    let first_time = start.elapsed();
    while reopened.advance_canvas().expect("normal projection work") {}
    let full = reopened.canvas_view(None, &[]).expect("complete projection");
    let total_time = start.elapsed();
    assert!(!full.pending);
    assert_eq!(full.nodes.len(), COUNT);
    assert!(full.nodes.values().all(|row| row.title.starts_with("灯带校验")));
    assert_eq!(index_labels(&roots), stored, "no index rebuild");
    let ms = |time: std::time::Duration| time.as_secs_f64() * 1_000.0;
    println!(
        "display_titles notes={COUNT} format_ms={:.2} reopen_ms={:.2} first_projection_ms={:.2} first_nodes={} complete_ms={:.2} cache_version={}",
        ms(parse_time),
        ms(index_time),
        ms(first_time),
        first.nodes.len(),
        ms(total_time),
        stored.0,
    );
}

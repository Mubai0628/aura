use super::*;
use aura_domain_common::WorkspacePath;
use std::fs;

mod preview_baseline;
mod robustness;
mod scanning;
mod timing;

fn aura_note(body: impl AsRef<str>) -> String {
    let mut meta = MemoryMetadata::new(MemoryScope::Global, "experience".into());
    meta.id = MemoryId::new();
    let doc = MemoryDocument { metadata: meta, body: body.as_ref().to_owned() };
    render(&doc).expect("valid Aura v1 note")
}

struct Fixture {
    _temp: tempfile::TempDir,
    roots: VaultRoots,
    source: PathBuf,
}

impl Fixture {
    fn new() -> Self {
        let temp = tempfile::tempdir().expect("isolated Vault and sources");
        let source = temp.path().join("source");
        fs::create_dir(&source).expect("source folder");
        let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
        Self { _temp: temp, roots, source }
    }

    fn write(&self, name: &str, bytes: impl AsRef<[u8]>) {
        fs::write(self.source.join(name), bytes).expect("fixture source");
    }

    fn memory(&self) -> MemoryService {
        MemoryService::new(self.roots.clone())
    }

    fn write_aura(&self, name: &str, body: impl AsRef<str>) {
        self.write(name, aura_note(body));
    }

    fn request(&self) -> MemoryImportPrepare {
        MemoryImportPrepare {
            vault: MemoryVaultRequest { scope: MemoryScope::Global, workspace_id: None },
            kind: MemoryImportKind::Folder,
            mode: MemoryImportMode::AuraNative,
            paths: vec![self.source.to_str().expect("UTF-8 fixture").into()],
        }
    }

    fn request_mode(&self, mode: MemoryImportMode) -> MemoryImportPrepare {
        MemoryImportPrepare {
            vault: MemoryVaultRequest { scope: MemoryScope::Global, workspace_id: None },
            kind: MemoryImportKind::Folder,
            mode,
            paths: vec![self.source.to_str().expect("UTF-8 fixture").into()],
        }
    }

    fn preview_mode(
        &self,
        memory: &MemoryService,
        vault: &Vault,
        mode: MemoryImportMode,
    ) -> MemoryImportView {
        let mut view = memory
            .prepare_import(vault, &self.request_mode(mode))
            .expect("read selected notes")
            .task
            .expect("task");
        while view.phase == MemoryImportPhase::Scanning {
            view = memory
                .scan_import(vault, view.task_id, 0)
                .expect("check one batch")
                .task
                .expect("task");
        }
        view
    }

    fn preview(&self, memory: &MemoryService, vault: &Vault) -> MemoryImportView {
        let mut view = memory
            .prepare_import(vault, &self.request())
            .expect("read selected notes")
            .task
            .expect("task");
        while view.phase == MemoryImportPhase::Scanning {
            view = memory
                .scan_import(vault, view.task_id, 0)
                .expect("check one batch")
                .task
                .expect("task");
        }
        view
    }

    fn confirm(&self, vault: &Vault, preview: &MemoryImportView, include: Vec<u32>) {
        vault
            .confirm_import(&MemoryImportConfirm {
                vault: self.request().vault,
                task_id: preview.task_id,
                include,
                exclude: vec![],
            })
            .expect("commit selection");
    }
}

#[test]
fn imports_keep_source_bytes_and_preview_similar_duplicates_credentials_and_dates() {
    let fixture = Fixture::new();
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let existing = "# Slate repeat\nAmber quill graphite notebook storage archives folding paper binds records.";
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("experience/known.md").expect("existing path"),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "experience".into()),
                    body: existing.into(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("existing note");
    let marker = ["ghp_", &"R7z8X3y4".repeat(5)].concat();
    for (name, content) in [
        ("01-duplicate.md", format!("\r\n{}\r\n", existing.replace('\n', "\r\n"))),
        ("02-similar.markdown", format!("{existing} Extra.")),
        ("03-secret.md", format!("# Private ledger\nA passage.\n{marker}")),
        (
            "04-ordinary.txt",
            "---\ncreated: 2022-10-04\ncategory: bad\ntags: [untrusted]\n---\nMinute stone gates."
                .into(),
        ),
        ("05-copy.txt", "Minute stone gates.\n".into()),
        ("06-empty.txt", "  ".into()),
    ] {
        fixture.write(name, content);
    }
    fixture.write("07-encoding.txt", [0xff, 0xff, 0x00]);
    fixture.write("08-big.txt", vec![b'q'; MAX_NOTE_BYTES + 1]);
    let ingest_start = UtcTimestamp::now();
    let preview = fixture.preview_mode(&memory, &vault, MemoryImportMode::OtherAgent);
    let rows = &preview.entries;
    assert!(rows[0].duplicate && !rows[0].selected);
    assert!(rows[1].similar && !rows[1].duplicate && rows[1].selected);
    assert!(rows[2].credentials && !rows[2].selected);
    assert!(rows[2].time_unknown && rows[2].created_at >= Some(ingest_start));
    assert_eq!(rows[3].created_at.expect("source time").to_string(), "2022-10-04T00:00:00Z");
    assert!(!rows[3].time_unknown);
    assert!(rows[4].duplicate && !rows[4].selected);
    for (row, reason) in rows[5..].iter().zip(["没有", "UTF-8", "1 MiB"]) {
        assert!(
            !row.selected && row.issue.as_ref().is_some_and(|message| message.contains(reason))
        );
    }
    let before = fs::read(fixture.source.join("04-ordinary.txt")).expect("source");
    fixture.confirm(&vault, &preview, vec![2]);
    let status = vault.import_status(None).expect("confirmed other_agent task").task.expect("task");
    assert_eq!(status.phase, MemoryImportPhase::Running);
    assert_eq!(status.selected, 3);
    assert_eq!(fs::read(fixture.source.join("04-ordinary.txt")).expect("untouched source"), before);
    // In OtherAgent mode, synchronous advance_import refuses so the model organizer owns commits.
    assert!(memory.advance_import(&vault, preview.task_id).is_err());
}

#[test]
fn preview_recognizes_chinese_paraphrases_and_changes_at_the_end() {
    let fixture = Fixture::new();
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let shared = "生产环境只用蓝绿部署，回滚前先在预发环境验证，发布记录写入审计台账";
    let existing = format!("# 发布规程\n{shared}，数据库迁移必须可逆。");
    vault
        .write(
            &[MemoryWrite {
                path: WorkspacePath::parse("experience/release.md").expect("existing path"),
                note: MemoryDocument {
                    metadata: MemoryMetadata::new(MemoryScope::Global, "experience".into()),
                    body: existing.clone(),
                },
                expected_hash: None,
            }],
            &WriteActor::default(),
        )
        .expect("existing note");
    fixture.write_aura("01-paraphrase.md", format!("# 发布规程\n{shared}，数据库迁移必须可回滚。"));
    fixture.write_aura("02-extension.md", format!("{existing}通知值班同事。"));
    fixture.write_aura("03-unrelated.md", "# 夏季苗圃\n扦插薄荷需遮阴，根部保湿，清晨移栽到花盆。");

    let rows = fixture.preview(&memory, &vault).entries;
    assert_eq!(
        rows.iter().map(|row| (row.similar, row.duplicate)).collect::<Vec<_>>(),
        vec![(true, false), (true, false), (false, false)],
        "{rows:#?}",
    );
}

#[test]
fn an_import_skips_only_the_source_that_changed_since_preview() {
    let fixture = Fixture::new();
    for name in ["01-lantern.md", "02-compass.md", "03-canopy.txt"] {
        fixture.write_aura(name, format!("Original field notes for {name}."));
    }
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let preview = fixture.preview(&memory, &vault);
    fixture.confirm(&vault, &preview, vec![]);
    fixture.write_aura("02-compass.md", "The source was edited after approval.");

    let complete = memory
        .advance_import(&vault, preview.task_id)
        .expect("finish import")
        .task
        .expect("completed import receipt");
    assert_eq!(complete.phase, MemoryImportPhase::Complete);
    assert_eq!((complete.imported, complete.selected), (2, 3));
    let changed = complete
        .entries
        .iter()
        .find(|row| row.name == "02-compass.md")
        .expect("changed source in the receipt");
    assert_eq!(changed.issue.as_deref(), Some("来源已变化，请重新预览。"));
    assert_eq!(vault.status().expect("Vault count").valid, 2);
    let imported = vault
        .timeline(&Default::default())
        .expect("import history")
        .entries
        .into_iter()
        .filter_map(|row| row.import_source.map(|source| source.filename))
        .collect::<BTreeSet<_>>();
    assert_eq!(imported, BTreeSet::from(["01-lantern.md".into(), "03-canopy.txt".into()]));
    let reopened =
        vault.import_status(None).expect("read the saved receipt").task.expect("saved import task");
    assert_eq!(
        reopened
            .entries
            .iter()
            .find(|row| row.index == changed.index)
            .expect("skipped source after reopening")
            .issue,
        changed.issue
    );
}

#[test]
fn folder_preview_lists_unreadable_files_with_their_reasons() {
    use std::os::windows::fs::OpenOptionsExt;

    let fixture = Fixture::new();
    fixture.write_aura("01-ordinary.md", "Harbor notebooks for lunar cartography.");
    fixture.write_aura("02-linked.md", "Linked record.");
    fixture.write_aura("03-busy.txt", "Open with exclusive access.");
    fs::hard_link(fixture.source.join("02-linked.md"), fixture._temp.path().join("other.md"))
        .expect("multiple links");
    let _exclusive = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(fixture.source.join("03-busy.txt"))
        .expect("exclusive file handle");
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("destination");
    let preview = fixture.preview(&memory, &vault);
    assert_eq!((preview.total, preview.selected), (3, 1));
    assert!(preview.entries[0].selected && preview.entries[0].issue.is_none());
    for (row, (name, reason)) in
        preview.entries[1..].iter().zip([("02-linked.md", "硬链接"), ("03-busy.txt", "占用")])
    {
        assert_eq!(row.name, name);
        assert!(
            !row.selected && row.issue.as_ref().is_some_and(|issue| issue.contains(reason)),
            "{row:?}"
        );
    }
}

#[test]
fn unfinished_receipt_survives_reopening_and_cancels_remaining_batches() {
    let fixture = Fixture::new();
    for i in 0..BATCH + 3 {
        fixture.write_aura(&format!("{i:03}.md"), format!("# Source {i}\nUnique value {i}."));
    }
    let task_id;
    {
        let memory = fixture.memory();
        let vault = memory.global_vault().expect("Vault");
        let preview = fixture.preview(&memory, &vault);
        task_id = preview.task_id;
        fixture.confirm(&vault, &preview, vec![]);
        let pending = vault.import_task(task_id).expect("receipt before first batch");
        let batch =
            memory.advance_import(&vault, task_id).expect("first batch").task.expect("task");
        assert_eq!(batch.phase, MemoryImportPhase::Running);
        assert_eq!(batch.imported as usize, BATCH);
        // Losing the import receipt after the durable note journal commits can leave old progress.
        vault.save_import(&pending).expect("interrupted after file commit");
    }
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("reopen cached Vault");
    let resumed = memory
        .advance_import(&vault, task_id)
        .expect("recover committed batch")
        .task
        .expect("task");
    assert_eq!(resumed.imported as usize, BATCH);
    assert_eq!(resumed.phase, MemoryImportPhase::Running);
    assert_eq!(vault.status().expect("count").valid, BATCH as u64);
    let mut pending = vault.import_task(task_id).expect("pending receipt");
    for candidate in &mut pending.candidates {
        candidate.imported = false;
    }
    vault.save_import(&pending).expect("cancel after restart before saving progress");
    let stopped = vault.cancel_import(task_id).expect("cancel").task.expect("task");
    assert_eq!(stopped.phase, MemoryImportPhase::Cancelled);
    assert_eq!(stopped.imported as usize, BATCH);
    memory.advance_import(&vault, task_id).expect("stale worker is harmless");
    assert_eq!(vault.status().expect("count").valid, BATCH as u64);
}

#[test]
fn import_refuses_vault_sources_skips_hidden_subdirectories_and_honours_capacity() {
    let fixture = Fixture::new();
    fs::create_dir_all(fixture.source.join(".hidden")).expect("hidden folder");
    fs::write(fixture.source.join(".hidden/skip.md"), "never listed").expect("hidden note");
    let project = fixture.source.join("project/.memories");
    fs::create_dir_all(&project).expect("another Vault");
    fs::write(project.join("other.md"), "do not import").expect("other Vault source");
    fixture.write_aura("ordinary.md", "Safe content.");
    fs::create_dir(&fixture.roots.global).expect("destination");
    for i in 0..MAX_USER_NOTES {
        fs::write(fixture.roots.global.join(format!("{i}.md")), "").expect("counted user file");
    }
    let memory = fixture.memory();
    let vault = memory.global_vault().expect("full Vault");
    let mut request = fixture.request();
    for path in [
        fixture.roots.global.to_string_lossy().into_owned(),
        project.to_string_lossy().into_owned(),
        r"\\import-fixture.invalid\share".to_owned(),
    ] {
        request.paths = vec![path];
        assert!(matches!(
            memory.prepare_import(&vault, &request),
            Err(MemoryError::ImportLocation)
        ));
    }
    let preview = fixture.preview(&memory, &vault);
    assert_eq!(preview.total, 1);
    assert_eq!(preview.selected, 0);
    assert!(preview.entries[0].issue.as_ref().is_some_and(|message| message.contains("容量")));
    assert!(
        vault
            .confirm_import(&MemoryImportConfirm {
                vault: fixture.request().vault,
                task_id: preview.task_id,
                include: vec![0],
                exclude: vec![],
            })
            .is_err()
    );
}

#[cfg(feature = "test-fixtures")]
#[test]
fn import_does_not_invoke_a_configured_loopback_encoder() {
    use crate::semantic::{HybridProfile, SemanticEngine};
    use aura_memory_embedding::{
        EmbeddingInput, EmbeddingSource, OnlineSource, fixture::DeterministicSource,
    };
    use std::{
        io::Write,
        net::{TcpListener, TcpStream},
        sync::{
            Arc,
            atomic::{AtomicUsize, Ordering},
        },
    };
    let fixture = Fixture::new();
    fixture.write_aura("ordinary.md", "# Imported witness\nIsolated synthetic text.");
    let memory = fixture.memory();
    let socket = TcpListener::bind(("127.0.0.1", 0)).expect("loopback server");
    socket.set_nonblocking(true).expect("only inspect already recorded requests");
    let address = socket.local_addr().expect("loopback address");
    let calls = Arc::new(AtomicUsize::new(0));
    let encoded = calls.clone();
    let fixture_space =
        DeterministicSource::new("import-loopback", 2, 512, |_: EmbeddingInput<'_>| {
            Ok(vec![1.0, 0.0])
        })
        .expect("fixture space");
    let source = Arc::new(OnlineSource::new(fixture_space.space().clone(), move |_| {
        encoded.fetch_add(1, Ordering::Relaxed);
        let mut socket = TcpStream::connect(address).expect("test provider");
        socket.write_all(b"POST /embeddings HTTP/1.0\r\n\r\n").expect("loopback request");
        Ok(vec![1.0, 0.0])
    }));
    memory.install_semantic_engine(SemanticEngine::manual(
        move || Ok(Some(source.clone())),
        HybridProfile::default(),
    ));
    let vault = memory.global_vault().expect("destination");
    let preview = fixture.preview(&memory, &vault);
    fixture.confirm(&vault, &preview, vec![]);
    memory.advance_import(&vault, preview.task_id).expect("import");
    assert_eq!(calls.load(Ordering::Relaxed), 0);
    assert_eq!(
        socket.accept().expect_err("no outbound file content").kind(),
        std::io::ErrorKind::WouldBlock
    );
}

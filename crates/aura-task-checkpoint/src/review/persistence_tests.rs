//! Exercise the persisted change plan against a real temporary working tree and file publisher.
use super::*;
use aura_fs_tools::FsToolPolicy;
use aura_persistence::{PersistenceCoordinator, PersistenceOptions, PersistenceStartup};
use aura_workspace::{WorkspaceRuntime, WorkspaceRuntimeOptions};
use aura_workspace_domain::{SessionSummary, WorkspaceCreateCommand};
use std::fs;

mod round_trip;

struct Checkout {
    ledger: Ledger,
    resolver: Arc<SecurePathResolver>,
    service: Arc<FsToolService>,
    turn: TurnTaskId,
    root: tempfile::TempDir,
    data: tempfile::TempDir,
}

impl Checkout {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let data = tempfile::tempdir()?;
        let git = std::env::var_os("AURA_GIT_TEST_BINARY")
            .unwrap_or_else(|| "C:/Program Files/Git/cmd/git.exe".into());
        let init = std::process::Command::new(git)
            .current_dir(root.path())
            .env("GIT_CONFIG_NOSYSTEM", "1")
            .env("GIT_CONFIG_GLOBAL", "NUL")
            .args(["init", "--initial-branch=main"])
            .output()?;
        ensure!(init.status.success(), "fixture git init failed");
        let db = data.path().join("aura.sqlite3");
        let PersistenceStartup::Ready(store) =
            PersistenceCoordinator::start(PersistenceOptions::new(
                db.clone(),
                data.path().join("artifacts"),
                RuntimeInstanceId::new(),
            ))?
        else {
            anyhow::bail!("new fixture database was not ready")
        };
        let store = Arc::new(store);
        let runtime =
            WorkspaceRuntime::open(Arc::clone(&store), WorkspaceRuntimeOptions::default())?;
        let registered = runtime.create(
            WorkspaceCreateCommand {
                selected_root: root.path().display().to_string(),
                display_name: "Restore plan".into(),
            },
            CorrelationId::new(),
        )?;
        runtime.wait_until_indexed(std::time::Duration::from_secs(60))?;
        let workspace = registered.workspace.workspace_id;
        let session = SessionId::new();
        store.upsert_workspace_session(
            store.workspace(workspace)?,
            SessionSummary {
                session_id: session,
                workspace_id: workspace,
                title: "Restore review".into(),
                state: "idle".into(),
            },
            CorrelationId::new(),
        )?;
        let resolver = runtime.resolver(workspace)?;
        let service = FsToolService::new(runtime, store, FsToolPolicy::default())?;
        Ok(Self {
            ledger: Ledger::new(&db, session, workspace),
            resolver,
            service,
            turn: TurnTaskId::new(),
            root,
            data,
        })
    }

    fn reloaded(&self) -> Ledger {
        Ledger::new(
            &self.data.path().join("aura.sqlite3"),
            self.ledger.session,
            self.ledger.workspace,
        )
    }

    fn edit(&self, name: &str, text: &str) -> Result<()> {
        fs::write(self.root.path().join(name), text)?;
        Ok(())
    }

    fn record(&self, edits: &[(&str, Option<&str>)], complete: bool) -> Result<()> {
        let mut targets = Vec::new();
        for (name, text) in edits {
            let path = WorkspacePath::parse(name)?;
            targets.push(CheckpointTarget {
                input: text
                    .map_or(CheckpointInput::Absent, |s| CheckpointInput::Bytes(s.as_bytes())),
                before: snapshots::read(&self.resolver, &path)?.hash(),
                path,
                after: text.map(|s| ContentHash::blake3(s.as_bytes())),
                directory: false,
            });
        }
        let commit =
            self.ledger.capture(&self.resolver, &targets, self.turn, SecurityOperationId::new())?;
        for (name, text) in edits {
            match text {
                Some(value) => self.edit(name, value)?,
                None => fs::remove_file(self.root.path().join(name))?,
            }
        }
        if complete {
            commit(&self.resolver).map_err(anyhow::Error::msg)?;
        }
        Ok(())
    }

    fn request(&self, plan: &Plan, names: &[&str]) -> AgentChangeRestore {
        AgentChangeRestore {
            session_id: self.ledger.session,
            turn_task_id: self.turn,
            revision: plan.preview.revision.clone(),
            confirmed_through: None,
            since_user_event_id: None,
            reapply: false,
            paths: names.iter().map(|s| WorkspacePath::parse(s).expect("fixture path")).collect(),
        }
    }
    fn read(&self) -> Result<Plan> {
        self.reloaded().plan(&self.resolver, &[self.turn], &[])
    }
    fn apply(&self, request: &AgentChangeRestore) -> Result<AgentChangePreview> {
        self.apply_to(&[self.turn], request)
    }

    fn apply_to(
        &self,
        turns: &[TurnTaskId],
        request: &AgentChangeRestore,
    ) -> Result<AgentChangePreview> {
        // Restores share a nonblocking publication claim in the product.
        static SERIAL: std::sync::Mutex<()> = std::sync::Mutex::new(());
        let _guard = SERIAL.lock().expect("fixture serialization");
        self.reloaded().restore(&self.resolver, &self.service, turns, &[], request)
    }
}

#[test]
fn planned_rollback_survives_a_lost_receipt_and_never_restores_over_a_new_edit() -> Result<()> {
    let tree = Checkout::new()?;
    tree.edit("a.txt", "user A\n")?;
    tree.edit("b.txt", "user B\n")?;
    tree.record(
        &[("a.txt", Some("agent A\n")), ("b.txt", None), ("c.txt", Some("agent C\n"))],
        true,
    )?;
    let first = tree.read()?;
    assert_eq!(first.rows.len(), 3);
    assert_eq!(first.rows[0].entry.kind, Kind::Changed);
    assert_eq!(first.rows[1].entry.kind, Kind::Deleted);
    assert_eq!(first.rows[2].entry.kind, Kind::Created);
    assert!(first.rows.iter().all(|r| r.entry.can_restore));
    let stale = tree.request(&first, &["a.txt", "b.txt", "c.txt"]);
    // Simulate process loss between restoring a.txt and storing its completion receipt.
    for row in &first.rows {
        tree.ledger.mark(row, &first.preview.revision, None)?;
    }
    tree.edit("a.txt", "user A\n")?;
    let refresh = tree.read()?;
    assert_eq!(refresh.rows[0].entry.kind, Kind::Restored);
    assert_eq!(refresh.rows[1].entry.kind, Kind::Interrupted);
    assert_eq!(refresh.rows[2].entry.kind, Kind::Interrupted);
    let pending = tree.request(&refresh, &["b.txt", "c.txt"]);
    tree.edit("c.txt", "edited by another session\n")?;
    for request in [stale, pending] {
        let failure = tree.apply(&request).expect_err("stale preview must be refused");
        assert!(failure.to_string().contains("checkpoint.stale"), "{failure}");
        assert!(!tree.root.path().join("b.txt").exists());
    }
    let verified = tree.read()?;
    assert_eq!(verified.rows[2].entry.kind, Kind::Conflict);
    let result = tree.apply(&tree.request(&verified, &["b.txt"]))?;
    assert_eq!(result.entries[1].kind, Kind::Restored);
    for (name, expected) in
        [("a.txt", "user A\n"), ("b.txt", "user B\n"), ("c.txt", "edited by another session\n")]
    {
        assert_eq!(fs::read_to_string(tree.root.path().join(name))?, expected);
    }
    assert!(!tree.root.path().join(".git/index").exists());
    Ok(())
}

/// Replacing an original with a second file must be reversible even when
/// another application opens the original without write or delete sharing.
#[cfg(windows)]
#[test]
fn interrupted_restore_keeps_the_new_copy_until_original_writes_succeed() -> Result<()> {
    use std::os::windows::fs::OpenOptionsExt;
    let tree = Checkout::new()?;
    tree.edit("source.txt", "original details\n")?;
    tree.record(
        &[("copy.txt", Some("original details\n")), ("source.txt", Some("summary\n"))],
        true,
    )?;
    let source = tree.root.path().join("source.txt");
    let copy = tree.root.path().join("copy.txt");
    let selected = ["copy.txt", "source.txt"];
    let plan = tree.read()?;
    assert!(plan.rows.iter().all(|row| row.entry.can_restore));
    let held = fs::OpenOptions::new().read(true).share_mode(1).open(&source)?;
    let receipt = tree.apply(&tree.request(&plan, &selected))?;
    assert!(receipt.entries.iter().any(|item| item.kind == Kind::Interrupted));
    assert_eq!(fs::read_to_string(&source)?, "summary\n");
    assert!(copy.is_file(), "a failed rewrite must leave the new copy in place");
    let interrupted = receipt
        .entries
        .iter()
        .find(|entry| entry.path.as_str() == "copy.txt")
        .expect("retained copy");
    assert!(interrupted.can_restore);
    assert!(
        interrupted.reason.as_deref().is_some_and(|reason| reason.contains("移除")),
        "the next preview must still identify the destructive choice after an interruption"
    );
    assert_eq!(fs::read_to_string(&copy)?, "original details\n");
    drop(held);
    let retry = tree.read()?;
    let result = tree.apply(&tree.request(&retry, &selected))?;
    assert!(result.entries.iter().all(|item| item.kind == Kind::Restored));
    assert!(!copy.exists());
    assert_eq!(fs::read_to_string(&source)?, "original details\n");
    Ok(())
}

#[test]
fn absent_postimage_never_confers_ownership_even_if_current_bytes_match() -> Result<()> {
    let tree = Checkout::new()?;
    tree.record(&[("without-receipt.txt", Some("agent\n"))], false)?;
    let pending = tree.read()?;
    let entry = &pending.rows[0].entry;
    assert_eq!(entry.kind, Kind::Conflict);
    assert!(!entry.can_restore);
    assert!(entry.reason.as_ref().is_some_and(|v| v.contains("回执")));
    Ok(())
}

#[test]
fn a_busy_session_can_keep_writing_while_the_profile_has_space() -> Result<()> {
    let tree = Checkout::new()?;
    tree.record(&[("x.txt", Some("first\n"))], true)?;
    let folder = tree.ledger.dir();
    vault::folder(&folder, true)?;
    for n in 0..9 {
        fs::File::create_new(folder.join(format!("occupied-{n}.sealed")))?
            .set_len(8 * 1024 * 1024)?;
    }
    tree.record(&[("x.txt", Some("second\n"))], true)?;
    assert!(tree.read()?.rows[0].entry.can_restore);
    Ok(())
}

#[test]
fn repeated_small_edits_share_bytes_without_losing_the_original() -> Result<()> {
    let tree = Checkout::new()?;
    let original = (0..1500)
        .map(|n| format!("let field_{n} = \"value {n} of the local document\";\n"))
        .collect::<String>();
    tree.edit("doc.txt", &original)?;
    for rev in 0..7 {
        tree.record(&[("doc.txt", Some(&format!("// {rev}\n{original}")))], true)?;
    }
    fn size(dir: &Path) -> Result<u64> {
        let mut total = 0;
        for item in fs::read_dir(dir)? {
            let item = item?;
            if item.file_type()?.is_file() {
                let data = fs::read(item.path())?;
                assert!(!data.windows(14).any(|s| s == b"local document"));
                total += data.len() as u64;
            } else {
                total += size(&item.path())?;
            }
        }
        Ok(total)
    }
    let total = size(&tree.ledger.root)?;
    assert!(
        total < 3 * original.len() as u64,
        "stored {total} for seven edits of {} bytes",
        original.len()
    );
    let first = tree.read()?;
    tree.apply(&tree.request(&first, &["doc.txt"]))?;
    assert_eq!(fs::read_to_string(tree.root.path().join("doc.txt"))?, original);
    Ok(())
}

#[test]
fn a_larger_postimage_that_will_not_fit_stops_the_write_at_admission() -> Result<()> {
    let tree = Checkout::new()?;
    tree.record(&[("first.txt", Some("one\n"))], true)?;
    // Leave room for one small publication but not the larger postimage.
    let dir = tree.ledger.dir();
    vault::folder(&dir, true)?;
    let store = vault::Vault::open(&tree.ledger.root)?;
    policy::set(
        &store.db,
        &aura_agent_domain::CheckpointPolicy {
            soft_limit_mib: 32,
            hard_limit_mib: 64,
            ..Default::default()
        },
    )?;
    let remaining = 64 * policy::MIB - vault::footprint(&store.db)? - 48 * 1024;
    drop(store);
    fs::File::create_new(dir.join("reserved.sealed"))?.set_len(remaining)?;
    let path = WorkspacePath::parse("new.txt")?;
    let publish = |text: String| {
        aura_fs_tools::with_checkpoint(
            tree.ledger.clone().observer(tree.turn, SecurityOperationId::new()),
            || {
                tree.ledger.publish(
                    &tree.service,
                    &path,
                    &Snapshot { id: None, text: None },
                    &Snapshot { id: None, text: Some(text) },
                )
            },
        )
    };
    // Admission must cover the worst case even if this fixture compresses well.
    let error = publish("\t".repeat(32 * 1024)).expect_err("postimage exceeds the quota");
    assert!(
        !tree.root.path().join("new.txt").exists(),
        "file was published before admission failed"
    );
    assert!(error.to_string().contains("checkpoint.quota"), "{error}");
    publish("still fits\n".into())?;
    let plan = tree.read()?;
    let saved = tree.apply(&tree.request(&plan, &["new.txt"]))?;
    assert!(saved.entries.iter().any(|entry| entry.kind == Kind::Restored));
    assert!(!tree.root.path().join("new.txt").exists());
    Ok(())
}

#[test]
fn copying_from_a_private_name_does_not_seal_its_contents_under_a_public_name() -> Result<()> {
    let tree = Checkout::new()?;
    let text = "sensitive by filename alone\n";
    tree.edit(".env.sample", text)?;
    let source = WorkspaceFileTarget { path: WorkspacePath::parse(".env.sample")? };
    let destination = WorkspaceFileTarget { path: WorkspacePath::parse("example.txt")? };
    let result = aura_fs_tools::with_checkpoint(
        tree.ledger.clone().observer(tree.turn, SecurityOperationId::new()),
        || {
            tree.service.copy(
                aura_workspace_domain::FsCopyRequest {
                    workspace_id: tree.ledger.workspace,
                    session_id: tree.ledger.session,
                    source,
                    destination,
                    source_expected: FsExpectedState::FileHash {
                        hash: ContentHash::blake3(text.as_bytes()),
                    },
                    destination_expected: FsExpectedState::Absent,
                },
                CorrelationId::new(),
            )
        },
    )?;
    assert_eq!(result.disposition, FsMutationDisposition::Applied);
    assert_eq!(fs::read_to_string(tree.root.path().join("example.txt"))?, text);
    let mut count = 0;
    tree.ledger.visit(&[tree.turn], |_, receipt| {
        count += 1;
        assert!(receipt.changes.iter().all(|change| change.after.is_none()));
        Ok(())
    })?;
    assert_eq!(count, 1);
    let plan = tree.read()?;
    assert!(plan.rows.iter().all(|row| !row.entry.can_restore && row.entry.reason.is_some()));
    Ok(())
}

#[test]
fn abandoned_publisher_keeps_its_before_image_but_not_a_permanent_reservation() -> Result<()> {
    let tree = Checkout::new()?;
    tree.edit("a.txt", "prior\n")?;
    tree.record(&[("a.txt", Some("unsettled\n"))], false)?;
    let ledger = tree.reloaded();
    let mut count = 0;
    ledger.visit(&[tree.turn], |_, record| {
        assert!(!record.completed);
        assert_eq!(
            record.changes[0].before.as_ref().and_then(|s| s.text.as_deref()),
            Some("prior\n")
        );
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 1);
    let store = crate::vault::Vault::open(&ledger.root)?;
    assert_eq!(crate::vault::reserved(&store.db)?, 0);
    assert!(!tree.read()?.preview.entries[0].can_restore);
    Ok(())
}

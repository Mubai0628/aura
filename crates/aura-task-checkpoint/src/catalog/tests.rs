use super::*;
use aura_workspace_domain::SessionSummary;

struct Sample {
    _root: tempfile::TempDir,
    path: PathBuf,
    ledger: Ledger,
    activity: Vec<CheckpointActivity>,
}
const DAY: u64 = 86400;
impl Sample {
    fn new() -> Result<Self> {
        let root = tempfile::tempdir()?;
        let path = root.path().join("aura.db");
        let ledger = Ledger::new(&path, SessionId::new(), WorkspaceId::new());
        Ok(Self { _root: root, path, ledger, activity: vec![] })
    }
    fn plan(&self, days: u64, policy: Option<CheckpointPolicy>) -> Result<Plan> {
        let labels = WorkspaceSessionProjection {
            workspaces: vec![],
            worktrees: vec![],
            sessions: vec![SessionSummary {
                session_id: self.ledger.session,
                workspace_id: self.ledger.workspace,
                title: "记录检查".into(),
                state: "idle".into(),
            }],
        };
        Inventory::inspect(&self.path)?.at(
            labels,
            &self.activity,
            policy,
            policy::now() + days * DAY,
        )
    }
    fn add(&mut self, text: &str, after: &str, completed: bool) -> Result<CheckpointActivity> {
        let turn = TurnTaskId::new();
        let scope =
            FileIdentity { volume_serial_number: "volume".into(), file_id: "object".into() };
        let image = |s: &str| Snapshot { id: Some(scope.clone()), text: Some(s.to_owned()) };
        let mut r = Record {
            turn,
            operation: SecurityOperationId::new(),
            scope: scope.clone(),
            completed: false,
            changes: vec![Change {
                path: WorkspacePath::parse("note.txt")?,
                git: None,
                before: Some(image(text)),
                expected: Some(ContentHash::blake3(after.as_bytes())),
                after: None,
                reason: None,
                rollback: None,
            }],
        };
        let ticket = self.ledger.reserve(&r, after.len())?;
        r.completed = true;
        r.changes[0].after = Some(image(after));
        self.ledger.complete(&ticket, &r)?;
        let status = CheckpointActivity {
            session: self.ledger.session,
            workspace: self.ledger.workspace,
            turn,
            root: EventId::new(),
            completed,
        };
        self.activity.push(status);
        Ok(status)
    }
}

fn pin(a: CheckpointActivity, pinned: bool) -> CheckpointAction {
    CheckpointAction::Pin { session_id: a.session, root_user_event_id: a.root, pinned }
}
fn query() -> CheckpointQuery {
    CheckpointQuery { view: CheckpointScope::Projects, offset: 0, simulate: None }
}
fn commit(plan: Plan, change: CheckpointAction) -> Result<CheckpointResult> {
    let expected_revision = plan.revision.clone();
    plan.execute(CheckpointCommand { expected_revision, change })
}

#[test]
fn expiration_respects_pins_interruptions_shared_bases_and_review_revisions() -> Result<()> {
    let mut sample = Sample::new()?;
    let baseline =
        (0..2500).map(|i| format!("export const a{i} = {};\n", i * 19)).collect::<String>();
    let changed = format!("{baseline}// after one\n");
    let final_text = format!("{baseline}// after two\n");
    sample.add(&baseline, &changed, true)?;
    let keep = sample.add(&changed, &final_text, true)?;
    sample.add("start", "incomplete", false)?;
    let stale = sample.plan(31, None)?;
    assert_eq!(stale.overview(&query())?.usage.reclaimable_tasks, 2);
    commit(sample.plan(0, None)?, pin(keep, true))?;
    assert!(commit(stale, CheckpointAction::Clean).is_err());
    let aged = sample.plan(31, None)?;
    let report = aged.overview(&query())?;
    assert_eq!(report.usage.pinned, 1);
    assert_eq!(report.usage.protected, 1);
    assert_eq!(report.usage.reclaimable_tasks, 1);
    assert!(report.usage.reclaimable_bytes < report.usage.bytes / 2);
    assert_eq!(aged.sweep(8)?.removed_tasks, 1);
    let mut found = 0;
    sample.ledger.visit(&[keep.turn], |_, r| {
        assert_eq!(
            r.changes[0].before.as_ref().and_then(|image| image.text.as_deref()),
            Some(changed.as_str())
        );
        assert_eq!(
            r.changes[0].after.as_ref().and_then(|image| image.text.as_deref()),
            Some(final_text.as_str())
        );
        found += 1;
        Ok(())
    })?;
    assert_eq!(found, 1);
    assert!(
        commit(
            sample.plan(31, None)?,
            CheckpointAction::Remove { session_id: keep.session, root_user_event_id: keep.root }
        )
        .is_err()
    );
    commit(sample.plan(31, None)?, pin(keep, false))?;
    assert_eq!(commit(sample.plan(31, None)?, CheckpointAction::Clean)?.removed_tasks, 1);
    assert_eq!(sample.plan(31, None)?.overview(&query())?.usage.tasks, 1);
    Ok(())
}

#[test]
fn pending_attempts_of_one_original_request_form_one_protected_point() -> Result<()> {
    let mut s = Sample::new()?;
    let t = s.add("one", "two", true)?;
    s.add("two", "three", false)?;
    s.activity[1].root = t.root;
    let remove = CheckpointAction::Remove { session_id: t.session, root_user_event_id: t.root };
    let r = s.plan(90, None)?.overview(&query())?;
    assert_eq!((r.usage.tasks, r.usage.protected, r.usage.reclaimable_tasks), (1, 1, 0));
    assert!(commit(s.plan(90, None)?, remove.clone()).is_err());
    s.activity[1].completed = true;
    assert_eq!(commit(s.plan(0, None)?, remove)?.removed_tasks, 1);
    assert!(Inventory::inspect(&s.path)?.attempts().is_empty());
    Ok(())
}

#[test]
fn preview_is_not_a_write_and_background_uses_only_committed_limits() -> Result<()> {
    let mut s = Sample::new()?;
    let policy = CheckpointPolicy {
        retention_days: 7,
        recent_tasks: 1,
        soft_limit_mib: 16,
        hard_limit_mib: 64,
    };
    let _ = s.plan(0, Some(policy))?;
    assert!(!s.ledger.root.exists());
    let t = s.add("one", "two", true)?;
    s.add("three", "four", true)?;
    assert_eq!(s.plan(10, None)?.overview(&query())?.usage.reclaimable_tasks, 0);
    assert_eq!(s.plan(10, Some(policy))?.overview(&query())?.usage.reclaimable_tasks, 2);
    assert!(s.plan(10, Some(policy))?.sweep(1).is_err());
    assert!(commit(s.plan(10, None)?, CheckpointAction::Configure { policy }).is_err());
    commit(s.plan(10, Some(policy))?, CheckpointAction::Configure { policy })?;
    assert_eq!(s.plan(0, None)?.overview(&query())?.policy, policy);
    assert!(s.plan(0, Some(CheckpointPolicy { soft_limit_mib: 64, ..policy })).is_err());
    // Occupied anonymous legacy space must not be removed on authority of a clock.
    vault::folder(&s.ledger.dir(), true)?;
    std::fs::File::create_new(s.ledger.dir().join("unknown.sealed"))?.set_len(18 * policy::MIB)?;
    let pressure = s.plan(0, None)?;
    assert_eq!(pressure.points[&(t.session, t.root)].status, CheckpointStatus::Pressure);
    assert_eq!(pressure.sweep(1)?.removed_tasks, 1);
    assert_eq!(s.plan(0, None)?.overview(&query())?.usage.reclaimable_tasks, 0);
    assert_eq!(s.plan(8, None)?.sweep(1)?.removed_tasks, 1);
    assert!(s.ledger.dir().join("unknown.sealed").exists());
    Ok(())
}

#[test]
fn a_missing_or_rebound_owner_never_grants_a_cleanup() -> Result<()> {
    let mut s = Sample::new()?;
    s.add("one", "two", true)?;
    s.activity[0].workspace = WorkspaceId::new();
    assert_eq!(s.plan(99, None)?.sweep(10)?.removed_tasks, 0);
    s.activity.clear();
    assert_eq!(s.plan(99, None)?.sweep(10)?.removed_tasks, 0);
    assert_eq!(Inventory::inspect(&s.path)?.attempts().len(), 1);
    Ok(())
}

// Exercise the same SQLite, compression and user encryption as a real receipt.
// The normal case crosses a page boundary. A larger sample also measures the
// cost of looking up an individual receipt in a long history.
#[test]
fn paged_history_preserves_unread_versions_and_measures_targeted_access() -> Result<()> {
    use std::time::Instant;
    let count = std::env::var("AURA_TEST_CHECKPOINT_ROWS")
        .ok()
        .and_then(|n| n.parse::<u32>().ok())
        .unwrap_or(36)
        .clamp(36, 4096);
    let mut s = Sample::new()?;
    let start = Instant::now();
    for n in 0..count {
        s.add(&format!("version {n}"), &format!("version {}", n + 1), true)?;
    }
    let published = start.elapsed();
    let session_id = s.ledger.session;
    let query =
        CheckpointQuery { view: CheckpointScope::Tasks { session_id }, offset: 32, simulate: None };
    let start = Instant::now();
    let report = s.plan(0, None)?.overview(&query)?;
    let inspect = start.elapsed();
    assert_eq!(report.total_rows, count);
    assert_eq!(report.items.len(), (count - 32).min(32) as usize);
    let read = || -> Result<()> {
        let mut found = 0;
        s.ledger.visit(&[s.activity[1].turn], |_, r| {
            assert_eq!(
                r.changes[0].after.as_ref().and_then(|img| img.text.as_deref()),
                Some("version 2")
            );
            found += 1;
            Ok(())
        })?;
        assert_eq!(found, 1);
        Ok(())
    };
    let start = Instant::now();
    read()?;
    let cold = start.elapsed();
    let start = Instant::now();
    for _ in 0..8 {
        read()?;
    }
    let warm = start.elapsed() / 8;
    let old = s.plan(31, None)?;
    let start = Instant::now();
    let reclaimed = old.sweep(16)?;
    let cleanup = start.elapsed();
    assert_eq!(reclaimed.removed_tasks, 16);
    assert_eq!(s.plan(31, None)?.overview(&query)?.usage.tasks, count - 16);
    eprintln!(
        "checkpoint_history rows={count} db_bytes={} write={published:?} page={inspect:?} first_read={cold:?} mean_read={warm:?} clean16={cleanup:?}",
        report.used_bytes
    );
    Ok(())
}

#[test]
fn dense_text_rewrites_keep_verified_versions_with_bounded_storage_and_no_plaintext() -> Result<()>
{
    use std::time::Instant;
    let dense = |n: u8| -> Result<String> {
        let mut bytes = vec![0; 1024 * 1024];
        let mut h = blake3::Hasher::new();
        h.update(&[n]);
        h.finalize_xof().fill(&mut bytes);
        for b in &mut bytes {
            *b = 32 + *b % 95;
        }
        Ok(String::from_utf8(bytes)?)
    };
    let mut sample = Sample::new()?;
    let a = dense(1)?;
    let b = dense(2)?;
    let c = dense(3)?;
    let start = Instant::now();
    let first = sample.add(&a, &b, true)?;
    let second = sample.add(&b, &c, true)?;
    let elapsed = start.elapsed();
    let version = sample.plan(0, None)?.overview(&query())?;
    let file = std::fs::read(sample.ledger.root.join(vault::FILE))?;
    assert_eq!(file.len() as u64, version.used_bytes);
    assert!(version.used_bytes < 4 * policy::MIB);
    assert!(!file.windows(32).any(|s| s == &a.as_bytes()[..32]));
    assert!(!file.windows(8).any(|s| s == b"note.txt"));
    let start = Instant::now();
    let mut count = 0;
    sample.ledger.visit(&[first.turn, second.turn], |_, r| {
        let expected = if r.turn == first.turn { &b } else { &c };
        assert_eq!(
            r.changes[0]
                .after
                .as_ref()
                .and_then(|s| s.text.as_deref())
                .map(str::as_bytes)
                .map(blake3::hash),
            Some(blake3::hash(expected.as_bytes()))
        );
        count += 1;
        Ok(())
    })?;
    assert_eq!(count, 2);
    eprintln!(
        "checkpoint_dense edits=2 versions=3 plaintext=3145728 db_bytes={} write={elapsed:?} review={:?}",
        version.used_bytes,
        start.elapsed()
    );
    Ok(())
}

#[test]
fn interrupted_publication_keeps_the_preimage_and_rejects_a_cleanup_from_another_view() -> Result<()>
{
    let mut s = Sample::new()?;
    let t = s.add("before", "approved", true)?;
    let old = s.plan(60, None)?;
    let mut pending = None;
    s.ledger.visit(&[t.turn], |_, mut r| {
        r.completed = false;
        r.changes[0].after = None;
        pending = Some(r);
        Ok(())
    })?;
    let _pending = s.ledger.reserve(&pending.expect("prepared"), 12)?;
    assert!(old.sweep(16).is_err());
    let plan = s.plan(60, None)?;
    let report = plan.overview(&query())?;
    assert_eq!((report.usage.protected, report.usage.reclaimable_tasks), (1, 0));
    assert!(report.charged_bytes > report.used_bytes);
    assert_eq!(plan.sweep(16)?.removed_tasks, 0);
    let mut confirmed = 0;
    s.ledger.visit(&[t.turn], |_, r| {
        if !r.completed {
            assert_eq!(
                r.changes[0].before.as_ref().and_then(|image| image.text.as_deref()),
                Some("before")
            );
            confirmed += 1;
        }
        Ok(())
    })?;
    assert_eq!(confirmed, 1);
    Ok(())
}

// A tool can finish after another editor has already changed its output.
// Completion of the *task* must not make that ambiguous preimage disposable.
#[test]
fn a_reported_write_with_unverified_postimage_is_not_reclaimable() -> Result<()> {
    let mut s = Sample::new()?;
    let t = s.add("base", "first", true)?;
    let mut second = None;
    s.ledger.visit(&[t.turn], |_, mut record| {
        record.completed = false;
        record.operation = SecurityOperationId::new();
        record.changes[0].before = record.changes[0].after.take();
        record.changes[0].expected = Some(ContentHash::blake3(b"intended"));
        second = Some(record);
        Ok(())
    })?;
    let mut r = second.expect("prepared");
    let slot = s.ledger.reserve(&r, 8)?;
    r.completed = true;
    r.changes[0].reason = Some("unverified postimage".into());
    s.ledger.complete(&slot, &r)?;
    let plan = s.plan(90, None)?;
    let usage = plan.overview(&query())?.usage;
    assert_eq!((usage.tasks, usage.protected, usage.reclaimable_tasks), (1, 1, 0));
    assert_eq!(plan.sweep(8)?.removed_tasks, 0);
    assert_eq!(s.plan(0, None)?.overview(&query())?.usage.tasks, 1);
    Ok(())
}

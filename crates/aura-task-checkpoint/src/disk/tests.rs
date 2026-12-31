use super::*;
use crate::{codec, policy};
use aura_agent_domain::CheckpointPolicy;

fn record(turn: TurnTaskId, text: Option<String>) -> Record {
    let id = FileIdentity { volume_serial_number: "2".into(), file_id: "F".into() };
    let before = Snapshot { id: text.as_ref().map(|_| id.clone()), text };
    Record {
        turn,
        operation: SecurityOperationId::new(),
        scope: id,
        completed: false,
        changes: vec![Change {
            path: WorkspacePath::parse("note.txt").expect("fixture file"),
            git: None,
            expected: None,
            before: Some(before),
            after: None,
            reason: None,
            rollback: None,
        }],
    }
}

fn write(ledger: &Ledger, turn: TurnTaskId, text: &str) -> Result<Receipt> {
    let mut row = record(turn, Some(text.to_string()));
    let slot = ledger.reserve(&row, 0)?;
    row.completed = true;
    row.changes[0].after = Some(Snapshot { id: None, text: None });
    ledger.complete(&slot, &row)?;
    Ok(slot)
}

#[test]
fn the_last_global_reservation_is_not_spent_twice_and_completion_is_not_blocked() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let path = profile.path().join("aura.db");
    let ledger = Ledger::new(&path, SessionId::new(), WorkspaceId::new());
    let db = Vault::open(&ledger.root)?;
    policy::set(
        &db.db,
        &CheckpointPolicy { soft_limit_mib: 32, hard_limit_mib: 64, ..Default::default() },
    )?;
    vault::folder(&ledger.dir(), true)?;
    std::fs::File::create_new(ledger.dir().join("occupied.sealed"))?
        .set_len(64 * policy::MIB - vault::footprint(&db.db)? - 160 * 1024)?;
    drop(db);
    let writers = std::sync::Barrier::new(6);
    let results = std::thread::scope(|scope| {
        let tasks = (0..6)
            .map(|_| {
                scope.spawn(|| {
                    let ledger = Ledger::new(&path, SessionId::new(), WorkspaceId::new());
                    let row = record(TurnTaskId::new(), None);
                    writers.wait();
                    ledger.reserve(&row, 96 * 1024).map(|slot| (ledger, row, slot))
                })
            })
            .collect::<Vec<_>>();
        tasks.into_iter().map(|t| t.join().expect("writer")).collect::<Vec<_>>()
    });
    let mut winners = 0;
    for task in results {
        match task {
            Ok((ledger, mut row, slot)) => {
                winners += 1;
                row.completed = true;
                row.changes[0].after = Some(Snapshot {
                    id: Some(row.scope.clone()),
                    text: Some("x".repeat(96 * 1024)),
                });
                ledger.complete(&slot, &row)?;
            }
            Err(e) => assert!(e.is::<CapacityReached>(), "{e:#}"),
        }
    }
    assert_eq!(winners, 1);
    assert_eq!(vault::reserved(&Vault::open(&ledger.root)?.db)?, 0);
    Ok(())
}

#[test]
fn completing_a_receipt_in_a_deep_profile_replaces_the_preparation() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = root.path().join("verification".repeat(10)).join("profile".repeat(15));
    std::fs::create_dir_all(&db)?;
    let ledger = Ledger::new(&db.join("aura.db"), SessionId::new(), WorkspaceId::new());
    assert!(ledger.root.join(vault::FILE).as_os_str().len() > 260);
    let turn = TurnTaskId::new();
    write(&ledger, turn, "first")?;
    let mut entries = 0;
    ledger.visit(&[turn], |_, saved| {
        assert!(saved.completed);
        entries += 1;
        Ok(())
    })?;
    assert_eq!(entries, 1);
    Ok(())
}

#[test]
fn versions_do_not_cross_sessions_and_a_dictionary_is_never_another_delta() -> Result<()> {
    let root = tempfile::tempdir()?;
    let db = root.path().join("aura.db");
    let workspace = WorkspaceId::new();
    let a = Ledger::new(&db, SessionId::new(), workspace);
    let b = Ledger::new(&db, SessionId::new(), workspace);
    let source = (0..1200)
        .map(|x| format!("sample code {x} of {} and {}\\n", x * 57, x * 99))
        .collect::<String>();
    let turn = TurnTaskId::new();
    let mut rows = vec![];
    for n in 0..5 {
        let mut row = record(turn, Some(format!("{n}:{source}")));
        let handle = a.reserve(&row, source.len() + 2)?;
        row.changes[0].after = Some(Snapshot {
            id: Some(row.scope.clone()),
            text: Some(format!("{}:{source}", n + 1)),
        });
        row.completed = true;
        a.complete(&handle, &row)?;
        rows.push(row);
    }
    let other_turn = TurnTaskId::new();
    write(&b, other_turn, &format!("0:{source}"))?;
    let store = Vault::open(&a.root)?;
    let counts: (i64, i64, i64) = store.db.query_row(
        "SELECT count(*),count(DISTINCT key),count(basis) FROM objects",
        [],
        |r| Ok((r.get(0)?, r.get(1)?, r.get(2)?)),
    )?;
    assert_eq!(counts, (7, 7, 5), "same text within one session is reused");
    assert_eq!(store.db.query_row("SELECT count(*) FROM objects c JOIN objects b ON b.key=c.basis WHERE b.basis IS NOT NULL",[],|r|r.get::<_, i64>(0))?,0);
    let mut seen = 0;
    a.visit(&[turn], |_, row| {
        assert_eq!(serde_json::to_vec(&row)?, serde_json::to_vec(&rows[seen])?);
        seen += 1;
        Ok(())
    })?;
    assert_eq!(seen, 5);
    // Replacing a body with ciphertext from another session is not a valid publication.
    store.db.execute(
        "UPDATE objects SET envelope=(SELECT envelope FROM objects WHERE session=?1)
        WHERE session=?2 AND basis IS NULL",
        params![b.session.to_string(), a.session.to_string()],
    )?;
    assert!(a.visit(&[turn], |_, _| Ok(())).is_err());
    forget(&db, a.session)?;
    assert_eq!(store.db.query_row("SELECT count(*) FROM objects", [], |r| r.get::<_, i64>(0))?, 1);
    b.visit(&[other_turn], |_, row| {
        assert_eq!(row.turn, other_turn);
        Ok(())
    })?;
    Ok(())
}

#[test]
fn standalone_receipts_remain_readable_and_bound_to_their_owner() -> Result<()> {
    let root = tempfile::tempdir()?;
    let ledger = Ledger::new(&root.path().join("aura.db"), SessionId::new(), WorkspaceId::new());
    vault::folder(&ledger.root, true)?;
    vault::folder(&ledger.dir(), true)?;
    let turn = TurnTaskId::new();
    let mut rec = record(turn, Some("old data\n".repeat(12_000)));
    rec.completed = true;
    let file = format!("{turn}-{}-{}-q200000.sealed", EventId::new(), rec.operation);
    let owner = format!("aura-checkpoint-v1/{}/{}/{file}", ledger.workspace, ledger.session);
    std::fs::write(ledger.dir().join(&file), codec::seal_v1(&serde_json::to_vec(&rec)?, &owner)?)?;
    let slot = Receipt::Sealed(ledger.dir().join(&file));
    ledger.amend(&slot, |r| {
        r.changes[0].rollback = Some(Rollback {
            revision: "older".into(),
            desired: None,
            verified: false,
            transition: None,
        });
        Ok(())
    })?;
    let mut entries = 0;
    ledger.visit(&[turn], |_, current| {
        assert!(current.changes[0].rollback.is_some());
        assert_eq!(
            current.changes[0]
                .before
                .as_ref()
                .and_then(|image| image.text.as_deref())
                .map(str::len),
            Some(108000)
        );
        entries += 1;
        Ok(())
    })?;
    assert_eq!(entries, 1);
    let mut other = ledger.clone();
    other.workspace = WorkspaceId::new();
    assert!(other.visit(&[turn], |_, _| Ok(())).is_err());
    Ok(())
}

#[test]
fn a_dead_publisher_does_not_hold_quota_or_make_the_receipt_reclaimable() -> Result<()> {
    let profile = tempfile::tempdir()?;
    let path = profile.path().join("aura.db");
    let ledger = Ledger::new(&path, SessionId::new(), WorkspaceId::new());
    let row = record(TurnTaskId::new(), Some("saved".into()));
    let _slot = ledger.reserve(&row, 96 * 1024)?;
    let store = Vault::open(&ledger.root)?;
    assert!(vault::reserved(&store.db)? > 96 * 1024);
    // The original owner is gone and the PID has been reused.
    store.db.execute("UPDATE receipts SET publisher_start=publisher_start-1", [])?;
    assert_eq!(vault::reserved(&store.db)?, 0);
    let n: i64 =
        store.db.query_row("SELECT count(*) FROM receipts WHERE unsettled=1", [], |r| r.get(0))?;
    assert_eq!(n, 1);
    ledger.visit(&[row.turn], |_, entry| {
        assert!(!entry.completed);
        assert_eq!(entry.changes[0].before.as_ref().and_then(|s| s.text.as_deref()), Some("saved"));
        Ok(())
    })?;
    Ok(())
}

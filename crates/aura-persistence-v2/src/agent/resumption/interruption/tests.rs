use super::*;
use InterruptedProcessState::{Ended, Running, Unverified};
use rusqlite::params;

fn interruption() -> Interruption {
    let point = ResumePoint {
        session_id: SessionId::new(),
        turn_task_id: TurnTaskId::new(),
        root_user_event_id: EventId::new(),
        revision: Revision::new(3),
    };
    Interruption {
        point,
        episode: 1,
        commands: vec![LostCommand {
            operation: SecurityOperationId::new(),
            call: ToolCallId::new(),
            shell: InterruptedShell::PowerShell,
            script: "echo marker\r\nStart-Sleep 10".to_owned(),
            pid: 1234,
            started: UtcTimestamp::now(),
            working_dir: None,
            receipt: ArtifactId::new(),
            binding: ContentHash::blake3(b"terminal attempt"),
        }],
    }
}

#[test]
fn review_is_bound_to_the_timeline_files_and_receipts_and_is_not_automatic() {
    let mut pending = interruption();
    let latest = TurnTaskId::new();
    for process in [Running, Unverified] {
        let blocked = pending.view(latest, "files", |_, _| (process, None)).expect("observe");
        assert!(blocked.revision.is_none());
    }
    let view = pending.view(latest, "files", |_, _| (Ended, None)).expect("stopped");
    let ack = view.revision.clone().expect("may confirm");
    let current = AgentChangePreview {
        revision: "files".to_owned(),
        entries: vec![],
        gaps: vec![],
        review: Some(AgentResumeReview {
            confirmed_through: latest,
            later_turns: 1,
            later_inputs: vec![],
            attempts: vec![],
            interruption: Some(view),
        }),
    };
    assert!(
        ReviewedInterruption::checked(ContentHash::blake3(b"another"), &current, latest).is_err()
    );
    assert!(
        ReviewedInterruption::checked(ack.clone(), &current, pending.point.turn_task_id).is_err()
    );
    let confirmed = ReviewedInterruption::checked(ack, &current, latest).expect("confirmed latest");
    assert!(validate(Some(&pending), None, latest).is_err());
    assert!(validate(None, Some(&confirmed), latest).is_err());
    assert!(validate(Some(&pending), Some(&confirmed), TurnTaskId::new()).is_err());
    let changed =
        ReviewedInterruption { revision: confirmed.revision.clone(), files: "updated".to_owned() };
    assert!(validate(Some(&pending), Some(&changed), latest).is_err());
    assert!(validate(Some(&pending), Some(&confirmed), latest).is_ok());
    pending.commands[0].receipt = ArtifactId::new();
    assert!(validate(Some(&pending), Some(&confirmed), latest).is_err());
}

fn journal() -> Connection {
    let db = Connection::open_in_memory().expect("database");
    db.execute_batch("CREATE TABLE events(sequence INTEGER PRIMARY KEY, owner TEXT, kind TEXT, version INTEGER, payload TEXT)").expect("journal");
    db
}
fn event(db: &Connection, owner: impl ToString, kind: &str, data: Value) {
    db.execute(
        "INSERT INTO events(owner,kind,version,payload) VALUES(?1,?2,1,?3)",
        params![owner.to_string(), kind, data.to_string()],
    )
    .expect("append event");
}

#[test]
fn foreground_requires_a_unique_start_and_loss_without_a_background_or_late_exit() {
    for extra in
        ["shell.background", "shell.late_observation", "shell.runtime_stopped", "shell.started"]
    {
        let db = journal();
        let at = UtcTimestamp::now();
        let started = json!({"process_id":456,"at":at});
        event(&db, "command", "shell.started", started.clone());
        assert!(foreground(&db, "command").expect("before loss").is_none());
        event(
            &db,
            "command",
            "shell.runtime_lost",
            json!({"reason":"core_restarted","replayed":false}),
        );
        assert_eq!(foreground(&db, "command").expect("after loss"), Some((456, at)));
        event(&db, "command", extra, started);
        assert!(foreground(&db, "command").expect("new information").is_none());
    }
}

#[test]
fn a_second_continuation_still_rejects_the_same_script_but_leaves_other_work_available() {
    let db = journal();
    let pending = interruption();
    let first = TurnTaskId::new();
    let second = TurnTaskId::new();
    let through = pending.point.turn_task_id;
    let reviewed = ReviewedInterruption {
        revision: pending.digest(through, "files").expect("hash"),
        files: "files".to_owned(),
    };
    let decision =
        validate(Some(&pending), Some(&reviewed), through).expect("valid").expect("decision");
    let receipt = json!(decision);
    assert!(!receipt.to_string().contains("echo marker"));
    event(&db, first, "agent.resume_point", json!(pending.point));
    event(&db, first, "agent.interruption_reviewed", receipt);
    event(
        &db,
        second,
        "agent.resume_point",
        json!(ResumePoint { turn_task_id: first, ..pending.point }),
    );
    for id in [first, second] {
        let duplicate = json!({"script":"echo marker\nStart-Sleep 10\n","timeout_ms":9000});
        assert!(blocks_command(&db, id, &duplicate).expect("check"));
        assert!(
            !blocks_command(&db, id, &json!({"script":"Get-Content index.html"}))
                .expect("different")
        );
        assert!(!blocks_command(&db, TurnTaskId::new(), &duplicate).expect("another user request"));
        let mut handoff = json!({});
        describe(&db, id, &mut handoff).expect("context");
        assert_eq!(handoff["skip_reviewed_commands"]["calls"][0], json!(pending.commands[0].call));
    }
}

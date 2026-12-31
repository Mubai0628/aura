//! A restart that cuts a turn off returns it from the start, and Aura continues it by itself at
//! most twice in a row in half an hour, and not when Core failed again within two minutes of
//! continuing it.
#![allow(clippy::unwrap_used)]
use crate::support;
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_v2::{
    V2Store,
    agent::{
        application, recovery,
        restart_continuation::{self as continuation, Decision},
        resumption, turns,
    },
};

fn configure(store: &mut V2Store, f: &support::Fixture) {
    store
        .database
        .unit_of_work(|tx| {
            application::configure(
                tx,
                f.turn.agent_run_id,
                &application::RunConfiguration {
                    request: AgentStartRequest {
                        computer_mode: None,
                        session_id: f.turn.session_id,
                        model_profile_id: ModelProfileId::new(),
                        text: "synthetic restart".into(),
                        mode: AgentTaskMode::Normal,
                        goal_budget: None,
                        explicit_backend_id: None,
                        skill_ids: Vec::new(),
                        reasoning_effort: None,
                        speed_mode: None,
                        attachments: Vec::new(),
                        references: Vec::new(),
                    },
                    tool_settings: aura_tool_contract::ToolSettingsSnapshotV1::default(),
                    purpose: AgentTaskPurpose::Conversation,
                },
                CommandInvocationId::new(),
                f.at,
            )
        })
        .expect("configured run");
}

fn minutes_after(at: UtcTimestamp, minutes: i64) -> UtcTimestamp {
    UtcTimestamp::from_value(at.value() + std::time::Duration::from_secs(minutes as u64 * 60))
}

#[test]
fn a_cut_off_turn_is_continued_at_most_twice_in_half_an_hour_and_not_in_a_restart_loop() {
    let temp = tempfile::tempdir().unwrap();
    let path = temp.path().join("v2");
    let mut store = V2Store::create(&path).unwrap();
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    configure(&mut store, &f);
    drop(store);

    let mut store = V2Store::open(&path).unwrap();
    let cut = store.database.unit_of_work(|tx| recovery::startup(tx, f.at)).unwrap();
    let turn = f.turn.turn_task_id;
    assert_eq!(
        cut,
        vec![recovery::InterruptedTurn {
            session_id: f.turn.session_id,
            turn_task_id: turn,
            agent_run_id: f.turn.agent_run_id,
        }],
        "the start returns the turn it cut off"
    );
    let decide = |store: &V2Store, minutes: i64| {
        continuation::decide(store.database.connection(), turn, minutes_after(f.at, minutes))
            .unwrap()
    };
    assert_eq!(decide(&store, 5), Decision::Continue);
    assert_eq!(continuation::view(store.database.connection(), turn).unwrap(), None);

    // The cut-off turn was itself Aura's continuation of an earlier one.
    let earlier = TurnTaskId::new();
    store
        .database
        .unit_of_work(|tx| {
            continuation::record(tx, turn, earlier, CoreRestartCause::Unresponsive, f.at, f.at)
        })
        .unwrap();
    assert_eq!(
        continuation::view(store.database.connection(), turn).unwrap(),
        Some(AgentAutoContinuedView { cause: CoreRestartCause::Unresponsive, restarted_at: f.at }),
        "the conversation can say why and when"
    );
    assert_eq!(decide(&store, 1), Decision::RestartLoop, "cut off again within two minutes");
    assert_eq!(decide(&store, 5), Decision::Continue, "once in a row is allowed again");

    // And that earlier one was a continuation too, a minute later: twice in half an hour.
    let first = TurnTaskId::new();
    store
        .database
        .unit_of_work(|tx| {
            continuation::record(
                tx,
                earlier,
                first,
                CoreRestartCause::Crash,
                minutes_after(f.at, 1),
                f.at,
            )
        })
        .unwrap();
    assert_eq!(decide(&store, 5), Decision::LimitReached);
    assert_eq!(decide(&store, 40), Decision::Continue, "half an hour later the count starts again");
}

#[test]
fn only_the_cut_off_last_turn_of_a_session_is_continued() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&temp.path().join("v2")).unwrap();
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    // Still running: nothing cut it off.
    let decision = continuation::decide(store.database.connection(), f.turn.turn_task_id, f.at);
    assert_eq!(decision.unwrap(), Decision::Moved);
    assert!(!continuation::cut_off(store.database.connection(), f.turn.turn_task_id).unwrap());
}

#[test]
fn only_unsettled_peer_sends_of_the_interrupted_run_stop_automatic_continuation() {
    use Decision::{Continue, UnsettledPeerDelivery};
    use aura_execution_contract::SideEffectStateV1::{FullyApplied, NoEffect, Unknown};

    for (kind, state, receipt, same_run, expected) in [
        ("peers.dispatch", "running", None, false, Continue),
        ("peers.list", "running", None, true, Continue),
        ("peers.dispatch", "running", None, true, UnsettledPeerDelivery),
        ("peers.ask", "failed", Some(Unknown), true, UnsettledPeerDelivery),
        ("peers.ask", "failed", Some(NoEffect), true, Continue),
        ("peers.dispatch", "succeeded", Some(FullyApplied), true, Continue),
    ] {
        assert_eq!(
            decision_with_peer_tool(kind, state, receipt, same_run),
            expected,
            "{kind} {state} {receipt:?}, same_run={same_run}"
        );
    }
}

fn decision_with_peer_tool(
    kind: &str,
    state: &str,
    receipt: Option<aura_execution_contract::SideEffectStateV1>,
    same_run: bool,
) -> Decision {
    let (_temp, store, f) = interrupted_with_operation(kind, state, receipt, same_run);
    continuation::decide(store.database.connection(), f.turn.turn_task_id, f.at).unwrap()
}

fn interrupted_with_operation(
    kind: &str,
    state: &str,
    receipt: Option<aura_execution_contract::SideEffectStateV1>,
    same_run: bool,
) -> (tempfile::TempDir, V2Store, support::Fixture) {
    let temp = tempfile::tempdir().expect("temp store");
    let mut store = V2Store::create(&temp.path().join("v2")).expect("test store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    configure(&mut store, &f);
    store.database.unit_of_work(|tx| recovery::startup(tx, f.at)).expect("cut-off turn");
    let op = SecurityOperationId::new().to_string();
    let batch = ToolBatchId::new().to_string();
    let registry = ToolRegistrySnapshotId::new().to_string();
    let run = if same_run { f.turn.agent_run_id } else { AgentRunId::new() };
    let invocation =
        serde_json::json!({"batch":{"invocation_identity":{"agent_run_id":run}}}).to_string();
    store
        .database
        .unit_of_work(|tx| -> aura_persistence_core::StoreResult<()> {
            let at = f.at.to_string();
            tx.execute(
                "INSERT INTO tool_registry_snapshots VALUES(?1,'fixture','{}')",
                [&registry],
            )?;
            tx.execute(
                "INSERT INTO tool_batches VALUES(?1,?2,?3,'running',1,?4)",
                rusqlite::params![batch, f.turn.session_id.to_string(), registry, invocation],
            )?;
            tx.execute(
                "INSERT INTO operations VALUES(?1,'execution',?2,'fixture',1,'{}',1,?3,?4,?4)",
                rusqlite::params![op, kind, state, at],
            )?;
            tx.execute(
                "INSERT INTO tool_calls VALUES(?1,?2,1,?3,'{}')",
                rusqlite::params![ToolCallId::new().to_string(), batch, op],
            )?;
            if let Some(side_effect) = receipt {
                let artifact = ArtifactId::new();
                aura_persistence_core::artifact::put(
                    tx,
                    artifact,
                    &op,
                    "text/plain",
                    b"fixture receipt",
                    f.at,
                )?;
                tx.execute(
                    "INSERT INTO execution_attempts VALUES(?1,1,'fixture','terminal',1,'{}')",
                    [&op],
                )?;
                tx.execute(
                    "INSERT INTO execution_results VALUES(?1,1,?2,?3,?4,'{}')",
                    rusqlite::params![
                        op,
                        aura_persistence_core::record::encode(&state)?,
                        aura_persistence_core::record::encode(&side_effect)?,
                        artifact.to_string()
                    ],
                )?;
            }
            Ok(())
        })
        .expect("isolated continuation and receipt fixture");
    (temp, store, f)
}

#[test]
fn an_unknown_terminal_command_allows_file_review_and_restore_but_never_resumption() {
    use aura_execution_contract::SideEffectStateV1::Unknown;
    for state in ["unknown", "failed"] {
        let (_temp, store, f) =
            interrupted_with_operation("shell.powershell", state, Some(Unknown), true);
        let db = store.database.connection();
        let request = AgentChangeRequest {
            session_id: f.turn.session_id,
            turn_task_id: f.turn.turn_task_id,
            since_user_event_id: None,
        };
        let turn = turns::load(db, request.turn_task_id).unwrap();
        let point = resumption::ResumePoint::from(&turn);
        let scope = resumption::change_scope(db, &request, true, None)
            .expect("the terminal command does not own a checkpointed file");
        assert_eq!(scope.review.attempts[0].uncertain_operations, 1);
        assert!(!scope.restore_blocked);
        assert!(scope.interruption.is_none(), "no startup evidence for the injected command");
        assert!(resumption::require_interruption(db, point, None).is_err());
        assert!(matches!(
            resumption::verify(db, point, None),
            Err(aura_persistence_core::PersistenceCoreError::Invalid("agent.continue_unsettled"))
        ));
        assert!(resumption::change_scope(db, &request, true, Some(TurnTaskId::new())).is_err());
        assert!(resumption::successor(db, point).unwrap().is_none());
    }
}

#[test]
fn edit_preview_covers_the_persisted_suffix_and_checks_both_ends_before_writing() {
    use aura_persistence_v2::{agent::lifecycle, context};
    let (_temp, mut store, f) = interrupted_with_operation("fs.write", "succeeded", None, true);
    let first = &f.turn;
    let later = store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .unwrap()
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            context::insert_bundle(tx, first.session_id, &bundle)?;
            let message = OriginalUserMessage::new(
                EventId::new(),
                first.session_id,
                "later".into(),
                UserMessageOrigin::UserInput,
                f.at,
            )
            .unwrap();
            lifecycle::start(tx, &message, AgentTaskMode::Normal, None, bundle.id)
        })
        .unwrap();
    let edit = |event: EventId| {
        serde_json::from_value::<AgentChangeRequest>(serde_json::json!({
        "session_id":first.session_id, "turn_task_id":first.turn_task_id, "since_user_event_id":event
    })).unwrap()
    };
    let request = edit(first.root_user_event_id);
    assert!(
        resumption::change_scope(
            store.database.connection(),
            &request,
            true,
            Some(later.turn_task_id)
        )
        .is_err()
    );
    store
        .database
        .unit_of_work(|tx| {
            recovery::interrupt(tx, later.agent_run_id, "agent.cancelled", true, f.at)
        })
        .unwrap();
    let db = store.database.connection();
    assert!(resumption::change_scope(db, &edit(later.root_user_event_id), false, None).is_err());
    assert!(resumption::change_scope(db, &request, true, Some(first.turn_task_id)).is_err());
    let scope = resumption::change_scope(db, &request, false, None).unwrap();
    assert_eq!(scope.chain, [first.turn_task_id, later.turn_task_id]);
    assert_eq!(scope.review.confirmed_through, later.turn_task_id);
    assert_eq!(scope.review.later_turns, 1);
    assert_eq!(scope.review.attempts.len(), 2);
    assert!(resumption::change_scope(db, &request, true, Some(later.turn_task_id)).is_ok());
}

#[test]
fn a_lease_or_nonterminal_attempt_keeps_an_unknown_command_from_allowing_restore() {
    use aura_execution_contract::SideEffectStateV1::Unknown;
    for sql in [
        "INSERT INTO operation_leases SELECT id, 'busy', 1, '2099-01-01T00:00:00Z' FROM operations WHERE kind='shell.powershell'",
        "UPDATE execution_attempts SET state='running' WHERE operation_id IN (SELECT id FROM operations WHERE kind='shell.powershell')",
    ] {
        let (_temp, store, f) =
            interrupted_with_operation("shell.powershell", "unknown", Some(Unknown), true);
        let db = store.database.connection();
        assert_eq!(db.execute(sql, []).unwrap(), 1);
        let request = AgentChangeRequest {
            session_id: f.turn.session_id,
            turn_task_id: f.turn.turn_task_id,
            since_user_event_id: None,
        };
        assert!(resumption::change_scope(db, &request, true, None).is_err());
    }
}

#[test]
fn a_live_attempt_or_unverified_file_write_still_blocks_restore() {
    use aura_execution_contract::SideEffectStateV1::Unknown;
    for (kind, state, result) in [
        ("shell.powershell", "running", None),
        ("shell.powershell", "cancel_requested", None),
        ("shell.powershell", "unknown", None),
        ("fs.write", "unknown", Some(Unknown)),
    ] {
        let (_temp, store, f) = interrupted_with_operation(kind, state, result, true);
        let db = store.database.connection();
        let request = AgentChangeRequest {
            session_id: f.turn.session_id,
            turn_task_id: f.turn.turn_task_id,
            since_user_event_id: None,
        };
        assert!(resumption::change_scope(db, &request, false, None).unwrap().restore_blocked);
        assert!(resumption::change_scope(db, &request, true, None).is_err(), "{kind} {state}");
    }
}

#[test]
fn a_continuation_record_written_by_a_later_version_is_no_record() {
    let temp = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&temp.path().join("v2")).unwrap();
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    store
        .database
        .connection()
        .execute(
            "INSERT INTO events(event_id, owner, kind, version, payload, created_at)              VALUES(?1, ?2, 'agent.auto_continued', 1, ?3, ?4)",
            rusqlite::params![
                EventId::new().to_string(),
                f.turn.turn_task_id.to_string(),
                r#"{"cause":"cosmic_ray","restarted_at":"2026-09-07T00:00:00Z","after_turn_task_id":"x"}"#,
                f.at.to_string(),
            ],
        )
        .unwrap();
    assert_eq!(continuation::view(store.database.connection(), f.turn.turn_task_id).unwrap(), None);
}

#[test]
fn manual_continuation_allows_settled_unknown_file_delete_and_injects_context_prompt() {
    use aura_execution_contract::SideEffectStateV1::Unknown;
    use aura_persistence_v2::agent::related;
    let (_temp, mut store, f) =
        interrupted_with_operation("fs.delete", "unknown", Some(Unknown), true);
    let call_payload = serde_json::json!({
        "call": {
            "input": {
                "arguments": { "path": "boss-turned-around-evidence/basic-detail" }
            }
        }
    })
    .to_string();
    store
        .database
        .connection()
        .execute("UPDATE tool_calls SET payload=?1", [call_payload])
        .unwrap();
    let db = store.database.connection();
    let turn = turns::load(db, f.turn.turn_task_id).unwrap();
    let point = resumption::ResumePoint::from(&turn);
    // Automatic continuation stays strict.
    assert!(matches!(
        resumption::verify(db, point, None),
        Err(aura_persistence_core::PersistenceCoreError::Invalid("agent.continue_unsettled"))
    ));
    // Manual continuation proceeds directly when no DB op or OS process is still running.
    let continued = store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .unwrap()
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            aura_persistence_v2::context::insert_bundle(tx, f.turn.session_id, &bundle)?;
            let next = resumption::start_manual(
                tx,
                point,
                None,
                None,
                |_, _| InterruptedProcessState::Ended,
                bundle.id,
                f.at,
            )?;
            let ctx = related::context(tx, next.turn_task_id)?.unwrap();
            Ok::<_, aura_persistence_core::PersistenceCoreError>((next, ctx))
        })
        .unwrap();
    let progress = &continued.1["resumption"];
    assert_eq!(progress["continuation_trigger"], "manual_continue");
    assert!(
        progress["continuation_prompt"].as_str().is_some_and(|text| text
            .contains("刚才任务在执行过程中发生中断")
            && text.contains("继续"))
    );
    let interrupted = progress["interrupted_operations"].as_array().unwrap();
    assert_eq!(interrupted.len(), 1);
    assert_eq!(interrupted[0]["kind"], "fs.delete");
    assert_eq!(interrupted[0]["summary"], "boss-turned-around-evidence/basic-detail");
}

#[test]
fn manual_continuation_blocks_live_operation_and_running_shell_process() {
    // An unexpired operation lease blocks manual continuation regardless of restart state.
    let (_temp, store, f) = interrupted_with_operation("fs.delete", "running", None, true);
    let op_running: String = store
        .database
        .connection()
        .query_row("SELECT id FROM operations LIMIT 1", [], |r| r.get(0))
        .unwrap();
    store
        .database
        .connection()
        .execute(
            "INSERT INTO operation_leases VALUES(?1, 'live-owner', 1, '2099-01-01T00:00:00Z')",
            [&op_running],
        )
        .unwrap();
    let db = store.database.connection();
    let turn = turns::load(db, f.turn.turn_task_id).unwrap();
    let point = resumption::ResumePoint::from(&turn);
    assert!(matches!(
        resumption::verify_manual(db, point, None, Some(f.at), |_, _| {
            InterruptedProcessState::Ended
        }),
        Err(aura_persistence_core::PersistenceCoreError::Invalid("agent.continue_live_operation"))
    ));
    // An expired lease does not block once the previous Core has exited.
    store
        .database
        .connection()
        .execute(
            "UPDATE operation_leases SET expires_at='2000-01-01T00:00:00Z' WHERE operation_id=?1",
            [&op_running],
        )
        .unwrap();
    let db = store.database.connection();
    assert!(
        resumption::verify_manual(db, point, None, Some(f.at), |_, _| {
            InterruptedProcessState::Ended
        })
        .is_ok()
    );

    // A non-restart turn updated after Core startup with an open attempt still blocks,
    // while the same turn from before Core startup does not.
    let (_temp_cur, store_cur, f_cur) =
        interrupted_with_operation("fs.delete", "running", None, true);
    {
        let db_cur = store_cur.database.connection();
        let mut t = turns::load(db_cur, f_cur.turn.turn_task_id).unwrap();
        t.state = TurnTaskState::Cancelled;
        db_cur
            .execute(
                "UPDATE turn_tasks SET state='cancelled', payload=?2 WHERE id=?1",
                rusqlite::params![t.turn_task_id.to_string(), serde_json::to_string(&t).unwrap()],
            )
            .unwrap();
        db_cur
            .execute(
                "INSERT INTO events(event_id, owner, kind, version, payload, created_at) VALUES(?1, ?2, 'agent.stopped', 1, '[\"agent.cancelled\",true]', ?3)",
                rusqlite::params![
                    EventId::new().to_string(),
                    t.agent_run_id.to_string(),
                    t.updated_at.to_string(),
                ],
            )
            .unwrap();
        let cur_turn = turns::load(db_cur, f_cur.turn.turn_task_id).unwrap();
        let cur_point = resumption::ResumePoint::from(&cur_turn);
        let after_turn =
            UtcTimestamp::from_value(cur_turn.updated_at.value() + time::Duration::seconds(5));
        assert!(matches!(
            resumption::verify_manual(
                db_cur,
                cur_point,
                None,
                Some(cur_turn.updated_at),
                |_, _| { InterruptedProcessState::Ended }
            ),
            Err(aura_persistence_core::PersistenceCoreError::Invalid(
                "agent.continue_live_operation"
            ))
        ));
        assert!(
            resumption::verify_manual(db_cur, cur_point, None, Some(after_turn), |_, _| {
                InterruptedProcessState::Ended
            })
            .is_ok()
        );
    }

    let (_temp2, store2, f2) =
        interrupted_with_operation("shell.powershell", "unknown", None, true);
    let op_id: String = store2
        .database
        .connection()
        .query_row("SELECT id FROM operations LIMIT 1", [], |r| r.get(0))
        .unwrap();
    store2
        .database
        .connection()
        .execute(
            "INSERT INTO events(event_id, owner, kind, version, payload, created_at) VALUES(?1, ?2, 'shell.started', 1, ?3, ?4)",
            rusqlite::params![
                EventId::new().to_string(),
                op_id,
                serde_json::json!({"process_id": 4242, "at": f2.at}).to_string(),
                f2.at.to_string(),
            ],
        )
        .unwrap();
    // Mark attempt terminal so only the OS process observation blocks manual continue.
    store2
        .database
        .connection()
        .execute(
            "INSERT INTO execution_attempts VALUES(?1,1,'fixture','terminal',1,'{}')",
            [&op_id],
        )
        .unwrap();
    let db2 = store2.database.connection();
    let turn2 = turns::load(db2, f2.turn.turn_task_id).unwrap();
    let point2 = resumption::ResumePoint::from(&turn2);
    assert!(matches!(
        resumption::verify_manual(db2, point2, None, Some(f2.at), |_, _| {
            InterruptedProcessState::Running
        }),
        Err(aura_persistence_core::PersistenceCoreError::Invalid("agent.continue_review_required"))
    ));
    assert!(
        resumption::verify_manual(db2, point2, None, Some(f2.at), |_, _| {
            InterruptedProcessState::Ended
        })
        .is_ok()
    );
    // Recording orphan stop keeps the command observable in change_scope so the UI shows `ended`.
    store2
        .database
        .connection()
        .execute("UPDATE events SET sequence=1 WHERE owner=?1", [&op_id])
        .ok();
    let mut store2_mut = store2;
    store2_mut
        .database
        .unit_of_work(|tx| {
            aura_persistence_v2::execution::shell::record_orphan_stopped(
                tx,
                op_id.parse().unwrap(),
                f2.at,
            )
        })
        .unwrap();
    let scope2 = resumption::change_scope_with_runtime(
        store2_mut.database.connection(),
        &AgentChangeRequest {
            session_id: f2.turn.session_id,
            turn_task_id: f2.turn.turn_task_id,
            since_user_event_id: None,
        },
        false,
        None,
        Some(f2.at),
    )
    .unwrap();
    assert_eq!(scope2.observed_commands.len(), 1);
    assert_eq!(scope2.observed_commands[0].pid, 4242);
}

#[test]
fn restart_leftover_running_and_prepared_file_deletes_continue_and_inject_alignment_prompt() {
    use aura_persistence_v2::agent::related;
    let (_temp, mut store, f) = interrupted_with_operation("fs.delete", "running", None, true);
    let db = store.database.connection();
    let (batch_id, first_op, first_call): (String, String, String) = db
        .query_row("SELECT batch_id, operation_id, id FROM tool_calls LIMIT 1", [], |r| {
            Ok((r.get(0)?, r.get(1)?, r.get(2)?))
        })
        .unwrap();
    db.execute(
        "INSERT INTO execution_attempts VALUES(?1,1,'agent-core-broker-v1','running',2,'{}')",
        [&first_op],
    )
    .unwrap();
    db.execute(
        "UPDATE tool_calls SET payload=?2 WHERE id=?1",
        rusqlite::params![
            first_call,
            serde_json::json!({
                "call": {
                    "tool_name": "fs.delete",
                    "input": { "arguments": { "path": "boss-turned-around-evidence/basic-feed" } }
                }
            })
            .to_string(),
        ],
    )
    .unwrap();
    let second_op = SecurityOperationId::new().to_string();
    let second_call = ToolCallId::new().to_string();
    db.execute(
        "INSERT INTO operations(id,domain,kind,content_hash,version,payload,revision,state,created_at,updated_at)
         VALUES(?1,'execution','fs.delete','hash2',1,'{}',1,'prepared',?2,?2)",
        rusqlite::params![second_op, f.at.to_string()],
    )
    .unwrap();
    db.execute(
        "INSERT INTO tool_calls VALUES(?1,?2,2,?3,?4)",
        rusqlite::params![
            second_call,
            batch_id,
            second_op,
            serde_json::json!({
                "call": {
                    "tool_name": "fs.delete",
                    "input": { "arguments": { "path": "boss-turned-around-evidence/basic-detail" } }
                }
            })
            .to_string(),
        ],
    )
    .unwrap();
    db.execute(
        "INSERT INTO execution_attempts VALUES(?1,1,'agent-core-broker-v1','prepared',1,'{}')",
        [&second_op],
    )
    .unwrap();
    let not_exec_call = ToolCallId::new();
    db.execute(
        "INSERT INTO tool_calls VALUES(?1,?2,3,NULL,?3)",
        rusqlite::params![
            not_exec_call.to_string(),
            batch_id,
            serde_json::json!({
                "call": {
                    "tool_name": "fs.write",
                    "input": { "arguments": { "path": "boss-turned-around-evidence/summary.md" } }
                }
            })
            .to_string(),
        ],
    )
    .unwrap();
    let ep_raw: String = db
        .query_row(
            "SELECT payload FROM recovery_episodes WHERE agent_run_id=?1",
            [f.turn.agent_run_id.to_string()],
            |r| r.get(0),
        )
        .unwrap();
    let mut ep: serde_json::Value = serde_json::from_str(&ep_raw).unwrap();
    ep["not_executed_tool_call_ids"] = serde_json::json!([not_exec_call]);
    db.execute(
        "UPDATE recovery_episodes SET payload=?2 WHERE agent_run_id=?1",
        rusqlite::params![f.turn.agent_run_id.to_string(), ep.to_string()],
    )
    .unwrap();

    let scope = resumption::change_scope_with_runtime(
        db,
        &AgentChangeRequest {
            session_id: f.turn.session_id,
            turn_task_id: f.turn.turn_task_id,
            since_user_event_id: None,
        },
        false,
        None,
        Some(f.at),
    )
    .unwrap();
    assert!(
        scope.live_operations.is_empty(),
        "prior-core running/prepared fs.delete ops must not be reported live"
    );
    assert!(scope.restore_blocked, "rollback stays blocked when outcomes are unconfirmed");

    let turn = turns::load(db, f.turn.turn_task_id).unwrap();
    let point = resumption::ResumePoint::from(&turn);
    let continued = store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .unwrap()
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            aura_persistence_v2::context::insert_bundle(tx, f.turn.session_id, &bundle)?;
            let next = resumption::start_manual(
                tx,
                point,
                None,
                Some(f.at),
                |_, _| InterruptedProcessState::Ended,
                bundle.id,
                f.at,
            )?;
            let ctx = related::context(tx, next.turn_task_id)?.unwrap();
            Ok::<_, aura_persistence_core::PersistenceCoreError>((next, ctx))
        })
        .unwrap();
    let progress = &continued.1["resumption"];
    let prompt = progress["continuation_prompt"].as_str().unwrap();
    assert!(prompt.contains("对齐") && prompt.contains("2 项操作"), "prompt={prompt}");
    let interrupted = progress["interrupted_operations"].as_array().unwrap();
    assert_eq!(interrupted.len(), 2);
    let not_executed = progress["not_executed_calls"].as_array().unwrap();
    assert_eq!(not_executed.len(), 1);
    assert_eq!(not_executed[0]["tool"], "fs.write");
    assert_eq!(not_executed[0]["summary"], "boss-turned-around-evidence/summary.md");
}

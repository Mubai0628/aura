//! Regression and scaling tests for hot-path SQLite queries, append-only indexes, and
//! idempotent step preparation after a late write.
#![allow(clippy::unwrap_used)]
use crate::support;

use aura_agent_domain::{AgentContinuation, AgentRunState, AgentTaskMode, ModelStepState};
use aura_domain_common::{ModelExecutionSnapshotId, SessionId, TurnTaskId, UtcTimestamp};
use aura_persistence_v2::{
    V2Store,
    agent::{continuation, inspector, lifecycle, turns},
    context, execution, migration_pending, tool,
};

fn seed_completed_steps(store: &V2Store, session: SessionId, run_id: &str, count: u64, start: u64) {
    let db = store.database.connection();
    db.pragma_update(None, "foreign_keys", "OFF").unwrap();
    let end = start + count;
    db.execute_batch(&format!(
        "WITH RECURSIVE n(x) AS (SELECT {start} UNION ALL SELECT x+1 FROM n WHERE x<{end}) \
         INSERT INTO model_execution_snapshots(id, session_id, endpoint_id, profile_id, payload) \
         SELECT 'mes_hist_'||x, '{session}', 'endpoint', 'profile', \
         json_object('context_snapshot_id', 'ctx_missing_'||x, 'padding', hex(zeroblob(4000))) \
         FROM n; \
         WITH RECURSIVE n(x) AS (SELECT {start} UNION ALL SELECT x+1 FROM n WHERE x<{end}) \
         INSERT INTO model_steps(id, agent_run_id, ordinal, snapshot_id, state, payload) \
         SELECT 'stp_hist_'||x, '{run_id}', {start}+1000+x, 'mes_hist_'||x, 'completed', '{{}}' FROM n;"
    ))
    .unwrap();
    db.pragma_update(None, "foreign_keys", "ON").unwrap();
}

#[test]
fn adopted_snapshot_reads_only_matching_latest_snapshot_instead_of_full_history() {
    thread_local! {
        static MES_EXECS: std::cell::Cell<u64> = const { std::cell::Cell::new(0) };
        static MES_VM_STEPS: std::cell::Cell<i64> = const { std::cell::Cell::new(0) };
    }
    fn trace_mes(event: rusqlite::trace::TraceEvent<'_>) {
        if let rusqlite::trace::TraceEvent::Profile(stmt, _) = event
            && stmt.sql().contains("FROM model_execution_snapshots")
        {
            MES_EXECS.with(|c| c.set(c.get() + 1));
            MES_VM_STEPS.with(|c| {
                c.set(c.get() + i64::from(stmt.get_status(rusqlite::StatementStatus::VmStep)));
            });
        }
    }
    let measure = |older_steps: u64| -> (u64, i64) {
        let dir = tempfile::tempdir().unwrap();
        let mut store = V2Store::create(&dir.path().join("v2")).unwrap();
        let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
        let p06 = aura_context_fixtures::p06_prepared_context_fixture().unwrap();
        let snap = p06.prepared.context.snapshot;
        let session = snap.session_id;
        let mut turn = fixture.turn.clone();
        turn.session_id = session;
        let run_id = turn.agent_run_id.to_string();

        {
            let db = store.database.connection();
            db.pragma_update(None, "foreign_keys", "OFF").unwrap();
            db.execute(
                "INSERT INTO sessions VALUES(?1, ?2, 'Fixture', 'active', ?3, ?3)",
                rusqlite::params![
                    session.to_string(),
                    turn.workspace_id.to_string(),
                    fixture.at.to_string()
                ],
            )
            .unwrap();
            db.execute(
                "UPDATE turn_tasks SET session_id=?1 WHERE id=?2",
                rusqlite::params![session.to_string(), turn.turn_task_id.to_string()],
            )
            .unwrap();
            db.pragma_update(None, "foreign_keys", "ON").unwrap();
        }

        store.database.unit_of_work(|tx| context::insert_snapshot(tx, &snap)).unwrap();

        // Older history precedes the newest matching step (lower s.rowid).
        seed_completed_steps(&store, session, &run_id, older_steps, 1);
        assert!(inspector::adopted_context(store.database.connection(), &turn).unwrap().is_none());

        let newest_mes = ModelExecutionSnapshotId::new().to_string();
        let db = store.database.connection();
        db.pragma_update(None, "foreign_keys", "OFF").unwrap();
        db.execute(
            "INSERT INTO model_execution_snapshots(id, session_id, endpoint_id, profile_id, payload) \
             VALUES(?1, ?2, 'endpoint', 'profile', json_object('context_snapshot_id', ?3))",
            rusqlite::params![&newest_mes, session.to_string(), snap.id.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO model_steps(id, agent_run_id, ordinal, snapshot_id, state, payload) \
             VALUES('stp_match_latest', ?1, 9000, ?2, 'completed', '{}')",
            rusqlite::params![&run_id, &newest_mes],
        )
        .unwrap();
        // A newer completed step belonging to a peer run must be ignored by scoped adopted_context.
        let peer_run = aura_domain_common::AgentRunId::new().to_string();
        let peer_mes = ModelExecutionSnapshotId::new().to_string();
        db.execute(
            "INSERT INTO agent_runs VALUES(?1, ?2, NULL, 'completed', 1, '{}')",
            rusqlite::params![&peer_run, turn.turn_task_id.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO model_execution_snapshots(id, session_id, endpoint_id, profile_id, payload) \
             VALUES(?1, ?2, 'endpoint', 'profile', json_object('context_snapshot_id', ?3))",
            rusqlite::params![&peer_mes, session.to_string(), snap.id.to_string()],
        )
        .unwrap();
        db.execute(
            "INSERT INTO model_steps(id, agent_run_id, ordinal, snapshot_id, state, payload) \
             VALUES('stp_peer_latest', ?1, 9001, ?2, 'completed', '{}')",
            rusqlite::params![&peer_run, &peer_mes],
        )
        .unwrap();
        db.execute(
            "INSERT INTO events(event_id, owner, kind, version, payload, created_at) \
             VALUES(?1, ?2, 'agent.peer_attempt', 1, '{}', ?3)",
            rusqlite::params![
                aura_domain_common::EventId::new().to_string(),
                &peer_run,
                fixture.at.to_string()
            ],
        )
        .unwrap();
        db.pragma_update(None, "foreign_keys", "ON").unwrap();

        MES_EXECS.with(|c| c.set(0));
        MES_VM_STEPS.with(|c| c.set(0));
        db.trace_v2(rusqlite::trace::TraceEventCodes::SQLITE_TRACE_PROFILE, Some(trace_mes));
        let got = inspector::adopted_context(db, &turn).unwrap().expect("adopted snapshot");
        assert_eq!(got.id, snap.id);
        db.trace_v2(
            rusqlite::trace::TraceEventCodes::SQLITE_TRACE_PROFILE,
            None::<fn(rusqlite::trace::TraceEvent<'_>)>,
        );
        (MES_EXECS.with(std::cell::Cell::get), MES_VM_STEPS.with(std::cell::Cell::get))
    };

    let (small_mes_execs, small_mes_vm) = measure(20);
    let (large_mes_execs, large_mes_vm) = measure(220);
    assert_eq!(small_mes_execs, 1, "should point-lookup exactly 1 execution snapshot");
    assert_eq!(
        large_mes_execs, 1,
        "adopted_context must read O(1) execution snapshots regardless of history: small={small_mes_execs}, large={large_mes_execs}"
    );
    assert_eq!(
        large_mes_vm, small_mes_vm,
        "execution snapshot VM steps must stay constant: small={small_mes_vm}, large={large_mes_vm}"
    );
}

#[test]
fn hot_path_queries_use_new_session_indexes_and_empty_live_fast_path() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&dir.path().join("v2")).unwrap();
    let fixture = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let session = fixture.turn.session_id;
    let db = store.database.connection();

    assert!(execution::process::running_shells(db, session, &[]).unwrap().is_empty());
    assert_eq!(
        tool::execution::unsuccessful_in_turn(
            db,
            TurnTaskId::new(),
            aura_domain_common::ToolId::new(),
        )
        .unwrap(),
        0
    );

    let plan_lines = |sql: &str| -> Vec<String> {
        let mut stmt = db.prepare(&format!("EXPLAIN QUERY PLAN {sql}")).unwrap();
        stmt.query_map([], |r| r.get::<_, String>(3))
            .unwrap()
            .collect::<Result<Vec<_>, _>>()
            .unwrap()
            .join(" | ")
            .lines()
            .map(str::to_owned)
            .collect()
    };

    let batches_plan = plan_lines(
        "SELECT c.payload FROM tool_batches b JOIN tool_calls c ON c.batch_id=b.id \
         WHERE b.session_id=(SELECT session_id FROM turn_tasks WHERE id='t') \
         AND json_extract(b.payload,'$.batch.invocation_identity.turn_task_id')='t' \
         AND json_extract(c.payload,'$.call.definition_ref.tool_id')='tool'",
    )
    .join(" ");
    assert!(batches_plan.contains("tool_batches_session"), "{batches_plan}");
    assert!(batches_plan.contains("sqlite_autoindex_tool_calls_3"), "{batches_plan}");

    let ctx_plan = plan_lines("SELECT id FROM context_snapshots WHERE session_id='s'").join(" ");
    assert!(ctx_plan.contains("context_snapshots_session"), "{ctx_plan}");

    let comp_plan = plan_lines("SELECT id FROM context_compactions WHERE session_id='s'").join(" ");
    assert!(comp_plan.contains("context_compactions_session"), "{comp_plan}");
}

#[test]
fn preparing_step_is_reused_idempotently_across_continuation_and_prepare_step() {
    let dir = tempfile::tempdir().unwrap();
    let mut store = V2Store::create(&dir.path().join("v2")).unwrap();
    let fixture = support::Fixture::preflight(&mut store, AgentTaskMode::Normal);
    let run_id = fixture.turn.agent_run_id;
    let at = UtcTimestamp::now();

    // Advance run to next_model_ordinal = 2 via a completed step with no tool batch.
    let mut done_step = fixture.step.clone();
    done_step.state = ModelStepState::Completed {
        assistant_event_id: aura_domain_common::EventId::new(),
        output_artifact_id: aura_domain_common::ArtifactId::new(),
        tool_batch_id: None,
    };
    done_step.finished_at = Some(at);
    let old_run = turns::load_run(store.database.connection(), run_id).unwrap();
    let mut next_run = old_run.clone();
    next_run.revision = aura_domain_common::Revision::new(old_run.revision.value() + 1);
    next_run.next_model_ordinal = 2;
    next_run.state = AgentRunState::PreparingContext;
    next_run.updated_at = at;

    store
        .database
        .unit_of_work(|tx| {
            tx.execute(
                "UPDATE model_steps SET state='completed', payload=?2 WHERE id=?1",
                rusqlite::params![
                    done_step.model_step_id.to_string(),
                    serde_json::to_string(&done_step)?
                ],
            )?;
            turns::save_run(tx, &old_run, &next_run)
        })
        .unwrap();

    let expected = continuation::next(store.database.connection(), run_id).unwrap();
    let first = store
        .database
        .unit_of_work(|tx| lifecycle::prepare_step(tx, run_id, expected.clone(), at))
        .unwrap();
    assert_eq!(first.ordinal, 2);

    // Re-entering continuation::next and prepare_step must reuse step 2 instead of conflicting.
    let reentered = continuation::next(store.database.connection(), run_id).unwrap();
    assert_eq!(reentered, expected);
    let second = store
        .database
        .unit_of_work(|tx| lifecycle::prepare_step(tx, run_id, reentered, at))
        .unwrap();
    assert_eq!(second.model_step_id, first.model_step_id);

    // A mismatched continuation at the same ordinal must still fail closed.
    let mismatched = AgentContinuation::Initial { user_event_id: fixture.turn.root_user_event_id };
    assert!(
        store
            .database
            .unit_of_work(|tx| lifecycle::prepare_step(tx, run_id, mismatched, at))
            .is_err()
    );
}

#[test]
fn pre_index_0_4_3_store_migrates_new_indexes_without_whole_integrity_check() {
    let dir = tempfile::tempdir().unwrap();
    let root = dir.path().join("v2");
    let store = V2Store::create(&root).unwrap();
    let db = store.database.connection();
    db.pragma_update(None, "foreign_keys", "OFF").unwrap();
    db.execute(
        "INSERT INTO operation_artifact_links VALUES('op_missing','art_missing','evidence')",
        [],
    )
    .unwrap();
    db.execute_batch(
        "DROP INDEX tool_batches_session; \
         DROP INDEX context_snapshots_session; \
         DROP INDEX context_compactions_session;",
    )
    .unwrap();
    let tool_sql = include_str!("../../src/tool.sql")
        .split_once("\nCREATE INDEX tool_batches_session")
        .unwrap()
        .0;
    let context_sql = include_str!("../../src/context.sql")
        .split_once("\nCREATE INDEX context_snapshots_session")
        .unwrap()
        .0;
    for (owner, sql) in [("tool", tool_sql), ("context", context_sql)] {
        let digest = blake3::hash(format!("{sql}\n").as_bytes()).to_hex().to_string();
        db.execute(
            "UPDATE v2_schema_metadata SET digest=?2 WHERE owner=?1 AND version=1",
            rusqlite::params![owner, digest],
        )
        .unwrap();
    }
    drop(store);

    let database = root.join("aura-v2.db");
    assert!(migration_pending(&database).unwrap());
    let reopened = V2Store::open(&root).expect("index-only migration skips whole integrity check");
    let conn = reopened.database.connection();
    for index in
        ["tool_batches_session", "context_snapshots_session", "context_compactions_session"]
    {
        let exists: bool = conn
            .query_row(
                "SELECT EXISTS(SELECT 1 FROM sqlite_master WHERE type='index' AND name=?1)",
                [index],
                |r| r.get(0),
            )
            .unwrap();
        assert!(exists, "missing migrated index {index}");
    }
    drop(reopened);
    assert!(!migration_pending(&database).unwrap());
}

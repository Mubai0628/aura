#![allow(clippy::unwrap_used)]
use crate::support;
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_core::StoreResult;
use aura_persistence_v2::{
    V2Store,
    agent::{turns, work},
    model::{self, memory_maintenance as owner},
};
#[test]
fn auxiliary_model_is_bound_to_completed_source_does_not_charge_goal_and_never_replays() {
    let temp = tempfile::tempdir().expect("model ownership fixture");
    let mut store = V2Store::create(&temp.path().join("v2")).expect("model ownership fixture");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let mut snapshot = aura_contract_schema::canonical_fixture()
        .expect("model ownership fixture")
        .models
        .execution_snapshot
        .expect("model ownership fixture");
    snapshot.id = ModelExecutionSnapshotId::new();
    snapshot.model_step_id = ModelStepId::new();
    snapshot.prompt_bundle_snapshot_id =
        turns::load_run(store.database.connection(), f.turn.agent_run_id)
            .expect("model ownership fixture")
            .prompt_bundle_snapshot_id;
    let runtime = RuntimeInstanceId::new();
    assert!(
        store
            .database
            .unit_of_work(|tx| owner::open(tx, f.turn.agent_run_id, runtime, &snapshot, f.at))
            .is_err(),
        "active turn cannot become auxiliary owner"
    );
    let input = NormalCompleteInput {
        lineage_id: f.turn.lineage_id,
        expected_lineage_revision: Revision::INITIAL,
        final_report: "Verified".into(),
        disclosed_limitations: vec![],
    };
    let batch = f.admit(
        &mut store,
        vec![("normal.complete", serde_json::to_value(&input).expect("model ownership fixture"))],
    );
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            f.success(tx, &batch, 0)?;
            aura_persistence_v2::agent::history::complete_batch(
                tx,
                batch.batch.tool_batch_id,
                f.at,
            )?;
            aura_persistence_v2::agent::completion::normal(
                tx,
                f.step.model_step_id,
                batch.batch.tool_batch_id,
                &input,
                false,
                f.at,
            )?;
            owner::open(tx, f.turn.agent_run_id, runtime, &snapshot, f.at)
        })
        .expect("model ownership fixture");
    let before = serde_json::to_value(
        work::goal(store.database.connection(), f.turn.turn_task_id)
            .expect("model ownership fixture"),
    )
    .expect("model ownership fixture");
    assert!(
        owner::authorize_model(store.database.connection(), snapshot.model_step_id)
            .expect("model ownership fixture")
    );
    let mut output = f.template.clone();
    output.model_step_id = snapshot.model_step_id;
    output.tool_calls.clear();
    output.usage.input_tokens = 500;
    output.usage.output_tokens = 100;
    store
        .database
        .unit_of_work(|tx| owner::record_output(tx, &snapshot, &output, f.at))
        .expect("model ownership fixture");
    let after = serde_json::to_value(
        work::goal(store.database.connection(), f.turn.turn_task_id)
            .expect("model ownership fixture"),
    )
    .expect("model ownership fixture");
    assert_eq!(before, after, "maintenance usage never debits the Goal");
    let changed = snapshot.clone();
    store
        .database
        .connection()
        .execute(
            "UPDATE model_execution_snapshots SET session_id=?2 WHERE id=?1",
            [changed.id.to_string(), SessionId::new().to_string()],
        )
        .unwrap_err(); // FK protects nonexistent sessions.
    assert!(
        store
            .database
            .unit_of_work(|tx| owner::close(
                tx,
                snapshot.model_step_id,
                RuntimeInstanceId::new(),
                "foreign runtime",
                f.at
            ))
            .is_err()
    );
    store
        .database
        .unit_of_work(|tx| owner::interrupt_previous_process(tx, RuntimeInstanceId::new(), f.at))
        .expect("model ownership fixture");
    assert!(
        !owner::authorize_model(store.database.connection(), snapshot.model_step_id)
            .expect("model ownership fixture")
    );
    assert!(
        model::agent_transport::owning_step(store.database.connection(), snapshot.model_step_id)
            .is_err()
    );
    assert!(matches!(
        turns::load(store.database.connection(), f.turn.turn_task_id)
            .expect("model ownership fixture")
            .state,
        TurnTaskState::Completed { .. }
    ));
    let mut mutated = snapshot.clone();
    mutated.model_profile_id = ModelProfileId::new();
    assert!(
        store
            .database
            .unit_of_work(|tx| owner::open(tx, f.turn.agent_run_id, runtime, &mutated, f.at))
            .is_err()
    );
}

#[test]
fn interrupt_previous_process_uses_tracked_open_leases_after_seeding() {
    let temp = tempfile::tempdir().expect("temp");
    let mut store = V2Store::create(&temp.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let input = NormalCompleteInput {
        lineage_id: f.turn.lineage_id,
        expected_lineage_revision: Revision::INITIAL,
        final_report: "Verified".into(),
        disclosed_limitations: vec![],
    };
    let batch = f.admit(
        &mut store,
        vec![("normal.complete", serde_json::to_value(&input).expect("normal complete"))],
    );
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            f.success(tx, &batch, 0)?;
            aura_persistence_v2::agent::history::complete_batch(
                tx,
                batch.batch.tool_batch_id,
                f.at,
            )?;
            aura_persistence_v2::agent::completion::normal(
                tx,
                f.step.model_step_id,
                batch.batch.tool_batch_id,
                &input,
                false,
                f.at,
            )?;
            Ok(())
        })
        .expect("complete turn");

    // First startup seeds the active-lease index.
    let runtime_one = RuntimeInstanceId::new();
    store
        .database
        .unit_of_work(|tx| owner::interrupt_previous_process(tx, runtime_one, f.at))
        .expect("seed active leases");

    // Insert unrelated large snapshots that must not be scanned on subsequent startups.
    let padding = "x".repeat(4096);
    for _ in 0..200 {
        let sid = ModelExecutionSnapshotId::new();
        let step = ModelStepId::new();
        store
            .database
            .connection()
            .execute(
                "INSERT INTO model_execution_snapshots(id,session_id,endpoint_id,profile_id,payload) \
                 VALUES(?1,?2,'endpoint','profile',?3)",
                rusqlite::params![
                    sid.to_string(),
                    f.turn.session_id.to_string(),
                    format!(r#"{{"id":"{sid}","model_step_id":"{step}","pad":"{padding}"}}"#)
                ],
            )
            .expect("insert snapshot");
    }

    // Open a lease after seeding, then simulate a restart from a new runtime.
    let mut snapshot = aura_contract_schema::canonical_fixture()
        .expect("fixture")
        .models
        .execution_snapshot
        .expect("snapshot");
    snapshot.id = ModelExecutionSnapshotId::new();
    snapshot.model_step_id = ModelStepId::new();
    snapshot.prompt_bundle_snapshot_id =
        turns::load_run(store.database.connection(), f.turn.agent_run_id)
            .expect("run")
            .prompt_bundle_snapshot_id;
    store
        .database
        .unit_of_work(|tx| owner::open(tx, f.turn.agent_run_id, runtime_one, &snapshot, f.at))
        .expect("open tracked lease");

    // Verify the second startup closes the tracked lease without scanning model_execution_snapshots.
    let ops = std::sync::Arc::new(std::sync::atomic::AtomicU64::new(0));
    let seen = std::sync::Arc::clone(&ops);
    store
        .database
        .connection()
        .progress_handler(
            500,
            Some(move || {
                seen.fetch_add(1, std::sync::atomic::Ordering::Relaxed);
                false
            }),
        )
        .expect("progress handler");
    let runtime_two = RuntimeInstanceId::new();
    store
        .database
        .unit_of_work(|tx| owner::interrupt_previous_process(tx, runtime_two, f.at))
        .expect("second startup");
    store
        .database
        .connection()
        .progress_handler(500, None::<fn() -> bool>)
        .expect("clear progress handler");
    assert!(
        !owner::authorize_model(store.database.connection(), snapshot.model_step_id)
            .expect("authorize"),
        "tracked lease from previous runtime must be closed"
    );
    assert!(
        ops.load(std::sync::atomic::Ordering::Relaxed) < 50,
        "startup should not scan model_execution_snapshots (ticks={})",
        ops.load(std::sync::atomic::Ordering::Relaxed)
    );
}

#[test]
fn auxiliary_model_records_draft_tool_calls_without_charging_goal() {
    let temp = tempfile::tempdir().expect("model ownership fixture");
    let mut store = V2Store::create(&temp.path().join("v2")).expect("model ownership fixture");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let mut snapshot = aura_contract_schema::canonical_fixture()
        .expect("model ownership fixture")
        .models
        .execution_snapshot
        .expect("model ownership fixture");
    snapshot.id = ModelExecutionSnapshotId::new();
    snapshot.model_step_id = ModelStepId::new();
    snapshot.prompt_bundle_snapshot_id =
        turns::load_run(store.database.connection(), f.turn.agent_run_id)
            .expect("model ownership fixture")
            .prompt_bundle_snapshot_id;
    let runtime = RuntimeInstanceId::new();
    let input = NormalCompleteInput {
        lineage_id: f.turn.lineage_id,
        expected_lineage_revision: Revision::INITIAL,
        final_report: "Verified".into(),
        disclosed_limitations: vec![],
    };
    let batch = f.admit(
        &mut store,
        vec![("normal.complete", serde_json::to_value(&input).expect("normal complete"))],
    );
    store
        .database
        .unit_of_work(|tx| -> StoreResult<()> {
            f.success(tx, &batch, 0)?;
            aura_persistence_v2::agent::history::complete_batch(
                tx,
                batch.batch.tool_batch_id,
                f.at,
            )?;
            aura_persistence_v2::agent::completion::normal(
                tx,
                f.step.model_step_id,
                batch.batch.tool_batch_id,
                &input,
                false,
                f.at,
            )?;
            owner::open(tx, f.turn.agent_run_id, runtime, &snapshot, f.at)
        })
        .expect("open lease");
    let before = serde_json::to_value(
        work::goal(store.database.connection(), f.turn.turn_task_id).expect("goal before"),
    )
    .expect("goal json");
    let mut output = f.template.clone();
    output.model_step_id = snapshot.model_step_id;
    output.stop_reason = aura_model_domain::NormalizedStopReason::ToolCalls;
    let tool_call_id = ToolCallId::new();
    output.tool_calls = vec![aura_model_domain::NormalizedToolCall {
        tool_call_id,
        provider_call_id: aura_model_domain::ProviderToolCallId::new("call_maint_1")
            .expect("provider call id"),
        position: 0,
        tool_name: "create_memory".into(),
        arguments_json: r#"{"title":"t","category":"project","body":"- b"}"#.into(),
    }];
    output.usage.input_tokens = 320;
    output.usage.output_tokens = 80;
    store
        .database
        .unit_of_work(|tx| owner::record_output(tx, &snapshot, &output, f.at))
        .expect("record output with maintenance tool call");
    let after = serde_json::to_value(
        work::goal(store.database.connection(), f.turn.turn_task_id).expect("goal after"),
    )
    .expect("goal json");
    assert_eq!(before, after, "maintenance tool-call usage never debits the Goal");
}

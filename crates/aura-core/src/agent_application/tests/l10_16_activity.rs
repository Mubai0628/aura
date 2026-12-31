//! The sidebar asks Core which
//! conversations have a turn under way; a turn the model is answering shows, and a cancelled one
//! leaves. Asked about, the turn that left says how it ended, for the notifications.
use super::*;

async fn activity(
    runtime: &crate::RuntimeState,
    ended: &[aura_domain_common::TurnTaskId],
) -> AgentSessionsActivity {
    serde_json::from_value(
        crate::r03_tests::success(
            runtime,
            "agent.sessions.activity",
            json!({"ended_turns": ended}),
        )
        .await,
    )
    .expect("activity")
}

#[tokio::test]
async fn the_sidebar_sees_a_turn_under_way_until_it_ends() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Hold).await;
    let (runtime, start) = waiting::begin(&host, &provider, AgentTaskMode::Normal).await;
    let request =
        AgentRunRequest { session_id: start.turn.session_id, agent_run_id: start.run.agent_run_id };
    waiting::wait(&runtime, &request, |p| {
        matches!(p.run.state, AgentRunState::ModelRunning { .. })
    })
    .await;
    let turn = start.turn.turn_task_id;
    assert_eq!(
        activity(&runtime, &[]).await.sessions,
        [AgentSessionActivity {
            session_id: request.session_id,
            state: AgentSessionActivityState::Running,
            turn_task_ids: vec![turn],
            waiting_for: None,
        }]
    );
    assert!(activity(&runtime, &[turn]).await.ended.is_empty(), "it has not ended");

    crate::r03_tests::success(&runtime, "agent.cancel", json!(request)).await;
    let after = activity(&runtime, &[turn]).await;
    assert!(after.sessions.is_empty(), "a cancelled turn is not under way");
    assert_eq!(
        after.ended,
        [AgentTurnEnded {
            session_id: request.session_id,
            turn_task_id: turn,
            outcome: AgentTurnOutcome::Cancelled,
        }]
    );
}

#[tokio::test]
async fn orphaned_peer_deliveries_do_not_break_activity_reads() {
    let host = crate::r03_tests::Fixture::new();
    let provider = Provider::scenario(Scenario::Hold).await;
    let (runtime, start) = waiting::begin(&host, &provider, AgentTaskMode::Normal).await;
    let request =
        AgentRunRequest { session_id: start.turn.session_id, agent_run_id: start.run.agent_run_id };
    waiting::wait(&runtime, &request, |p| {
        matches!(p.run.state, AgentRunState::ModelRunning { .. })
    })
    .await;

    let crate::StartupMode::Ready(services) = &runtime.startup_mode else {
        panic!("Core ready");
    };
    let live_session = start.turn.session_id;
    let deleted_target_session = SessionId::new();
    let deleted_source_session = SessionId::new();
    let deleted_turn = TurnTaskId::new();
    let deleted_run = AgentRunId::new();
    let call_deleted_target = ToolCallId::new();
    let call_deleted_source = ToolCallId::new();
    let delivery_deleted_target = EventId::new();
    let delivery_deleted_source = EventId::new();
    let root_event = EventId::new();
    let now = UtcTimestamp::now().to_string();

    {
        let agent = services.agent_required();
        let mut journal = agent.store().journal().lock().expect("journal lock");
        // Simulate legacy orphaned rows left after peer sessions were removed without foreign-key cascades:
        // (1) target session/turn/run deleted; (2) source session deleted while target run still exists.
        journal.database.connection().execute_batch("PRAGMA foreign_keys = OFF;").expect("fk off");
        let orphan_target_turn = TurnTaskId::new();
        let orphan_target_run = AgentRunId::new();
        let inserted = journal.database.unit_of_work(|tx| {
            tx.execute(
                "INSERT INTO turn_tasks VALUES(?1,?2,'completed',1,'{}')",
                rusqlite::params![orphan_target_turn.to_string(), live_session.to_string()],
            )?;
            tx.execute(
                "INSERT INTO agent_runs VALUES(?1,?2,NULL,'completed',1,'{}')",
                rusqlite::params![orphan_target_run.to_string(), orphan_target_turn.to_string()],
            )?;
            tx.execute(
                "INSERT INTO agent_collaboration_dispatches VALUES(?1,?2,?3,?4,'{}','{}',?5)",
                rusqlite::params![
                    call_deleted_target.to_string(),
                    live_session.to_string(),
                    start.turn.turn_task_id.to_string(),
                    root_event.to_string(),
                    now
                ],
            )?;
            tx.execute(
                "INSERT INTO agent_collaboration_deliveries VALUES(?1,?2,?3,?4,?5)",
                rusqlite::params![
                    delivery_deleted_target.to_string(),
                    call_deleted_target.to_string(),
                    deleted_target_session.to_string(),
                    deleted_turn.to_string(),
                    deleted_run.to_string()
                ],
            )?;
            tx.execute(
                "INSERT INTO agent_collaboration_dispatches VALUES(?1,?2,?3,?4,'{}','{}',?5)",
                rusqlite::params![
                    call_deleted_source.to_string(),
                    deleted_source_session.to_string(),
                    deleted_turn.to_string(),
                    root_event.to_string(),
                    now
                ],
            )?;
            tx.execute(
                "INSERT INTO agent_collaboration_deliveries VALUES(?1,?2,?3,?4,?5)",
                rusqlite::params![
                    delivery_deleted_source.to_string(),
                    call_deleted_source.to_string(),
                    live_session.to_string(),
                    orphan_target_turn.to_string(),
                    orphan_target_run.to_string()
                ],
            )?;
            Ok::<(), rusqlite::Error>(())
        });
        journal.database.connection().execute_batch("PRAGMA foreign_keys = ON;").expect("fk on");
        inserted.expect("insert orphan deliveries");
    }

    let current = activity(&runtime, &[]).await;
    assert_eq!(
        current.sessions,
        [AgentSessionActivity {
            session_id: live_session,
            state: AgentSessionActivityState::Running,
            turn_task_ids: vec![start.turn.turn_task_id],
            waiting_for: None,
        }]
    );
    assert!(current.peer_results.is_empty());

    crate::r03_tests::success(&runtime, "agent.cancel", json!(request)).await;
}

#![allow(clippy::unwrap_used)]
use crate::support;
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_model_domain::NormalizedStopReason;
use aura_persistence_v2::{
    V2Store,
    agent::{guard, lifecycle, lineage, mode, reconcile, session, turns},
    context,
};

fn next_turn(store: &mut V2Store, old: &TurnTask, text: &str) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            let mut closed = old.clone();
            closed
                .transition(
                    old.revision,
                    TurnTaskState::Completed { final_report: "Turn finished".into() },
                    old.updated_at,
                )
                .expect("transition");
            turns::save_completed(tx, old, &closed)?;
            let previous = session::load(tx, old.session_id)?;
            let mut idle = previous.clone();
            idle.active_turn = None;
            idle.active_lineage = None;
            idle.revision = Revision::new(previous.revision.value() + 1);
            session::save(tx, &previous, &idle, old.updated_at)?;
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle fixture")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            context::insert_bundle(tx, old.session_id, &bundle)?;
            let user = OriginalUserMessage::new(
                EventId::new(),
                old.session_id,
                text.into(),
                UserMessageOrigin::UserInput,
                old.updated_at,
            )
            .expect("user");
            lifecycle::start(tx, &user, AgentTaskMode::Normal, None, bundle.id)
        })
        .expect("next turn")
}

#[test]
fn plan_and_goal_persist_across_new_turns_until_terminated() {
    for mode in [AgentTaskMode::Plan, AgentTaskMode::Goal] {
        let dir = tempfile::tempdir().expect("dir");
        let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
        let f = support::Fixture::new(&mut store, mode);
        let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
        assert_eq!(view.mode, mode);
        let next = next_turn(&mut store, &f.turn, "Stay in the same mode");
        assert_eq!(next.mode, mode);
        let after = mode::view(store.database.connection(), next.session_id).expect("kept");
        assert_eq!(after.mode, mode);
        assert!(!after.paused);
        store
            .database
            .unit_of_work(|tx| {
                mode::control(
                    tx,
                    CommandInvocationId::new(),
                    &AgentModeControlRequest {
                        session_id: next.session_id,
                        expected_revision: after.revision,
                        action: AgentModeControlAction::Terminate,
                    },
                    f.at,
                )
            })
            .expect("terminate");
        assert_eq!(
            mode::view(store.database.connection(), next.session_id).expect("normal").mode,
            AgentTaskMode::Normal
        );
    }
}

#[test]
fn goal_pause_and_budget_edit_keep_usage() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    let paused = store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: view.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("pause");
    assert!(paused.paused);
    assert_eq!(paused.mode, AgentTaskMode::Goal);
    let edited = store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: paused.revision,
                    action: AgentModeControlAction::EditGoalBudget {
                        goal_budget: GoalBudget { max_tokens: Some(9_000), max_turns: Some(20) },
                    },
                },
                f.at,
            )
        })
        .expect("edit");
    assert_eq!(edited.goal_budget.as_ref().map(|b| b.max_tokens), Some(Some(9_000)));
    assert_eq!(
        edited.inherited_goal.as_ref().map(|g| g.consumed_tokens),
        paused.inherited_goal.as_ref().map(|g| g.consumed_tokens)
    );
    store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: edited.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("still goal");
}

#[test]
fn plan_rejects_pause_and_budget_edit() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Plan);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                mode::control(
                    tx,
                    CommandInvocationId::new(),
                    &AgentModeControlRequest {
                        session_id: f.turn.session_id,
                        expected_revision: view.revision,
                        action: AgentModeControlAction::PauseGoal,
                    },
                    f.at,
                )
            })
            .is_err()
    );
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                mode::control(
                    tx,
                    CommandInvocationId::new(),
                    &AgentModeControlRequest {
                        session_id: f.turn.session_id,
                        expected_revision: view.revision,
                        action: AgentModeControlAction::EditGoalBudget {
                            goal_budget: GoalBudget { max_tokens: Some(1_000), max_turns: None },
                        },
                    },
                    f.at,
                )
            })
            .is_err()
    );
    assert_eq!(
        mode::view(store.database.connection(), f.turn.session_id).expect("unchanged").mode,
        AgentTaskMode::Plan
    );
}

#[test]
fn paused_goal_continues_on_the_next_user_message() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: view.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("pause");
    let next = store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle fixture")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            context::insert_bundle(tx, f.turn.session_id, &bundle)?;
            let user = OriginalUserMessage::new(
                EventId::new(),
                f.turn.session_id,
                "Continue the paused Goal".into(),
                UserMessageOrigin::UserInput,
                f.at,
            )
            .expect("user");
            lifecycle::start(tx, &user, AgentTaskMode::Normal, None, bundle.id)
        })
        .expect("next message");
    assert_eq!(next.mode, AgentTaskMode::Normal);
    let held = mode::view(store.database.connection(), next.session_id).expect("held");
    assert_eq!(held.mode, AgentTaskMode::Goal);
    assert!(held.paused);
    assert!(held.disposition_required);
}

fn start_message(
    store: &mut V2Store,
    session: SessionId,
    text: &str,
    mode: AgentTaskMode,
    budget: Option<GoalBudget>,
    at: UtcTimestamp,
) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle fixture")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            context::insert_bundle(tx, session, &bundle)?;
            let user = OriginalUserMessage::new(
                EventId::new(),
                session,
                text.into(),
                UserMessageOrigin::UserInput,
                at,
            )
            .expect("user");
            lifecycle::start(tx, &user, mode, budget, bundle.id)
        })
        .expect("start message")
}

#[test]
fn paused_goal_continues_only_after_an_explicit_decision() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: view.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("pause");
    let next = start_message(
        &mut store,
        f.turn.session_id,
        "Continue the paused Goal",
        AgentTaskMode::Normal,
        None,
        f.at,
    );
    assert_eq!(next.mode, AgentTaskMode::Normal);
    store
        .database
        .unit_of_work(|tx| {
            mode::decide(
                tx,
                next.turn_task_id,
                &ModeDispositionInput {
                    decision: ModeDispositionDecision::Continue,
                    reason: "The user asked to continue this Goal.".into(),
                },
                f.at,
            )
        })
        .expect("continue");
    let continued = turns::load(store.database.connection(), next.turn_task_id).expect("turn");
    assert_eq!(continued.mode, AgentTaskMode::Goal);
    let episode = mode::view(store.database.connection(), next.session_id).expect("episode");
    assert_eq!(episode.mode, AgentTaskMode::Goal);
    assert!(!episode.paused);
    assert!(!episode.disposition_required);
    assert!(episode.inherited_goal.is_some() || episode.goal_budget.is_some());
}

#[test]
fn unrelated_message_can_skip_a_paused_goal() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: view.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("pause");
    let next = start_message(
        &mut store,
        f.turn.session_id,
        "Please answer a different question",
        AgentTaskMode::Normal,
        None,
        f.at,
    );
    let skipped = store
        .database
        .unit_of_work(|tx| {
            mode::decide(
                tx,
                next.turn_task_id,
                &ModeDispositionInput {
                    decision: ModeDispositionDecision::Skip,
                    reason: "The message is unrelated to the paused Goal.".into(),
                },
                f.at,
            )
        })
        .expect("skip");
    assert_eq!(skipped.mode, AgentTaskMode::Normal);
    assert_eq!(skipped.end_reason, Some(ModeEpisodeEndReason::Skipped));
    assert_eq!(
        turns::load(store.database.connection(), next.turn_task_id).expect("turn").mode,
        AgentTaskMode::Normal
    );
}

#[test]
fn explicit_goal_after_pause_starts_a_new_cycle() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Goal);
    let view = mode::view(store.database.connection(), f.turn.session_id).expect("episode");
    let before =
        mode::load(store.database.connection(), f.turn.session_id).expect("episode").unwrap();
    store
        .database
        .unit_of_work(|tx| {
            mode::control(
                tx,
                CommandInvocationId::new(),
                &AgentModeControlRequest {
                    session_id: f.turn.session_id,
                    expected_revision: view.revision,
                    action: AgentModeControlAction::PauseGoal,
                },
                f.at,
            )
        })
        .expect("pause");
    let later = "2026-09-07T00:01:00Z".parse().expect("time");
    let next = start_message(
        &mut store,
        f.turn.session_id,
        "Start a new Goal",
        AgentTaskMode::Goal,
        Some(GoalBudget { max_tokens: Some(50), max_turns: Some(2) }),
        later,
    );
    assert_eq!(next.mode, AgentTaskMode::Goal);
    let episode = mode::load(store.database.connection(), next.session_id).expect("load").unwrap();
    assert_eq!(episode.created_at, later);
    assert_ne!(episode.created_at, before.created_at);
    assert!(episode.inherited_goal.is_none());
    assert_eq!(episode.goal_budget.unwrap().max_tokens, Some(50));
    assert!(!episode.paused);
    let history: Vec<String> = {
        let connection = store.database.connection();
        let mut query = connection
            .prepare("SELECT payload FROM events WHERE kind='agent.mode_episode' ORDER BY sequence")
            .expect("history");
        query
            .query_map([], |row| row.get::<_, String>(0))
            .expect("rows")
            .map(|row| row.expect("payload"))
            .collect()
    };
    assert!(history.iter().any(|payload| payload.contains("\"skipped\"")));
}

#[test]
fn protocol_end_turn_reminds_once_then_stops() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let first = store
        .database
        .unit_of_work(|tx| {
            guard::note_end_turn(
                tx,
                f.turn.agent_run_id,
                NormalizedStopReason::EndTurn,
                false,
                f.at,
            )
        })
        .expect("first");
    assert_eq!(first, None);
    assert!(
        guard::load(store.database.connection(), f.turn.turn_task_id)
            .expect("guard")
            .completion_reminder_sent
    );
    store
        .database
        .unit_of_work(|tx| {
            guard::mark_feedback_delivered(tx, f.turn.turn_task_id, f.step.model_step_id, f.at)
        })
        .expect("feedback");
    let stopped = store
        .database
        .unit_of_work(|tx| {
            guard::note_end_turn(
                tx,
                f.turn.agent_run_id,
                NormalizedStopReason::EndTurn,
                false,
                f.at,
            )
        })
        .expect("second");
    assert_eq!(stopped, Some(TurnGuardStopReason::ProtocolNotCompleted));
    assert_eq!(
        guard::blocked(store.database.connection(), f.turn.turn_task_id).expect("blocked"),
        Some(TurnGuardStopReason::ProtocolNotCompleted)
    );
}

#[test]
fn truncated_or_refused_output_does_not_start_the_protocol_stop() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    for stop in [
        NormalizedStopReason::MaxOutputTokens,
        NormalizedStopReason::Refusal,
        NormalizedStopReason::ProviderIncomplete,
        NormalizedStopReason::Unknown,
    ] {
        let noted = store
            .database
            .unit_of_work(|tx| guard::note_end_turn(tx, f.turn.agent_run_id, stop, false, f.at))
            .expect("ignored");
        assert_eq!(noted, None);
    }
    let guard = guard::load(store.database.connection(), f.turn.turn_task_id).expect("guard");
    assert!(!guard.completion_reminder_sent);
    assert!(guard.stopped.is_none());
}

#[test]
fn deterministic_correction_stops_after_two_post_feedback_failures() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let failure = DeterministicFailure::schema_constraint(
        "limit",
        "1..=100",
        "101",
        "Submit a value in 1..=100",
    );
    store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &failure, f.at))
        .expect("first");
    store
        .database
        .unit_of_work(|tx| {
            guard::mark_feedback_delivered(tx, f.turn.turn_task_id, f.step.model_step_id, f.at)
        })
        .expect("feedback 1");
    store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &failure, f.at))
        .expect("second");
    store
        .database
        .unit_of_work(|tx| {
            guard::mark_feedback_delivered(tx, f.turn.turn_task_id, f.step.model_step_id, f.at)
        })
        .expect("feedback 2");
    let stopped = store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &failure, f.at))
        .expect("third");
    assert_eq!(stopped, Some(TurnGuardStopReason::DeterministicCorrectionExhausted));
}

#[test]
fn raising_the_same_limit_stays_in_sequence_and_an_accepted_value_starts_another() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let over = DeterministicFailure::schema_constraint(
        "limit",
        "1..=100",
        "101",
        "Submit a value in 1..=100",
    );
    let higher = DeterministicFailure::schema_constraint(
        "limit",
        "1..=100",
        "102",
        "Submit a value in 1..=100",
    );
    let accepted = DeterministicFailure::schema_constraint(
        "limit",
        "accepted value",
        "100",
        "100 is inside the limit and is a different constraint",
    );
    store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &over, f.at))
        .expect("101");
    store
        .database
        .unit_of_work(|tx| {
            guard::mark_feedback_delivered(tx, f.turn.turn_task_id, f.step.model_step_id, f.at)
        })
        .expect("feedback");
    let continued = store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &higher, f.at))
        .expect("102");
    assert_eq!(continued, None);
    let fresh = store
        .database
        .unit_of_work(|tx| guard::record_failure(tx, f.turn.turn_task_id, &accepted, f.at))
        .expect("100");
    assert_eq!(fresh, None);
    let guard = guard::load(store.database.connection(), f.turn.turn_task_id).expect("guard");
    assert_eq!(guard.corrections.len(), 2);
    assert_eq!(guard.corrections[0].remaining_attempts, 1);
    assert_eq!(guard.corrections[1].remaining_attempts, 2);
}

#[test]
fn reference_prior_does_not_activate_an_interrupted_lineage() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let original = lineage::load(store.database.connection(), f.turn.lineage_id).expect("original");
    let turn = next_turn(&mut store, &f.turn, "Use the earlier facts");
    let prior = lineage::load(store.database.connection(), original.lineage_id).expect("prior");
    let current = lineage::load(store.database.connection(), turn.lineage_id).expect("current");
    let referenced = store
        .database
        .unit_of_work(|tx| {
            reconcile::apply(
                tx,
                turn.turn_task_id,
                &TaskLineageReconcileInput {
                    current_user_event_id: turn.root_user_event_id,
                    active_lineage_id: Some(current.lineage_id),
                    expected_lineage_revision: Some(current.revision),
                    decision: TaskLineageReconcileDecision::ReferencePrior {
                        lineage_id: original.lineage_id,
                    },
                    relations: vec![],
                    completion_policy_update: None,
                    reason: "Cite readable background".into(),
                },
                f.at,
            )
        })
        .expect("reference");
    assert_eq!(referenced.lineage_id, current.lineage_id);
    assert_eq!(referenced.derived_from_lineage_id, Some(original.lineage_id));
    assert_eq!(
        lineage::load(store.database.connection(), prior.lineage_id)
            .expect("still interrupted")
            .state,
        TaskLineageState::InterruptedResumable
    );
}

/// A reference to a prior
/// task relates the new message to the prior task's own message.
#[test]
fn reference_prior_relates_the_new_message_to_the_prior_tasks_own_message() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let original = lineage::load(store.database.connection(), f.turn.lineage_id).expect("original");
    let turn = next_turn(&mut store, &f.turn, "继续");
    let current = lineage::load(store.database.connection(), turn.lineage_id).expect("current");
    let excerpt =
        |text: &str| UserMessageExcerptSelector { exact_text: text.into(), occurrence: 0 };
    let referenced = store
        .database
        .unit_of_work(|tx| {
            reconcile::apply(
                tx,
                turn.turn_task_id,
                &TaskLineageReconcileInput {
                    current_user_event_id: turn.root_user_event_id,
                    active_lineage_id: Some(current.lineage_id),
                    expected_lineage_revision: Some(current.revision),
                    decision: TaskLineageReconcileDecision::ReferencePrior {
                        lineage_id: original.lineage_id,
                    },
                    relations: vec![TaskLineageRelationInput {
                        earlier_user_event_id: Some(f.turn.root_user_event_id),
                        later_user_event_id: turn.root_user_event_id,
                        kind: TaskLineageRelationKind::Continues,
                        earlier_excerpt: Some(excerpt("requested work")),
                        later_excerpt: Some(excerpt("继续")),
                    }],
                    completion_policy_update: None,
                    reason: "继续之前的任务".into(),
                },
                f.at,
            )
        })
        .expect("the prior task's own message is a valid earlier message");
    assert_eq!(referenced.derived_from_lineage_id, Some(original.lineage_id));
    // The reference is the link; the current task's own relations stay among its own messages.
    assert!(
        referenced
            .relations
            .iter()
            .all(|relation| relation.earlier_user_event_id != Some(f.turn.root_user_event_id))
    );
}

#[test]
fn empty_continuation_stop_bounds_output_limit_and_empty_non_end_turn_loops() {
    use aura_model_domain::{AssistantContentBlock, ReasoningContentBlock};
    use aura_persistence_v2::agent::history;

    let record_step = |store: &mut V2Store,
                       f: &support::Fixture,
                       continuation: AgentContinuation,
                       stop: NormalizedStopReason,
                       text: &str| {
        store
            .database
            .unit_of_work(|tx| -> aura_persistence_core::StoreResult<_> {
                let run = turns::load_run(tx, f.turn.agent_run_id)?;
                let step = if matches!(continuation, AgentContinuation::Initial { .. }) {
                    turns::step(tx, f.step.model_step_id)?
                } else {
                    lifecycle::prepare_step(tx, run.agent_run_id, continuation, f.at)?
                };
                let mut snap = aura_contract_schema::canonical_fixture()
                    .expect("fixture")
                    .models
                    .execution_snapshot
                    .expect("snapshot");
                snap.id = ModelExecutionSnapshotId::new();
                snap.model_step_id = step.model_step_id;
                snap.prompt_bundle_snapshot_id = run.prompt_bundle_snapshot_id;
                aura_persistence_v2::model::insert_snapshot(tx, f.turn.session_id, &snap)?;
                let mut running_step = step.clone();
                running_step.state = ModelStepState::Running { execution_snapshot_id: snap.id };
                turns::save_step(tx, &step, &running_step)?;
                let mut running_run = run.clone();
                running_run.state =
                    AgentRunState::ModelRunning { model_step_id: step.model_step_id };
                running_run.revision = Revision::new(run.revision.value() + 1);
                turns::save_run(tx, &run, &running_run)?;
                let mut output = f.template.clone();
                output.model_step_id = step.model_step_id;
                output.stop_reason = stop;
                output.tool_calls.clear();
                output.assistant_blocks = if text.is_empty() {
                    Vec::new()
                } else {
                    vec![AssistantContentBlock {
                        block_id: ModelContentBlockId::new(),
                        text: text.to_owned(),
                        provider_reference: None,
                    }]
                };
                output.reasoning_blocks = vec![ReasoningContentBlock {
                    block_id: ModelContentBlockId::new(),
                    text: "We".to_owned(),
                    summary: None,
                    provider_reference: None,
                }];
                history::record_output(tx, &output, None, f.at)?;
                let mut ready_run = running_run.clone();
                ready_run.state = AgentRunState::PreparingContext;
                ready_run.next_model_ordinal += 1;
                ready_run.revision = Revision::new(running_run.revision.value() + 1);
                turns::save_run(tx, &running_run, &ready_run)?;
                Ok(step.model_step_id)
            })
            .expect("record step")
    };

    // Case 1: 3 consecutive empty MaxOutputTokens steps halt with agent.output_limit_exhausted.
    let dir1 = tempfile::tempdir().expect("dir");
    let mut store1 = V2Store::create(&dir1.path().join("v2")).expect("store");
    let f1 = support::Fixture::preflight(&mut store1, AgentTaskMode::Normal);
    let s1 = record_step(
        &mut store1,
        &f1,
        AgentContinuation::Initial { user_event_id: f1.turn.root_user_event_id },
        NormalizedStopReason::MaxOutputTokens,
        "",
    );
    assert_eq!(
        guard::empty_continuation_stop(store1.database.connection(), f1.turn.agent_run_id)
            .expect("check 1"),
        None
    );
    let s2 = record_step(
        &mut store1,
        &f1,
        AgentContinuation::CompletionReminder { previous_model_step_id: s1 },
        NormalizedStopReason::MaxOutputTokens,
        "",
    );
    assert_eq!(
        guard::empty_continuation_stop(store1.database.connection(), f1.turn.agent_run_id)
            .expect("check 2"),
        None
    );
    record_step(
        &mut store1,
        &f1,
        AgentContinuation::CompletionReminder { previous_model_step_id: s2 },
        NormalizedStopReason::MaxOutputTokens,
        "",
    );
    assert_eq!(
        guard::empty_continuation_stop(store1.database.connection(), f1.turn.agent_run_id)
            .expect("check 3"),
        Some("agent.output_limit_exhausted")
    );

    // Case 2: 3 consecutive empty Refusal steps halt with agent.protocol_not_completed.
    let dir2 = tempfile::tempdir().expect("dir");
    let mut store2 = V2Store::create(&dir2.path().join("v2")).expect("store");
    let f2 = support::Fixture::preflight(&mut store2, AgentTaskMode::Normal);
    let r1 = record_step(
        &mut store2,
        &f2,
        AgentContinuation::Initial { user_event_id: f2.turn.root_user_event_id },
        NormalizedStopReason::Refusal,
        "",
    );
    let r2 = record_step(
        &mut store2,
        &f2,
        AgentContinuation::CompletionReminder { previous_model_step_id: r1 },
        NormalizedStopReason::Refusal,
        "",
    );
    assert_eq!(
        guard::empty_continuation_stop(store2.database.connection(), f2.turn.agent_run_id)
            .expect("check ref 2"),
        None
    );
    record_step(
        &mut store2,
        &f2,
        AgentContinuation::CompletionReminder { previous_model_step_id: r2 },
        NormalizedStopReason::Refusal,
        "",
    );
    assert_eq!(
        guard::empty_continuation_stop(store2.database.connection(), f2.turn.agent_run_id)
            .expect("check ref 3"),
        Some("agent.protocol_not_completed")
    );

    // Case 3: A tool call step resets the trailing streak back to None.
    let dir3 = tempfile::tempdir().expect("dir");
    let mut store3 = V2Store::create(&dir3.path().join("v2")).expect("store");
    let f3 = support::Fixture::preflight(&mut store3, AgentTaskMode::Normal);
    let t1 = record_step(
        &mut store3,
        &f3,
        AgentContinuation::Initial { user_event_id: f3.turn.root_user_event_id },
        NormalizedStopReason::MaxOutputTokens,
        "",
    );
    let t2 = record_step(
        &mut store3,
        &f3,
        AgentContinuation::CompletionReminder { previous_model_step_id: t1 },
        NormalizedStopReason::MaxOutputTokens,
        "",
    );
    store3
        .database
        .unit_of_work(|tx| -> aura_persistence_core::StoreResult<_> {
            let run = turns::load_run(tx, f3.turn.agent_run_id)?;
            let step = lifecycle::prepare_step(
                tx,
                run.agent_run_id,
                AgentContinuation::CompletionReminder { previous_model_step_id: t2 },
                f3.at,
            )?;
            let mut snap = aura_contract_schema::canonical_fixture()
                .expect("fixture")
                .models
                .execution_snapshot
                .expect("snapshot");
            snap.id = ModelExecutionSnapshotId::new();
            snap.model_step_id = step.model_step_id;
            snap.prompt_bundle_snapshot_id = run.prompt_bundle_snapshot_id;
            aura_persistence_v2::model::insert_snapshot(tx, f3.turn.session_id, &snap)?;
            let mut running_step = step.clone();
            running_step.state = ModelStepState::Running { execution_snapshot_id: snap.id };
            turns::save_step(tx, &step, &running_step)?;
            let mut running_run = run.clone();
            running_run.state = AgentRunState::ModelRunning { model_step_id: step.model_step_id };
            running_run.revision = Revision::new(run.revision.value() + 1);
            turns::save_run(tx, &run, &running_run)?;
            let mut output = f3.template.clone();
            output.model_step_id = step.model_step_id;
            output.stop_reason = NormalizedStopReason::ToolCalls;
            output.assistant_blocks.clear();
            output.tool_calls = vec![aura_model_domain::NormalizedToolCall {
                tool_call_id: ToolCallId::new(),
                provider_call_id: "call_reset".parse().expect("provider ID"),
                tool_name: "fs.read".into(),
                position: 0,
                arguments_json: "{}".into(),
            }];
            let batch_id = ToolBatchId::new();
            history::record_output(tx, &output, Some(batch_id), f3.at)?;
            Ok(())
        })
        .expect("record tool call step");
    assert_eq!(
        guard::empty_continuation_stop(store3.database.connection(), f3.turn.agent_run_id)
            .expect("reset after tool call"),
        None
    );
}

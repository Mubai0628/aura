use crate::support;
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_v2::{
    V2Store,
    agent::{lifecycle, lineage, reconcile, recovery, resumption, session, turns},
    context,
};

fn next_turn(store: &mut V2Store, old: &TurnTask, text: &str) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            let previous = session::load(tx, old.session_id)?;
            if !old.state.terminal() {
                let mut closed = old.clone();
                closed
                    .transition(old.revision, TurnTaskState::Cancelled, old.updated_at)
                    .expect("transition");
                turns::save(tx, old, &closed)?;
            }
            if previous.active_turn.is_some() || previous.active_lineage.is_some() {
                let mut idle = previous.clone();
                idle.active_turn = None;
                idle.active_lineage = None;
                idle.revision = Revision::new(previous.revision.value() + 1);
                session::save(tx, &previous, &idle, old.updated_at)?;
            }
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
        .expect("next real user turn")
}
fn decision(
    turn: &TurnTask,
    prior: &TaskLineage,
    kind: TaskLineageReconcileDecision,
    relation: TaskLineageRelationKind,
    text: &str,
) -> TaskLineageReconcileInput {
    TaskLineageReconcileInput {
        current_user_event_id: turn.root_user_event_id,
        active_lineage_id: Some(prior.lineage_id),
        expected_lineage_revision: Some(prior.revision),
        decision: kind,
        relations: vec![TaskLineageRelationInput {
            earlier_user_event_id: Some(prior.root_user_event_id),
            later_user_event_id: turn.root_user_event_id,
            kind: relation,
            earlier_excerpt: None,
            later_excerpt: Some(UserMessageExcerptSelector {
                exact_text: text.into(),
                occurrence: 0,
            }),
        }],
        completion_policy_update: None,
        reason: "Relation grounded in the exact user source".into(),
    }
}
#[test]
fn idle_next_turn_owns_an_active_lineage_without_reactivating_the_prior() {
    let dir = tempfile::tempdir().expect("dir");
    let root = dir.path().join("v2");
    let mut store = V2Store::create(&root).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let original = lineage::load(store.database.connection(), f.turn.lineage_id).expect("lineage");
    let turn = next_turn(&mut store, &f.turn, "Also test cancellation");
    let state = session::load(store.database.connection(), turn.session_id).expect("state");
    let current = lineage::load(store.database.connection(), turn.lineage_id).expect("current");
    let prior = lineage::load(store.database.connection(), original.lineage_id).expect("prior");
    assert!(!turn.lineage_resolution_required);
    assert_eq!(state.active_lineage, Some(turn.lineage_id));
    assert_eq!(current.state, TaskLineageState::Active);
    assert_eq!(prior.state, TaskLineageState::InterruptedResumable);
    assert_ne!(current.lineage_id, original.lineage_id);
    let resume = TaskLineageReconcileInput {
        current_user_event_id: turn.root_user_event_id,
        active_lineage_id: Some(original.lineage_id),
        expected_lineage_revision: Some(prior.revision),
        decision: TaskLineageReconcileDecision::ResumeSuspended { lineage_id: original.lineage_id },
        relations: vec![],
        completion_policy_update: None,
        reason: "Must not reactivate".into(),
    };
    assert!(
        store
            .database
            .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &resume, f.at))
            .is_err()
    );
    let expire = TaskLineageReconcileInput {
        current_user_event_id: turn.root_user_event_id,
        active_lineage_id: Some(turn.lineage_id),
        expected_lineage_revision: Some(prior.revision),
        decision: TaskLineageReconcileDecision::ExpirePrior { lineage_id: original.lineage_id },
        relations: vec![],
        completion_policy_update: None,
        reason: "Background record is no longer a current obligation".into(),
    };
    let expired = store
        .database
        .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &expire, f.at))
        .expect("expire");
    assert_eq!(expired.state, TaskLineageState::Expired);
    assert_eq!(
        lineage::load(store.database.connection(), turn.lineage_id).expect("current stays").state,
        TaskLineageState::Active
    );
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                let previous = lineage::load(tx, original.lineage_id)?;
                let mut resumed = previous.clone();
                resumed.state = TaskLineageState::Active;
                resumed.advance_revision(previous.revision, f.at).expect("revision");
                lineage::save(tx, &previous, &resumed)
            })
            .is_err()
    );
}
#[test]
fn mixed_source_ranges_remain_distinct_and_missing_text_rolls_back() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let turn = next_turn(&mut store, &f.turn, "补测取消。另写报告。");
    let current = lineage::load(store.database.connection(), turn.lineage_id).expect("current");
    let mut input = decision(
        &turn,
        &current,
        TaskLineageReconcileDecision::Mixed,
        TaskLineageRelationKind::AddsRequirement,
        "补测取消。",
    );
    assert!(
        store
            .database
            .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &input, f.at))
            .is_err()
    );
    input.relations.push(TaskLineageRelationInput {
        earlier_user_event_id: None,
        later_user_event_id: turn.root_user_event_id,
        kind: TaskLineageRelationKind::ReclassifiesUnrelatedPart,
        earlier_excerpt: None,
        later_excerpt: Some(UserMessageExcerptSelector {
            exact_text: "另写报告。".into(),
            occurrence: 0,
        }),
    });
    let selected = store
        .database
        .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &input, f.at))
        .expect("mixed");
    assert_eq!(selected.state, TaskLineageState::Active);
    let state = session::load(store.database.connection(), turn.session_id).expect("state");
    assert!(state.open_lineages.len() >= 2);
    let sibling = state
        .open_lineages
        .iter()
        .map(|id| lineage::load(store.database.connection(), *id).expect("open"))
        .find(|l| l.state == TaskLineageState::SuspendedByTopicSwitch)
        .expect("sibling");
    assert_eq!(sibling.sources[0].immutable_preview, "另写报告。");
    assert_eq!(sibling.root_user_event_id, turn.root_user_event_id);
}
#[test]
fn explicit_cancellation_preserves_source_history_and_cannot_be_resumed() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let old = lineage::load(store.database.connection(), f.turn.lineage_id).expect("lineage");
    let turn = next_turn(&mut store, &f.turn, "Cancel that task");
    let current = lineage::load(store.database.connection(), turn.lineage_id).expect("current");
    let mut input = decision(
        &turn,
        &current,
        TaskLineageReconcileDecision::CancelExisting,
        TaskLineageRelationKind::CancelsTask,
        "forged user text",
    );
    assert!(
        store
            .database
            .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &input, f.at))
            .is_err()
    );
    input.relations[0].later_excerpt.as_mut().expect("selector").exact_text =
        "Cancel that task".into();
    let cancelled = store
        .database
        .unit_of_work(|tx| reconcile::apply(tx, turn.turn_task_id, &input, f.at))
        .expect("cancelled");
    assert_eq!(cancelled.state, TaskLineageState::CancelledByUser);
    assert_eq!(cancelled.sources[0].user_event_id, turn.root_user_event_id);
    assert_eq!(
        turns::load(store.database.connection(), turn.turn_task_id).expect("turn").state,
        TurnTaskState::Cancelled
    );
    assert_eq!(
        lineage::load(store.database.connection(), old.lineage_id).expect("prior").state,
        TaskLineageState::InterruptedResumable
    );
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                let mut resumed = cancelled.clone();
                resumed.state = TaskLineageState::Active;
                resumed.advance_revision(cancelled.revision, f.at).expect("revision");
                lineage::save(tx, &cancelled, &resumed)
            })
            .is_err()
    );
}

fn interrupt_turn(store: &mut V2Store, turn: &TurnTask) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            recovery::interrupt(tx, turn.agent_run_id, "test interruption", true, turn.updated_at)?;
            turns::load(tx, turn.turn_task_id)
        })
        .expect("interrupted turn")
}

fn resume_turn(store: &mut V2Store, source: &TurnTask) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle fixture")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            context::insert_bundle(tx, source.session_id, &bundle)?;
            resumption::start_manual(
                tx,
                resumption::ResumePoint::from(source),
                None,
                None,
                |_, _| InterruptedProcessState::Ended,
                bundle.id,
                source.updated_at,
            )
        })
        .expect("resumed turn")
}

#[test]
fn resuming_an_interrupted_task_retires_same_root_predecessors_and_keeps_source_text() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let root_event_id = f.turn.root_user_event_id;
    let lin1 = f.turn.lineage_id;

    let stopped1 = interrupt_turn(&mut store, &f.turn);
    let turn2 = resume_turn(&mut store, &stopped1);
    let lin2 = turn2.lineage_id;
    let db = store.database.connection();
    assert_eq!(lineage::load(db, lin1).expect("lin1").state, TaskLineageState::Expired);
    assert_eq!(lineage::load(db, lin2).expect("lin2").state, TaskLineageState::Active);
    assert_eq!(session::load(db, f.turn.session_id).expect("state").open_lineages, vec![lin2]);

    let stopped2 = interrupt_turn(&mut store, &turn2);
    let turn3 = resume_turn(&mut store, &stopped2);
    let lin3 = turn3.lineage_id;
    let db = store.database.connection();
    assert_eq!(lineage::load(db, lin2).expect("lin2").state, TaskLineageState::Expired);
    assert_eq!(lineage::load(db, lin3).expect("lin3").state, TaskLineageState::Active);
    assert_eq!(session::load(db, f.turn.session_id).expect("state").open_lineages, vec![lin3]);
    assert_eq!(
        session::user_message(db, f.turn.session_id, root_event_id).expect("source").text,
        "Verify the requested work"
    );

    let lin3_rec = lineage::load(db, lin3).expect("lin3");
    let cancel_msg = OriginalUserMessage::new(
        EventId::new(),
        turn3.session_id,
        "Stop this task now".into(),
        UserMessageOrigin::Steer,
        turn3.updated_at,
    )
    .expect("steer");
    store
        .database
        .unit_of_work(|tx| {
            session::add_user_message(tx, &cancel_msg)?;
            let input = TaskLineageReconcileInput {
                current_user_event_id: cancel_msg.event_id,
                active_lineage_id: Some(lin3),
                expected_lineage_revision: Some(lin3_rec.revision),
                decision: TaskLineageReconcileDecision::CancelExisting,
                relations: vec![TaskLineageRelationInput {
                    earlier_user_event_id: Some(root_event_id),
                    later_user_event_id: cancel_msg.event_id,
                    kind: TaskLineageRelationKind::CancelsTask,
                    earlier_excerpt: None,
                    later_excerpt: Some(UserMessageExcerptSelector {
                        exact_text: "Stop this task now".into(),
                        occurrence: 0,
                    }),
                }],
                completion_policy_update: None,
                reason: "User explicitly cancelled".into(),
            };
            reconcile::apply(tx, turn3.turn_task_id, &input, turn3.updated_at)
        })
        .expect("cancel turn3");
    let db = store.database.connection();
    assert!(session::load(db, f.turn.session_id).expect("state").open_lineages.is_empty());
    assert_eq!(
        session::user_message(db, f.turn.session_id, root_event_id).expect("source").text,
        "Verify the requested work"
    );
}

#[test]
fn legacy_leaked_continuation_ancestors_self_heal_without_touching_unresumed_tasks() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let stopped_a1 = interrupt_turn(&mut store, &f.turn);
    let lin_a1 = stopped_a1.lineage_id;

    // Simulate a legacy continuation row where A1 remained InterruptedResumable in open_lineages
    // while A2 was created with derived_from_lineage_id = Some(A1) and an agent.successor fact.
    let turn_a2_id = TurnTaskId::new();
    let run_a2_id = AgentRunId::new();
    let lin_a2_id = TaskLineageId::new();
    store
        .database
        .unit_of_work(|tx| {
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle fixture")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = turn_a2_id;
            context::insert_bundle(tx, stopped_a1.session_id, &bundle)?;
            let turn_a2 = TurnTask {
                turn_task_id: turn_a2_id,
                session_id: stopped_a1.session_id,
                workspace_id: stopped_a1.workspace_id,
                root_user_event_id: stopped_a1.root_user_event_id,
                lineage_id: lin_a2_id,
                lineage_resolution_required: false,
                agent_run_id: run_a2_id,
                mode: AgentTaskMode::Normal,
                state: TurnTaskState::Pending,
                revision: Revision::INITIAL,
                created_at: stopped_a1.updated_at,
                updated_at: stopped_a1.updated_at,
            };
            let run_a2 = AgentRun {
                agent_run_id: run_a2_id,
                turn_task_id: turn_a2_id,
                parent_agent_run_id: None,
                state: AgentRunState::PreparingContext,
                revision: Revision::INITIAL,
                next_model_ordinal: 1,
                prompt_bundle_snapshot_id: bundle.id,
                created_at: stopped_a1.updated_at,
                updated_at: stopped_a1.updated_at,
            };
            turns::insert(tx, &turn_a2, &run_a2)?;
            let old_a1 = lineage::load(tx, lin_a1)?;
            let mut lin_a2 = old_a1.clone();
            lin_a2.lineage_id = lin_a2_id;
            lin_a2.revision = Revision::INITIAL;
            lin_a2.state = TaskLineageState::Active;
            lin_a2.derived_from_lineage_id = Some(lin_a1);
            lin_a2.created_by_turn_task_id = turn_a2_id;
            lin_a2.last_active_turn_task_id = turn_a2_id;
            let raw = serde_json::to_string(&lin_a2).expect("lin_a2 json");
            tx.execute(
                "INSERT INTO events(event_id, owner, kind, version, payload, created_at) \
                 VALUES(?1, ?2, 'agent.lineage_state', 1, ?3, ?4)",
                rusqlite::params![
                    EventId::new().to_string(),
                    lin_a2_id.to_string(),
                    raw,
                    stopped_a1.updated_at.to_string(),
                ],
            )?;
            tx.execute(
                "INSERT INTO events(event_id, owner, kind, version, payload, created_at) \
                 VALUES(?1, ?2, 'agent.successor', 1, ?3, ?4)",
                rusqlite::params![
                    EventId::new().to_string(),
                    stopped_a1.turn_task_id.to_string(),
                    serde_json::to_string(&turn_a2_id).expect("succ json"),
                    stopped_a1.updated_at.to_string(),
                ],
            )?;
            Ok::<(), aura_persistence_core::PersistenceCoreError>(())
        })
        .expect("insert legacy leaked continuation");

    // Start an unrelated interrupted turn B (no successor), then start turn C.
    let turn_b = next_turn(&mut store, &stopped_a1, "Unresumed distinct task B");
    let lin_b = turn_b.lineage_id;
    let stopped_b = interrupt_turn(&mut store, &turn_b);
    let turn_c = next_turn(&mut store, &stopped_b, "Fresh task C");

    let db = store.database.connection();
    let open = session::load(db, f.turn.session_id).expect("state").open_lineages;
    assert_eq!(lineage::load(db, lin_a1).expect("lin_a1").state, TaskLineageState::Expired);
    assert!(!open.contains(&lin_a1), "leaked ancestor A1 must self-heal out of open_lineages");
    assert_eq!(
        lineage::load(db, lin_b).expect("lin_b").state,
        TaskLineageState::InterruptedResumable
    );
    assert!(open.contains(&lin_b), "unresumed task B must stay open");
    assert!(open.contains(&turn_c.lineage_id));
}

#[test]
fn cancelling_a_referencing_turn_never_auto_expires_cross_task_lineage() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let stopped1 = interrupt_turn(&mut store, &f.turn);
    let lin1 = stopped1.lineage_id;

    let turn2 = next_turn(&mut store, &stopped1, "New task referencing prior");
    let lin2 = turn2.lineage_id;
    store
        .database
        .unit_of_work(|tx| {
            let cur = lineage::load(tx, lin2)?;
            let ref_input = TaskLineageReconcileInput {
                current_user_event_id: turn2.root_user_event_id,
                active_lineage_id: Some(lin2),
                expected_lineage_revision: Some(cur.revision),
                decision: TaskLineageReconcileDecision::ReferencePrior { lineage_id: lin1 },
                relations: vec![],
                completion_policy_update: None,
                reason: "Reference prior background task".into(),
            };
            reconcile::apply(tx, turn2.turn_task_id, &ref_input, turn2.updated_at)
        })
        .expect("reference_prior");

    let cur2 = lineage::load(store.database.connection(), lin2).expect("cur2");
    assert_eq!(cur2.derived_from_lineage_id, Some(lin1));
    let cancel_msg = OriginalUserMessage::new(
        EventId::new(),
        turn2.session_id,
        "Cancel turn2".into(),
        UserMessageOrigin::Steer,
        turn2.updated_at,
    )
    .expect("steer");
    store
        .database
        .unit_of_work(|tx| {
            session::add_user_message(tx, &cancel_msg)?;
            let cancel_input = TaskLineageReconcileInput {
                current_user_event_id: cancel_msg.event_id,
                active_lineage_id: Some(lin2),
                expected_lineage_revision: Some(cur2.revision),
                decision: TaskLineageReconcileDecision::CancelExisting,
                relations: vec![TaskLineageRelationInput {
                    earlier_user_event_id: Some(turn2.root_user_event_id),
                    later_user_event_id: cancel_msg.event_id,
                    kind: TaskLineageRelationKind::CancelsTask,
                    earlier_excerpt: None,
                    later_excerpt: Some(UserMessageExcerptSelector {
                        exact_text: "Cancel turn2".into(),
                        occurrence: 0,
                    }),
                }],
                completion_policy_update: None,
                reason: "Cancel only turn2".into(),
            };
            reconcile::apply(tx, turn2.turn_task_id, &cancel_input, turn2.updated_at)
        })
        .expect("cancel turn2");

    let db = store.database.connection();
    assert_eq!(
        lineage::load(db, lin1).expect("lin1").state,
        TaskLineageState::InterruptedResumable,
        "cross-task reference_prior target must never be auto-expired"
    );
    assert_eq!(session::load(db, f.turn.session_id).expect("state").open_lineages, vec![lin1]);
}

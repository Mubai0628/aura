use crate::support;
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_persistence_v2::{
    V2Store,
    agent::{lifecycle, lineage, session, task_brief, turns},
    context,
};

fn next_turn(store: &mut V2Store, old: &TurnTask, text: &str, _cancel_old: bool) -> TurnTask {
    store
        .database
        .unit_of_work(|tx| {
            let old = turns::load(tx, old.turn_task_id)?;
            let previous = session::load(tx, old.session_id)?;
            if !old.state.terminal() {
                let mut closed = old.clone();
                closed
                    .transition(old.revision, TurnTaskState::Cancelled, old.updated_at)
                    .expect("transition");
                turns::save(tx, &old, &closed)?;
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
        .expect("next turn")
}

fn finish_turn(store: &mut V2Store, turn: &TurnTask, _cancelled: bool) {
    store
        .database
        .unit_of_work(|tx| {
            let loaded = turns::load(tx, turn.turn_task_id)?;
            if !loaded.state.terminal() {
                let mut closed = loaded.clone();
                closed
                    .transition(loaded.revision, TurnTaskState::Cancelled, loaded.updated_at)
                    .expect("term");
                turns::save(tx, &loaded, &closed)?;
            }
            let prev = session::load(tx, turn.session_id)?;
            if prev.active_turn.is_some() || prev.active_lineage.is_some() {
                let mut idle = prev.clone();
                idle.active_turn = None;
                idle.active_lineage = None;
                idle.revision = Revision::new(prev.revision.value() + 1);
                session::save(tx, &prev, &idle, turn.updated_at)?;
            }
            Ok::<(), aura_persistence_core::PersistenceCoreError>(())
        })
        .expect("finish turn");
}

#[test]
fn task_brief_keeps_linked_sources_append_only_and_guards_open_milestones() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let session_id = f.turn.session_id;
    let now = f.turn.updated_at;

    // Create brief on turn 1 with two milestones.
    let created = store
        .database
        .unit_of_work(|tx| {
            task_brief::upsert_from_tool(
                tx,
                session_id,
                &f.turn,
                TaskBriefUpsertInput {
                    expected_revision: None,
                    title: "EP19".into(),
                    goal: "Ship EP19".into(),
                    constraints: vec!["No regressions".into()],
                    milestones: vec![
                        TaskBriefMilestone {
                            id: "m1".into(),
                            title: "Phase 1".into(),
                            status: TaskBriefMilestoneStatus::Completed,
                            note: None,
                        },
                        TaskBriefMilestone {
                            id: "m2".into(),
                            title: "Obsolete step".into(),
                            status: TaskBriefMilestoneStatus::Pending,
                            note: None,
                        },
                    ],
                    decisions_and_handoff: vec!["Audio locked".into()],
                    link_user_event_ids: vec![],
                },
                now,
            )
        })
        .expect("create brief");
    assert_eq!(created.revision, Revision::INITIAL);
    assert_eq!(created.linked_user_event_ids, vec![f.turn.root_user_event_id]);

    // Turn 2 updates brief without passing turn 1's event ID -> Core preserves turn 1's ID.
    let t2 = next_turn(&mut store, &f.turn, "Follow-up tweak", true);
    let updated = store
        .database
        .unit_of_work(|tx| {
            task_brief::upsert_from_tool(
                tx,
                session_id,
                &t2,
                TaskBriefUpsertInput {
                    expected_revision: Some(created.revision),
                    title: "EP19".into(),
                    goal: "Ship EP19 with tweak".into(),
                    constraints: vec!["No regressions".into()],
                    milestones: created.milestones.clone(),
                    decisions_and_handoff: vec!["Audio locked".into()],
                    link_user_event_ids: vec![],
                },
                t2.updated_at,
            )
        })
        .expect("update brief");
    assert_eq!(updated.brief_id, created.brief_id);
    assert_eq!(updated.revision.value(), 2);
    assert_eq!(
        updated.linked_user_event_ids,
        vec![f.turn.root_user_event_id, t2.root_user_event_id]
    );

    // Attempting to close completed with m2 still pending fails.
    let err = store
        .database
        .unit_of_work(|tx| {
            task_brief::close_from_tool(
                tx,
                session_id,
                &t2,
                TaskBriefCloseInput {
                    expected_revision: updated.revision,
                    reason: TaskBriefCloseReason::Completed,
                    note: None,
                    authority_event_id: None,
                    milestone_dispositions: vec![],
                    expire_linked_lineages: true,
                },
                t2.updated_at,
            )
        })
        .expect_err("must reject open milestone");
    assert!(err.to_string().contains("open_milestones_remaining"), "{err}");

    // Closing with cancelled without authority_event_id fails.
    let err_auth = store
        .database
        .unit_of_work(|tx| {
            task_brief::close_from_tool(
                tx,
                session_id,
                &t2,
                TaskBriefCloseInput {
                    expected_revision: updated.revision,
                    reason: TaskBriefCloseReason::Cancelled,
                    note: None,
                    authority_event_id: None,
                    milestone_dispositions: vec![],
                    expire_linked_lineages: true,
                },
                t2.updated_at,
            )
        })
        .expect_err("must require authority_event_id");
    assert!(err_auth.to_string().contains("authority_required"), "{err_auth}");

    // Add an unrelated interrupted background lineage so we verify targeted expiry.
    let unrelated = next_turn(&mut store, &t2, "Unrelated draft", true);
    let t3 = next_turn(&mut store, &unrelated, "Close EP19", false);
    let closed = store
        .database
        .unit_of_work(|tx| {
            task_brief::close_from_tool(
                tx,
                session_id,
                &t3,
                TaskBriefCloseInput {
                    expected_revision: updated.revision,
                    reason: TaskBriefCloseReason::Completed,
                    note: Some("Done".into()),
                    authority_event_id: None,
                    milestone_dispositions: vec![TaskBriefMilestoneDisposition {
                        milestone_id: "m2".into(),
                        status: TaskBriefMilestoneStatus::Obsolete,
                        reason: "Replaced by later revision".into(),
                    }],
                    expire_linked_lineages: true,
                },
                t3.updated_at,
            )
        })
        .expect("close with disposition");
    assert_eq!(closed.archived.status, TaskBriefStatus::Archived);
    assert!(closed.expired_lineage_ids.contains(&f.turn.lineage_id));
    assert!(closed.expired_lineage_ids.contains(&t2.lineage_id));
    assert!(!closed.expired_lineage_ids.contains(&unrelated.lineage_id));

    let unrelated_lin =
        lineage::load(store.database.connection(), unrelated.lineage_id).expect("unrelated");
    assert_eq!(unrelated_lin.state, TaskLineageState::InterruptedResumable);

    let (active_after, archived_after) =
        task_brief::load_all(store.database.connection(), session_id).expect("load_all");
    assert!(active_after.is_none());
    assert_eq!(archived_after.len(), 1);
    assert_eq!(archived_after[0].milestones[1].status, TaskBriefMilestoneStatus::Obsolete);
}

#[test]
fn task_brief_boundary_and_reopen_switch_losslessly_and_require_idle_for_user() {
    let dir = tempfile::tempdir().expect("dir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let f = support::Fixture::new(&mut store, AgentTaskMode::Normal);
    let session_id = f.turn.session_id;

    let brief_a = store
        .database
        .unit_of_work(|tx| {
            task_brief::upsert_from_tool(
                tx,
                session_id,
                &f.turn,
                TaskBriefUpsertInput {
                    expected_revision: None,
                    title: "Task A".into(),
                    goal: "Goal A".into(),
                    constraints: vec![],
                    milestones: vec![],
                    decisions_and_handoff: vec![],
                    link_user_event_ids: vec![],
                },
                f.turn.updated_at,
            )
        })
        .expect("brief A");

    // User boundary refused while turn is still active.
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                task_brief::user_start_new_boundary(
                    tx,
                    session_id,
                    AgentTaskBriefBoundaryRequest {
                        session_id,
                        note: Some("wait".into()),
                        expire_linked_lineages: true,
                        expire_unrelated_lineage_ids: vec![],
                    },
                    f.turn.updated_at,
                )
            })
            .is_err()
    );

    finish_turn(&mut store, &f.turn, false);
    let view_after_boundary = store
        .database
        .unit_of_work(|tx| {
            task_brief::user_start_new_boundary(
                tx,
                session_id,
                AgentTaskBriefBoundaryRequest {
                    session_id,
                    note: Some("Start fresh".into()),
                    expire_linked_lineages: true,
                    expire_unrelated_lineage_ids: vec![],
                },
                f.turn.updated_at,
            )
        })
        .expect("boundary");
    assert!(view_after_boundary.active.is_none());
    assert_eq!(view_after_boundary.archived.len(), 1);
    assert_eq!(
        view_after_boundary.archived[0].archive_reason,
        Some(TaskBriefArchiveReason::UserBoundary)
    );

    // Create Task B, then model reopens Task A -> Task B is losslessly archived!
    let t2 = next_turn(&mut store, &f.turn, "Start Task B", false);
    let brief_b = store
        .database
        .unit_of_work(|tx| {
            task_brief::upsert_from_tool(
                tx,
                session_id,
                &t2,
                TaskBriefUpsertInput {
                    expected_revision: None,
                    title: "Task B".into(),
                    goal: "Goal B".into(),
                    constraints: vec![],
                    milestones: vec![],
                    decisions_and_handoff: vec![],
                    link_user_event_ids: vec![],
                },
                t2.updated_at,
            )
        })
        .expect("brief B");

    let switched = store
        .database
        .unit_of_work(|tx| {
            task_brief::reopen_from_tool(
                tx,
                session_id,
                &t2,
                TaskBriefReopenInput {
                    brief_id: brief_a.brief_id,
                    note: Some("Back to A".into()),
                    link_current_turn: true,
                },
                t2.updated_at,
            )
        })
        .expect("reopen A");
    assert_eq!(switched.reopened.brief_id, brief_a.brief_id);
    assert_eq!(switched.reopened.status, TaskBriefStatus::Active);
    assert!(switched.reopened.linked_user_event_ids.contains(&f.turn.root_user_event_id));
    assert_eq!(switched.paused_active.expect("paused B").brief_id, brief_b.brief_id);

    // Finish turn and user reopens Task B.
    finish_turn(&mut store, &t2, false);
    let user_switched = store
        .database
        .unit_of_work(|tx| {
            task_brief::user_reopen(
                tx,
                session_id,
                AgentTaskBriefReopenRequest { session_id, brief_id: brief_b.brief_id, note: None },
                t2.updated_at,
            )
        })
        .expect("user reopen B");
    assert_eq!(user_switched.active.expect("active B").brief_id, brief_b.brief_id);
    assert_eq!(user_switched.archived.len(), 1);
    assert_eq!(user_switched.archived[0].brief_id, brief_a.brief_id);
    assert_eq!(
        task_brief::boundaries(store.database.connection(), session_id).expect("boundaries").len(),
        3
    );
}

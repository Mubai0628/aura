use super::*;
use crate::V2Store;
use aura_domain_common::{EventId, PromptBundleSnapshotId, SessionId, TurnTaskId};

fn setup_store_and_turn() -> (tempfile::TempDir, V2Store, TurnTask, UtcTimestamp) {
    let dir = tempfile::tempdir().expect("tempdir");
    let mut store = V2Store::create(&dir.path().join("v2")).expect("store");
    let at: UtcTimestamp = "2026-12-29T00:00:00Z".parse().expect("ts");
    let session = SessionId::new();
    let wid = WorkspaceId::new();
    let turn = store
        .database
        .unit_of_work(|tx| -> StoreResult<TurnTask> {
            crate::workspace::insert(
                tx,
                &aura_workspace_domain::WorkspaceSummary {
                    workspace_id: wid,
                    display_name: "TodoTest".into(),
                    selected_root: "C:/synthetic".into(),
                    canonical_root: "C:/synthetic".into(),
                    root_identity: None,
                    state: aura_workspace_domain::WorkspaceState::Offline,
                    revision: Revision::INITIAL,
                    catalog_freshness: aura_workspace_domain::CatalogFreshness::Unavailable,
                    authorization_epoch: Revision::INITIAL,
                },
            )?;
            crate::workspace::insert_session(
                tx,
                &crate::workspace::SessionMetadata {
                    id: session,
                    workspace_id: wid,
                    title: "TodoTest".into(),
                    created_at: at,
                    updated_at: at,
                },
            )?;
            let mut bundle = aura_context_fixtures::p06_prepared_context_fixture()
                .expect("bundle")
                .prompt_bundle_snapshot;
            bundle.id = PromptBundleSnapshotId::new();
            bundle.turn_task_id = TurnTaskId::new();
            crate::context::insert_bundle(tx, session, &bundle)?;
            let user = OriginalUserMessage::new(
                EventId::new(),
                session,
                "Multi-step task".into(),
                UserMessageOrigin::UserInput,
                at,
            )
            .expect("user");
            crate::agent::lifecycle::start(tx, &user, AgentTaskMode::Normal, None, bundle.id)
        })
        .expect("turn");
    (dir, store, turn, at)
}

#[test]
fn resolve_todo_patches_accepts_single_and_batch_and_rejects_invalid_shapes() {
    let a = TodoItemId::new();
    let b = TodoItemId::new();

    let single = resolve_todo_patches(TodoUpdateInput {
        expected_revision: Revision::INITIAL,
        item_id: Some(a),
        title: None,
        status: Some(TodoStatus::InProgress),
        updates: None,
    })
    .expect("single");
    assert_eq!(single.len(), 1);
    assert_eq!(single[0].item_id, a);

    let batch = resolve_todo_patches(TodoUpdateInput {
        expected_revision: Revision::INITIAL,
        item_id: None,
        title: None,
        status: None,
        updates: Some(vec![
            TodoItemPatch { item_id: a, title: None, status: TodoStatus::Completed },
            TodoItemPatch {
                item_id: b,
                title: Some("Step 2".into()),
                status: TodoStatus::InProgress,
            },
        ]),
    })
    .expect("batch");
    assert_eq!(batch.len(), 2);

    // Mixed single + batch rejected.
    assert!(
        resolve_todo_patches(TodoUpdateInput {
            expected_revision: Revision::INITIAL,
            item_id: Some(a),
            title: None,
            status: Some(TodoStatus::Completed),
            updates: Some(vec![TodoItemPatch {
                item_id: b,
                title: None,
                status: TodoStatus::InProgress,
            }]),
        })
        .is_err()
    );
    // Empty updates rejected.
    assert!(
        resolve_todo_patches(TodoUpdateInput {
            expected_revision: Revision::INITIAL,
            item_id: None,
            title: None,
            status: None,
            updates: Some(vec![]),
        })
        .is_err()
    );
    // Duplicate item_id rejected.
    assert!(
        resolve_todo_patches(TodoUpdateInput {
            expected_revision: Revision::INITIAL,
            item_id: None,
            title: None,
            status: None,
            updates: Some(vec![
                TodoItemPatch { item_id: a, title: None, status: TodoStatus::Completed },
                TodoItemPatch { item_id: a, title: None, status: TodoStatus::InProgress },
            ]),
        })
        .is_err()
    );
    // Missing single item_id/status rejected.
    assert!(
        resolve_todo_patches(TodoUpdateInput {
            expected_revision: Revision::INITIAL,
            item_id: Some(a),
            title: None,
            status: None,
            updates: None,
        })
        .is_err()
    );
}

#[test]
fn apply_todo_mutation_handles_atomic_transition_and_sync_note() {
    let (_dir, mut store, turn, at) = setup_store_and_turn();
    let registry = ToolRegistrySnapshotV1::new(
        ToolRegistrySnapshotId::new(),
        Revision::INITIAL,
        ToolRegistryScopeV1::Workspace { workspace_id: turn.workspace_id },
        None,
        None,
        aura_domain_common::jcs::CanonicalHashV1::sha256(b"elig"),
        vec![],
        vec![],
        vec![],
        at,
    )
    .expect("registry");
    store
        .database
        .unit_of_work(|tx| crate::tool::insert_registry(tx, &registry))
        .expect("insert registry");
    let batch = ToolBatchRequestV1::new(
        ToolBatchId::new(),
        CoreInvocationIdentityV1 {
            command_invocation_id: CommandInvocationId::new(),
            session_id: turn.session_id,
            turn_task_id: turn.turn_task_id,
            agent_run_id: turn.agent_run_id,
            model_step_id: ModelStepId::new(),
        },
        Revision::INITIAL,
        aura_domain_common::jcs::CanonicalHashV1::sha256(b"cp"),
        registry.snapshot_ref.clone(),
        vec![NormalizedToolCallV1 {
            tool_call_id: ToolCallId::new(),
            ordinal: 0,
            definition_ref: None,
            input: NormalizedToolCallInputStateV1::Ready {
                purpose: ToolPurposeTextV1::new("todo").expect("purpose"),
                arguments: json!({}),
                arguments_hash: aura_domain_common::jcs::CanonicalHashV1::sha256(b"{}"),
            },
            provider_arguments_envelope_hash: aura_domain_common::jcs::CanonicalHashV1::sha256(
                b"{}",
            ),
        }],
    )
    .expect("batch");

    let replaced = store
        .database
        .unit_of_work(|tx| {
            dispatch(
                tx,
                &batch,
                ToolCallId::new(),
                "todo.replace",
                &json!({
                    "expected_revision": "1",
                    "items": [
                        { "title": "Step 1", "status": "pending" },
                        { "title": "Step 2", "status": "pending" }
                    ]
                }),
                at,
            )
        })
        .expect("replace");
    let replaced: TodoMutationResult = serde_json::from_value(replaced).expect("decode replaced");
    assert_eq!(replaced.revision, Revision::new(2));
    assert!(
        replaced.sync_note.is_some(),
        "all pending with zero in_progress should emit sync_note"
    );

    let id1 = replaced.items[0].id;
    let id2 = replaced.items[1].id;

    // Atomic batch: mark step 1 completed and step 2 in_progress in one call.
    let updated = store
        .database
        .unit_of_work(|tx| {
            dispatch(
                tx,
                &batch,
                ToolCallId::new(),
                "todo.update",
                &json!({
                    "expected_revision": "2",
                    "updates": [
                        { "item_id": id1, "status": "completed" },
                        { "item_id": id2, "status": "in_progress" }
                    ]
                }),
                at,
            )
        })
        .expect("atomic update");
    let updated: TodoMutationResult = serde_json::from_value(updated).expect("decode updated");
    assert_eq!(updated.revision, Revision::new(3));
    assert_eq!(updated.items[0].status, TodoStatus::Completed);
    assert_eq!(updated.items[1].status, TodoStatus::InProgress);
    assert!(updated.sync_note.is_none(), "active in_progress clears sync_note");

    // Completing the last item also clears sync_note.
    let finished = store
        .database
        .unit_of_work(|tx| {
            dispatch(
                tx,
                &batch,
                ToolCallId::new(),
                "todo.update",
                &json!({
                    "expected_revision": "3",
                    "item_id": id2,
                    "status": "completed"
                }),
                at,
            )
        })
        .expect("finish");
    let finished: TodoMutationResult = serde_json::from_value(finished).expect("decode finished");
    assert_eq!(finished.revision, Revision::new(4));
    assert!(finished.sync_note.is_none());

    // Stale expected_revision fails with the dedicated code for conflict classification.
    let stale_err = store
        .database
        .unit_of_work(|tx| {
            dispatch(
                tx,
                &batch,
                ToolCallId::new(),
                "todo.update",
                &json!({
                    "expected_revision": "3",
                    "item_id": id2,
                    "status": "completed"
                }),
                at,
            )
        })
        .expect_err("stale revision");
    assert_eq!(stale_err.to_string(), Error::Invalid(TODO_EXPECTED_REVISION_STALE).to_string());

    // Blank title is rejected.
    assert!(
        store
            .database
            .unit_of_work(|tx| {
                dispatch(
                    tx,
                    &batch,
                    ToolCallId::new(),
                    "todo.update",
                    &json!({
                        "expected_revision": "4",
                        "item_id": id2,
                        "title": "   ",
                        "status": "completed"
                    }),
                    at,
                )
            })
            .is_err()
    );
}

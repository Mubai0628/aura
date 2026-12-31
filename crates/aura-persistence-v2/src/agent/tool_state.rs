//! Task-local Built-in effects. Input is reloaded from the exact admitted call;
//! the Core handler cannot substitute new arguments or a foreign task identity.
use super::{checkpoint, facts, lineage, session, turns, work};
use aura_agent_domain::*;
use aura_domain_common::*;
use aura_execution_contract::*;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult};
use aura_tool_contract::*;
use rusqlite::{Connection, Transaction};
use serde::{Serialize, de::DeserializeOwned};
use serde_json::{Value, json};

mod refusal;

fn input<T: DeserializeOwned>(value: &Value) -> StoreResult<T> {
    serde_json::from_value(value.clone()).map_err(Into::into)
}
fn value<T: Serialize>(value: T) -> StoreResult<Value> {
    serde_json::to_value(value).map_err(Into::into)
}
fn next(revision: Revision) -> StoreResult<Revision> {
    Ok(Revision::new(revision.value().checked_add(1).ok_or(Error::Conflict)?))
}

pub fn inspect(db: &Connection, batch: &ToolBatchRequestV1) -> StoreResult<Value> {
    let id = &batch.invocation_identity;
    let turn = turns::load(db, id.turn_task_id)?;
    let current = session::load(db, id.session_id)?;
    let lineages = current
        .open_lineages
        .iter()
        .map(|id| lineage::load(db, *id))
        .collect::<StoreResult<Vec<_>>>()?;
    let goal = if turn.mode == AgentTaskMode::Goal {
        Some(work::goal(db, id.turn_task_id)?)
    } else {
        None
    };
    let registry =
        crate::tool::registry(db, batch.registry_snapshot_ref.tool_registry_snapshot_id)?
            .ok_or(Error::Conflict)?;
    Ok(
        json!({"turn":turn,"session":current,"lineages":lineages,"todo":work::todo(db,id.turn_task_id)?,"task_brief":super::task_brief::load_prompt_view(db,id.session_id)?,"goal":goal,"query":work::query(db,id.turn_task_id)?,"tool_exposure":crate::tool::exposure::load(db,&registry.scope)?,"skills":super::skills::loaded(db,id.agent_run_id)?}),
    )
}
pub fn execute(
    tx: &Transaction<'_>,
    request: &DispatchRequest,
    batch: &ToolBatchRequestV1,
    call_id: ToolCallId,
    at: UtcTimestamp,
) -> StoreResult<()> {
    execute_with(tx, request, batch, call_id, at, |tx, name, arguments| {
        dispatch(tx, batch, call_id, name, arguments, at)
    })
}
pub fn execute_with(
    tx: &Transaction<'_>,
    request: &DispatchRequest,
    batch: &ToolBatchRequestV1,
    call_id: ToolCallId,
    at: UtcTimestamp,
    handler: impl FnOnce(&Transaction<'_>, &str, &Value) -> StoreResult<Value>,
) -> StoreResult<()> {
    checkpoint::verify_live_call(tx, batch, call_id)?;
    let call = crate::tool::execution::call(tx, call_id)?;
    let NormalizedToolCallInputStateV1::Ready { arguments, .. } = &call.call.input else {
        return Err(Error::Conflict);
    };
    let before = request.plan.prepared.preparation["domain"].clone();
    if before != inspect(tx, batch)?
        || request.operation.content.action != *arguments
        || crate::execution::cancellation_requested(tx, &request.binding.attempt)?
    {
        return Err(Error::Conflict);
    }
    // Some domain actions validate several sources before applying changes.
    // Any failure discards all intermediate effects but publishes a real error.
    tx.execute_batch("SAVEPOINT agent_task_effect")?;
    let output = handler(tx, &request.operation.content.action_kind, arguments);
    match &output {
        Ok(_) => tx.execute_batch("RELEASE agent_task_effect")?,
        Err(_) => tx.execute_batch("ROLLBACK TO agent_task_effect; RELEASE agent_task_effect")?,
    }
    let after = inspect(tx, batch)?;
    let turn = turns::load(tx, batch.invocation_identity.turn_task_id)?;
    let tool = request.operation.content.action_kind.as_str();
    let operation_rejection = match output.as_ref().err() {
        Some(Error::Invalid(message)) => {
            let detail = if *message == crate::execution::shell::NOT_A_SHELL_CALL {
                crate::execution::shell::wrong_id_hint(tx, batch.invocation_identity.session_id)?
            } else if *message == "task_brief.open_milestones_remaining" {
                super::task_brief::open_milestones_detail(tx, batch.invocation_identity.session_id)
            } else if *message == TODO_EXPECTED_REVISION_STALE {
                let current = work::todo(tx, batch.invocation_identity.turn_task_id)?;
                if current.revision == Revision::INITIAL && current.items.is_empty() {
                    "This turn's to-do is new and empty at revision \"1\" (each new user message \
                     starts a new to-do). Retry with expected_revision \"1\""
                        .to_owned()
                } else {
                    format!(
                        "Current to-do revision for this turn is \"{}\". Retry with \
                         expected_revision \"{}\" (or call todo.get to inspect items)",
                        current.revision, current.revision
                    )
                }
            } else {
                String::new()
            };
            refusal::classify_invalid(message, &detail)
        }
        Some(Error::Conflict) => Some((refusal::conflict(tool), None)),
        Some(Error::Json(error)) => refusal::arguments(tool, error).map(|error| (error, None)),
        _ => None,
    };
    if let Some((_, Some(failure))) = &operation_rejection {
        super::guard::record_failure(tx, turn.turn_task_id, failure, at)?;
    }
    if output.is_ok() && request.operation.content.action_kind == "task_lineage.reconcile" {
        clear_satisfied_lineage(tx, turn.turn_task_id, arguments, at)?;
    }
    let operation_rejection = operation_rejection.map(|(error, _)| error);
    let delivered_reply = tool == SESSION_REPLY && output.is_ok();
    let evidence = BrokerEvidence {
        action_kind: request.operation.content.action_kind.clone(),
        request_fingerprint: request.operation.fingerprint.0.clone(),
        side_effect: if delivered_reply || before != after {
            SideEffectStateV1::FullyApplied
        } else {
            SideEffectStateV1::NoEffect
        },
        before,
        after,
        domain_journal: json!({"schema":"agent-task-effect-v1","output":output.as_ref().ok(),"error":output.as_ref().err().map(ToString::to_string),"operation_rejection":operation_rejection}),
    };
    crate::execution::broker_result::record(tx, request, &evidence, output.is_ok(), at)?;
    Ok(())
}
fn dispatch(
    tx: &Transaction<'_>,
    batch: &ToolBatchRequestV1,
    call_id: ToolCallId,
    name: &str,
    arguments: &Value,
    at: UtcTimestamp,
) -> StoreResult<Value> {
    if let Some(refusal) = disposition_blocks(tx, batch, name)? {
        return Err(Error::Invalid(refusal));
    }
    let id = &batch.invocation_identity;
    let turn = turns::load(tx, id.turn_task_id)?;
    match name {
        "shell.query" => value(crate::execution::shell_result::model_page(
            tx,
            id.session_id,
            &input(arguments)?,
        )?),
        "context.read_events" => value(crate::context::read::events(
            tx,
            id.session_id,
            id.agent_run_id,
            &input(arguments)?,
            at,
        )?),
        "context.read_tool_result" => value(crate::context::read::tool_result(
            tx,
            id.session_id,
            id.agent_run_id,
            &input(arguments)?,
            at,
        )?),
        "context.read_compaction" => value(crate::context::read::compaction(
            tx,
            id.session_id,
            id.agent_run_id,
            &input(arguments)?,
        )?),
        "history.list_turns" | "history.search" | "history.read" => {
            super::rounds::dispatch(tx, id.session_id, name, arguments)
        }
        "todo.get" => {
            let _: EmptyToolInput = input(arguments)?;
            value(work::todo(tx, id.turn_task_id)?)
        }
        "todo.replace" => {
            let i: TodoReplaceInput = input(arguments)?;
            let old = work::todo(tx, id.turn_task_id)?;
            if old.revision != i.expected_revision {
                return Err(stale_todo(&old));
            }
            let state = TodoState {
                turn_task_id: old.turn_task_id,
                revision: next(old.revision)?,
                items: i
                    .items
                    .into_iter()
                    .map(|i| TodoItem { id: TodoItemId::new(), title: i.title, status: i.status })
                    .collect(),
            };
            work::save_todo(tx, &old, &state, at)?;
            value(TodoMutationResult::from_state(state))
        }
        "todo.update" => {
            let i: TodoUpdateInput = input(arguments)?;
            let old = work::todo(tx, id.turn_task_id)?;
            if old.revision != i.expected_revision {
                return Err(stale_todo(&old));
            }
            let patches = resolve_todo_patches(i)?;
            let mut state = old.clone();
            for patch in patches {
                let item = state.items.iter_mut().find(|v| v.id == patch.item_id).ok_or(
                    Error::Invalid(
                        "todo.item_id: this turn's to-do has no item with this id; read the to-do \
                         with todo.get for its items and their ids",
                    ),
                )?;
                if let Some(title) = patch.title {
                    if title.trim().is_empty() {
                        return Err(Error::Invalid("todo.title: title must not be blank"));
                    }
                    item.title = title;
                }
                item.status = patch.status;
            }
            state.revision = next(old.revision)?;
            work::save_todo(tx, &old, &state, at)?;
            value(TodoMutationResult::from_state(state))
        }
        "goal.get" => {
            let _: EmptyToolInput = input(arguments)?;
            value(work::goal(tx, id.turn_task_id)?)
        }
        "goal.check" => {
            let i: GoalCheckInput = input(arguments)?;
            let old = work::goal(tx, id.turn_task_id)?;
            if old.revision != i.expected_goal_revision {
                return Err(Error::Invalid(
                    "goal.expected_goal_revision: it is not the goal's current revision; read the \
                     goal with goal.get and send the revision it shows",
                ));
            }
            if i.assessment.trim().is_empty() {
                return Err(Error::Invalid(
                    "goal.assessment: it is blank; say in a few words how the work stands against \
                     the goal",
                ));
            }
            super::evidence::verify(tx, &i.evidence_refs, &id.agent_run_id.to_string())?;
            let mut state = old.clone();
            state.revision = next(old.revision)?;
            state.latest_check_model_step = Some(id.model_step_id);
            work::save_goal(tx, &old, &state, at)?;
            facts::append(
                tx,
                EventId::new(),
                &id.turn_task_id.to_string(),
                "agent.goal_check",
                &i,
                at,
            )?;
            value(state)
        }
        SESSION_REPLY => value(super::interim_reply::send(tx, id, call_id, input(arguments)?, at)?),
        "query.user_question" => {
            let i: QueryUserQuestionInput = input(arguments)?;
            let old = work::query(tx, id.turn_task_id)?;
            if old.as_ref().is_some_and(|q| q.state == UserQueryState::Pending) {
                return Err(Error::Invalid("query.user_question.pending"));
            }
            let query = UserQuery {
                query_id: UserQueryId::new(),
                turn_task_id: id.turn_task_id,
                agent_run_id: id.agent_run_id,
                tool_call_id: call_id,
                revision: Revision::INITIAL,
                input: i,
                state: UserQueryState::Pending,
                created_at: at,
            };
            work::save_query(tx, old.as_ref(), &query, at)?;
            value(query)
        }
        "task_lineage.list_open" => {
            let _: EmptyToolInput = input(arguments)?;
            let state = session::load(tx, id.session_id)?;
            let mut lineages = vec![];
            for id in &state.open_lineages {
                let l = lineage::load(tx, *id)?;
                let root = l
                    .sources
                    .iter()
                    .find(|s| s.user_event_id == l.root_user_event_id)
                    .ok_or(Error::Conflict)?;
                lineages.push(OpenTaskLineageSummary {
                    lineage_id: *id,
                    state: l.state,
                    root_user_event_id: l.root_user_event_id,
                    root_preview: root.immutable_preview.clone(),
                    source_count: l.sources.len().try_into().map_err(|_| Error::Conflict)?,
                    revision: l.revision,
                    last_active_at: l.updated_at,
                });
            }
            value(TaskLineageListOpenResult { active_lineage_id: state.active_lineage, lineages })
        }
        "task_lineage.read_sources" => {
            let i: TaskLineageReadSourcesInput = input(arguments)?;
            let not_open = Error::Invalid(
                "task_lineage.read_sources.lineage_id: no lineage open in this session has this \
                 id; take ids from task_lineage.list_open",
            );
            let sources = "task_lineage.read_sources.source_event_ids: each id must be one of \
                           this lineage's sources, sent once; take them from the lineage's user \
                           messages";
            if !session::load(tx, id.session_id)?.open_lineages.contains(&i.lineage_id) {
                return Err(not_open);
            }
            let l = lineage::load(tx, i.lineage_id)?;
            if l.session_id != id.session_id {
                return Err(not_open);
            }
            if l.revision != i.expected_lineage_revision {
                return Err(Error::Invalid(
                    "task_lineage.read_sources.expected_lineage_revision: it is not the lineage's \
                     current revision; reload task_lineage.list_open and send the revision it \
                     shows",
                ));
            }
            let messages = i
                .source_event_ids
                .iter()
                .map(|e| match session::user_message(tx, id.session_id, *e) {
                    Err(Error::Sqlite(rusqlite::Error::QueryReturnedNoRows)) => {
                        Err(Error::Invalid(sources))
                    }
                    found => found,
                })
                .collect::<StoreResult<Vec<_>>>()?;
            let receipt = l
                .source_read_receipt(
                    &messages,
                    &turn,
                    id.model_step_id,
                    SourceReadReceiptId::new(),
                    at,
                )
                .map_err(|error| match error {
                    AgentError::SourceInvalid => Error::Invalid(sources),
                    _ => Error::Conflict,
                })?;
            lineage::save_receipt(tx, &receipt)?;
            value(TaskLineageReadSourcesResult {
                lineage_id: l.lineage_id,
                lineage_revision: l.revision,
                messages,
                source_read_receipt_id: receipt.receipt_id,
                completion_source_recheck_required: l.source_recheck_required(),
            })
        }
        "task_lineage.reconcile" => {
            let bound = bound_reconcile(tx, &turn, id.model_step_id, arguments)?;
            value(super::reconcile::apply(tx, turn.turn_task_id, &bound, at)?)
        }
        "mode.disposition" => {
            let input = input::<ModeDispositionInput>(arguments)?;
            value(super::mode::decide(tx, id.turn_task_id, &input, at)?)
        }
        TASK_BRIEF_UPSERT | TASK_BRIEF_CLOSE | TASK_BRIEF_HISTORY | TASK_BRIEF_REOPEN => {
            if turns::load_run(tx, id.agent_run_id)?.parent_agent_run_id.is_some() {
                return Err(Error::Invalid("task_brief.parent_only"));
            }
            match name {
                TASK_BRIEF_UPSERT => value(super::task_brief::upsert_from_tool(
                    tx,
                    id.session_id,
                    &turn,
                    input(arguments)?,
                    at,
                )?),
                TASK_BRIEF_CLOSE => value(super::task_brief::close_from_tool(
                    tx,
                    id.session_id,
                    &turn,
                    input(arguments)?,
                    at,
                )?),
                TASK_BRIEF_HISTORY => value(super::task_brief::history_from_tool(
                    tx,
                    id.session_id,
                    input(arguments)?,
                )?),
                TASK_BRIEF_REOPEN => value(super::task_brief::reopen_from_tool(
                    tx,
                    id.session_id,
                    &turn,
                    input(arguments)?,
                    at,
                )?),
                _ => unreachable!(),
            }
        }
        _ => Err(Error::Invalid("not a task-state handler")),
    }
}

fn resolve_todo_patches(i: TodoUpdateInput) -> StoreResult<Vec<TodoItemPatch>> {
    if let Some(patches) = i.updates {
        if i.item_id.is_some() || i.status.is_some() || i.title.is_some() {
            return Err(Error::Invalid(
                "todo.updates: pass either updates or item_id/status, not both",
            ));
        }
        if patches.is_empty() {
            return Err(Error::Invalid("todo.updates: provide at least one item update"));
        }
        let mut seen = std::collections::BTreeSet::new();
        for patch in &patches {
            if !seen.insert(patch.item_id) {
                return Err(Error::Invalid(
                    "todo.updates: duplicate item_id in the same update batch",
                ));
            }
        }
        Ok(patches)
    } else {
        let (Some(item_id), Some(status)) = (i.item_id, i.status) else {
            return Err(Error::Invalid(
                "todo.update: provide item_id and status, or a non-empty updates list",
            ));
        };
        Ok(vec![TodoItemPatch { item_id, title: i.title, status }])
    }
}

const TODO_EXPECTED_REVISION_STALE: &str = "todo.expected_revision";

/// A to-do change sent against another revision than the to-do's own.
fn stale_todo(_todo: &TodoState) -> Error {
    Error::Invalid(TODO_EXPECTED_REVISION_STALE)
}

/// Why a call may not run while the session's special mode waits for its decision: that decision
/// has to be the only call of its response, and no other call runs before it.
fn disposition_blocks(
    tx: &Transaction<'_>,
    batch: &ToolBatchRequestV1,
    name: &str,
) -> StoreResult<Option<&'static str>> {
    let registry =
        crate::tool::registry(tx, batch.registry_snapshot_ref.tool_registry_snapshot_id)?
            .ok_or(Error::Conflict)?;
    let mut names = Vec::new();
    for call in &batch.calls {
        if call.definition_ref.is_none() {
            continue;
        }
        let entry = registry
            .catalog_entries
            .iter()
            .find(|entry| {
                call.definition_ref.as_ref().is_some_and(|r| {
                    entry.tool_id == r.tool_id && entry.tool_version == r.tool_version
                })
            })
            .ok_or(Error::Conflict)?;
        names.push(entry.canonical_name.as_str().to_string());
    }
    if names.iter().any(|item| item == "mode.disposition") && batch.calls.len() != 1 {
        return Ok(Some("agent.mode_disposition_alone"));
    }
    let required = super::mode::load(tx, batch.invocation_identity.session_id)?
        .is_some_and(|episode| episode.disposition_required && episode.is_active_special());
    Ok((required && !matches!(name, "mode.disposition" | "query.user_question"))
        .then_some("agent.mode_disposition_required"))
}

fn clear_satisfied_lineage(
    tx: &Transaction<'_>,
    turn: TurnTaskId,
    arguments: &Value,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let Ok(tool) = serde_json::from_value::<TaskLineageReconcileToolInput>(arguments.clone())
    else {
        return Ok(());
    };
    let needles: &[&str] = match tool.decision {
        TaskLineageReconcileToolDecision::ExpirePrior { .. } => {
            &["expire_prior forbids relations", "expire_prior forbids completion_policy_update"]
        }
        TaskLineageReconcileToolDecision::CancelExisting => &[
            "cancel_existing requires a later excerpt",
            "cancel_existing requires a cancels_task excerpt",
        ],
        TaskLineageReconcileToolDecision::ReferencePrior { .. } => {
            &["reference_prior forbids completion_policy_update"]
        }
        _ => &[],
    };
    for needle in needles {
        super::guard::clear_matching(tx, turn, needle, at)?;
    }
    Ok(())
}

fn bound_reconcile(
    tx: &Transaction<'_>,
    turn: &TurnTask,
    step: ModelStepId,
    arguments: &Value,
) -> StoreResult<TaskLineageReconcileInput> {
    let tool: TaskLineageReconcileToolInput = input(arguments)?;
    let current = session::load(tx, turn.session_id)?;
    let execution = crate::model::step_snapshot(tx, step)?;
    let context =
        crate::context::snapshot(tx, execution.context_snapshot_id)?.ok_or(Error::Conflict)?;
    if context.session_id != turn.session_id
        || context.turn_task_id != turn.turn_task_id
        || context.agent_run_id != turn.agent_run_id
        || context.model_step_id != step
    {
        return Err(Error::Conflict);
    }
    let mut eligible = super::query::events(tx, turn.turn_task_id)?;
    eligible.extend(current.pending_user_event_ids.iter().copied());
    eligible.extend(
        super::inbox::consumed(tx, turn.turn_task_id)?
            .into_iter()
            .flat_map(|group| group.user_event_ids),
    );
    eligible.push(turn.root_user_event_id);
    let current_user_event_id = latest_reconcile_source(&context.conversation_items, &eligible)
        .ok_or(Error::Invalid("task_lineage.identity_mismatch"))?;
    let expected_lineage_revision = match &tool.decision {
        TaskLineageReconcileToolDecision::ExpirePrior { lineage_id } => {
            Some(lineage::load(tx, *lineage_id)?.revision)
        }
        _ => current
            .active_lineage
            .map(|id| lineage::load(tx, id).map(|l| l.revision))
            .transpose()?,
    };
    Ok(TaskLineageReconcileInput {
        current_user_event_id,
        active_lineage_id: current.active_lineage,
        expected_lineage_revision,
        decision: tool.decision.into(),
        relations: tool.relations,
        completion_policy_update: tool.completion_policy_update,
        reason: tool.reason,
    })
}

fn latest_reconcile_source(
    items: &[aura_model_domain::LogicalConversationItem],
    eligible: &[EventId],
) -> Option<EventId> {
    items.iter().rev().find_map(|item| match item {
        aura_model_domain::LogicalConversationItem::User { source_event_id, .. }
            if eligible.contains(source_event_id) =>
        {
            Some(*source_event_id)
        }
        _ => None,
    })
}

#[cfg(test)]
#[path = "tool_state_todo_tests.rs"]
mod todo_tests;

#[cfg(test)]
#[test]
fn reconcile_uses_the_last_eligible_user_input_seen_by_this_step() {
    use aura_model_domain::LogicalConversationItem;
    let (root, addition, arrived_later, other_turn) =
        (EventId::new(), EventId::new(), EventId::new(), EventId::new());
    let user = |source_event_id| LogicalConversationItem::User {
        source_event_id,
        content: "user".into(),
        content_hash: ContentHash::sha256(b"user"),
    };
    assert_eq!(
        latest_reconcile_source(
            &[user(root), user(addition), user(other_turn)],
            &[root, addition, arrived_later]
        ),
        Some(addition)
    );
    assert_eq!(latest_reconcile_source(&[user(other_turn)], &[root]), None);
}

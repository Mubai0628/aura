//! A file receipt is reclaimable only after the matching task (including its
//! successor chain) is known to have completed. An absent turn is not proof.
use super::*;

/// The polling projection omits the potentially large final report. It is
/// usable here only if the state and revision still match the canonical turn.
pub fn checkpoint_activity(
    db: &Connection,
    targets: &[(SessionId, TurnTaskId)],
) -> StoreResult<Vec<CheckpointActivity>> {
    let mut q=db.prepare("SELECT p.payload FROM turn_poll p JOIN turn_tasks t ON t.id=p.id AND p.revision=t.revision AND p.state=t.state WHERE t.id=?1 AND t.session_id=?2")?;
    let mut result = Vec::with_capacity(targets.len());
    for &(session, id) in targets {
        let mut current = id;
        let mut owner: Option<CheckpointActivity> = None;
        let mut seen = std::collections::BTreeSet::new();
        while seen.len() < 256 && seen.insert(current) {
            let data: Option<String> =
                q.query_row([current.to_string(), session.to_string()], |r| r.get(0)).optional()?;
            let Some(data) = data else { break };
            let value: TurnTask = record::decode(&data)?;
            if value.turn_task_id != current || value.session_id != session {
                break;
            }
            let state = owner.get_or_insert(CheckpointActivity {
                session,
                turn: id,
                root: value.root_user_event_id,
                workspace: value.workspace_id,
                completed: false,
            });
            if value.root_user_event_id != state.root || value.workspace_id != state.workspace {
                break;
            }
            if matches!(value.state, TurnTaskState::Completed { .. }) {
                state.completed = FileRestoreClaim::ensure_idle(session).is_ok();
                break;
            }
            if !value.state.terminal() {
                break;
            }
            let Some(next) =
                facts::latest::<TurnTaskId>(db, &current.to_string(), "agent.successor")?
            else {
                break;
            };
            if previous(db, next)? != Some(ResumePoint::from(&value)) {
                break;
            }
            current = next;
        }
        if let Some(row) = owner {
            result.push(row);
        }
    }
    Ok(result)
}

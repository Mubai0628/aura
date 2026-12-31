//! Persisted end-of-turn memory organization summaries for display in the turn footer.
use aura_domain_common::{EventId, RuntimeInstanceId, TurnTaskId, UtcTimestamp};
use aura_persistence_core::StoreResult;
use aura_projection_contract::{AgentTurnMemoryOrganizationState, AgentTurnMemoryOrganizationView};
use rusqlite::{Connection, Transaction};
use serde::{Deserialize, Serialize};

const EVENT_KIND: &str = "agent.memory_organization";

#[derive(Debug, Serialize, Deserialize)]
struct StoredRecord {
    runtime_instance_id: RuntimeInstanceId,
    view: AgentTurnMemoryOrganizationView,
}

#[derive(Debug, Deserialize)]
#[serde(untagged)]
enum StoredPayload {
    Versioned(StoredRecord),
    Legacy(AgentTurnMemoryOrganizationView),
}

pub fn record(
    tx: &Transaction<'_>,
    turn_task_id: TurnTaskId,
    runtime_instance_id: RuntimeInstanceId,
    view: &AgentTurnMemoryOrganizationView,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let payload = StoredRecord { runtime_instance_id, view: view.clone() };
    super::facts::append(tx, EventId::new(), &turn_task_id.to_string(), EVENT_KIND, &payload, at)
}

/// Reads the latest memory organization summary for a turn.
///
/// A record left in `Running` by another runtime instance (or when no current runtime is
/// supplied, such as carried branch views) is projected as `Interrupted` on read, avoiding
/// any startup full-table scan over `events`.
pub fn view(
    db: &Connection,
    turn_task_id: TurnTaskId,
    current_runtime: Option<RuntimeInstanceId>,
) -> StoreResult<Option<AgentTurnMemoryOrganizationView>> {
    let Some(payload) =
        super::facts::latest::<StoredPayload>(db, &turn_task_id.to_string(), EVENT_KIND)?
    else {
        return Ok(None);
    };
    let (stored_runtime, mut view) = match payload {
        StoredPayload::Versioned(record) => (Some(record.runtime_instance_id), record.view),
        StoredPayload::Legacy(view) => (None, view),
    };
    if view.state == AgentTurnMemoryOrganizationState::Running
        && (current_runtime.is_none() || stored_runtime != current_runtime)
    {
        view.state = AgentTurnMemoryOrganizationState::Interrupted;
        view.reason = Some("整理被停下：Aura 已重启；原任务结果不变。".to_owned());
    }
    Ok(Some(view))
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_persistence_core::{DatabaseConnection, schema};

    fn test_db() -> DatabaseConnection {
        let mut db = DatabaseConnection::in_memory().expect("in-memory db");
        schema::initialize(&mut db, &[]).expect("init schema");
        db
    }

    fn running_view(at: UtcTimestamp) -> AgentTurnMemoryOrganizationView {
        AgentTurnMemoryOrganizationView {
            state: AgentTurnMemoryOrganizationState::Running,
            created: 0,
            updated: 0,
            events: 0,
            ignored: 0,
            items: Vec::new(),
            reason: None,
            updated_at: at,
        }
    }

    #[test]
    fn running_record_projects_interrupted_across_runtime_restart() {
        let mut db = test_db();
        let turn = TurnTaskId::new();
        let runtime_a = RuntimeInstanceId::new();
        let runtime_b = RuntimeInstanceId::new();
        let at = UtcTimestamp::now();
        db.unit_of_work(|tx| record(tx, turn, runtime_a, &running_view(at), at)).expect("record");

        let same = view(db.connection(), turn, Some(runtime_a)).expect("read").expect("present");
        assert_eq!(same.state, AgentTurnMemoryOrganizationState::Running);

        let restarted =
            view(db.connection(), turn, Some(runtime_b)).expect("read").expect("present");
        assert_eq!(restarted.state, AgentTurnMemoryOrganizationState::Interrupted);
        assert!(restarted.reason.is_some());

        let carried = view(db.connection(), turn, None).expect("read").expect("present");
        assert_eq!(carried.state, AgentTurnMemoryOrganizationState::Interrupted);

        let mut completed = running_view(at);
        completed.state = AgentTurnMemoryOrganizationState::Completed;
        completed.created = 2;
        db.unit_of_work(|tx| record(tx, turn, runtime_a, &completed, at)).expect("record done");
        let after = view(db.connection(), turn, Some(runtime_b)).expect("read").expect("present");
        assert_eq!(after.state, AgentTurnMemoryOrganizationState::Completed);
        assert_eq!(after.created, 2);
    }
}

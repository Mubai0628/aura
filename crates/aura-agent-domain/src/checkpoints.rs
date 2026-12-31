use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct CheckpointPolicy {
    #[schemars(range(min = 1, max = 3650))]
    pub retention_days: u32,
    #[schemars(range(min = 1, max = 10000))]
    pub recent_tasks: u32,
    #[schemars(range(min = 16, max = 1048576))]
    pub soft_limit_mib: u32,
    #[schemars(range(min = 64, max = 1048576))]
    pub hard_limit_mib: u32,
}
impl Default for CheckpointPolicy {
    fn default() -> Self {
        Self { retention_days: 30, recent_tasks: 100, soft_limit_mib: 1024, hard_limit_mib: 2048 }
    }
}

use aura_domain_common::{EventId, SessionId, TurnTaskId, WorkspaceId};

/// Agent Store evidence only. This state cannot be supplied by the desktop.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub struct CheckpointActivity {
    pub workspace: WorkspaceId,
    pub session: SessionId,
    pub turn: TurnTaskId,
    pub root: EventId,
    pub completed: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "scope", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointScope {
    Projects,
    Sessions { workspace_id: WorkspaceId },
    Tasks { session_id: SessionId },
    Pinned,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckpointQuery {
    pub view: CheckpointScope,
    pub offset: u32,
    /// A draft used to quantify the next cleanup. Never saved by a read.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub simulate: Option<CheckpointPolicy>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "action", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointAction {
    Configure { policy: CheckpointPolicy },
    Pin { session_id: SessionId, root_user_event_id: EventId, pinned: bool },
    Remove { session_id: SessionId, root_user_event_id: EventId },
    Clean,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckpointCommand {
    #[schemars(length(min = 64, max = 64))]
    pub expected_revision: String,
    pub change: CheckpointAction,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum CheckpointStatus {
    Retained,
    Expired,
    Pressure,
    Protected,
    Pinned,
}

#[derive(Default, Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckpointUsage {
    pub bytes: u64,
    pub reclaimable_bytes: u64,
    pub tasks: u32,
    pub pinned: u32,
    pub protected: u32,
    pub reclaimable_tasks: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum CheckpointItem {
    Project {
        workspace_id: WorkspaceId,
        project: String,
        usage: CheckpointUsage,
    },
    Session {
        session_id: SessionId,
        title: String,
        usage: CheckpointUsage,
    },
    Task {
        session_id: SessionId,
        root_user_event_id: EventId,
        turn_task_id: TurnTaskId,
        project: String,
        title: String,
        updated_at_ms: u64,
        records: u32,
        bytes: u64,
        status: CheckpointStatus,
        pinned: bool,
    },
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckpointReport {
    pub revision: String,
    pub policy: CheckpointPolicy,
    pub used_bytes: u64,
    pub charged_bytes: u64,
    pub usage: CheckpointUsage,
    pub items: Vec<CheckpointItem>,
    pub total_rows: u32,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct CheckpointResult {
    pub removed_tasks: u32,
    pub released_bytes: u64,
}

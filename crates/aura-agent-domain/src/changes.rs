use aura_domain_common::{EventId, SessionId, TurnTaskId, WorkspacePath};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentChangeRequest {
    pub session_id: SessionId,
    pub turn_task_id: TurnTaskId,
    /// Include the persisted suffix beginning at this turn's own user input.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_user_event_id: Option<EventId>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentChangeRestore {
    pub session_id: SessionId,
    pub turn_task_id: TurnTaskId,
    pub revision: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub confirmed_through: Option<TurnTaskId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub since_user_event_id: Option<EventId>,
    /// Reapply a verified rollback. Older requests are rollback-only.
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub reapply: bool,
    /// Explicit unique paths, bounded by the selected revision's actual file set.
    #[schemars(length(min = 1))]
    pub paths: Vec<WorkspacePath>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum AgentChangeKind {
    Created,
    Changed,
    Deleted,
    Conflict,
    Restored,
    Interrupted,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentChangeEntry {
    pub path: WorkspacePath,
    pub kind: AgentChangeKind,
    pub can_restore: bool,
    #[serde(default, skip_serializing_if = "std::ops::Not::not")]
    pub can_reapply: bool,
    pub keeps_edits: bool,
    pub had_changes: bool,
    pub diff: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reason: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct AgentChangePreview {
    pub revision: String,
    pub entries: Vec<AgentChangeEntry>,
    pub gaps: Vec<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<AgentResumeReview>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentAttemptMeter {
    pub agent_run_id: aura_domain_common::AgentRunId,
    pub turn_task_id: TurnTaskId,
    pub sent: u64,
    pub metered: u64,
    pub input_tokens: u64,
    pub output_tokens: u64,
    pub cached_input_tokens: u64,
    pub completed_operations: u64,
    pub uncertain_operations: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentResumeReview {
    pub confirmed_through: TurnTaskId,
    pub later_turns: u64,
    pub later_inputs: Vec<String>,
    pub attempts: Vec<AgentAttemptMeter>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub interruption: Option<AgentInterruptionReview>,
}

/// A missing exit status is never an observation of success. Interrupted
/// commands and live operations are exposed for direct inspection before
/// continuing when work may still be running.
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentInterruptionReview {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub revision: Option<aura_domain_common::ContentHash>,
    #[serde(default)]
    pub commands: Vec<AgentInterruptedCommand>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub active_operations: Vec<AgentLiveOperation>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentLiveOperation {
    pub operation_id: aura_domain_common::SecurityOperationId,
    pub tool_call_id: aura_domain_common::ToolCallId,
    pub kind: String,
    pub state: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub summary: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<aura_domain_common::UtcTimestamp>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentInterruptedCommand {
    pub tool_call_id: aura_domain_common::ToolCallId,
    pub shell: InterruptedShell,
    pub script: String,
    pub process_id: u32,
    pub process_state: InterruptedProcessState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub operation_id: Option<aura_domain_common::SecurityOperationId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub started_at: Option<aura_domain_common::UtcTimestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub working_dir: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub process_name: Option<String>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "lowercase")]
pub enum InterruptedShell {
    PowerShell,
    Cmd,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum InterruptedProcessState {
    Ended,
    Running,
    Unverified,
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::{from_value, json, to_value};

    #[test]
    fn legacy_restore_cannot_reapply_and_suffix_inputs_are_typed() {
        let request = json!({
            "session_id": SessionId::new(), "turn_task_id": TurnTaskId::new(),
            "revision": "reviewed", "paths": ["file.md"]
        });
        let mut command: AgentChangeRestore = from_value(request.clone()).expect("legacy restore");
        assert!(!command.reapply);
        assert!(command.since_user_event_id.is_none());
        assert_eq!(to_value(&command).expect("legacy shape"), request);
        command.reapply = true;
        let reapplied = to_value(&command).expect("direction");
        assert_eq!(reapplied["reapply"], true);
        assert_eq!(from_value::<AgentChangeRestore>(reapplied).expect("round trip"), command);
        let mut edit = request;
        edit["since_user_event_id"] = json!(EventId::new());
        assert!(from_value::<AgentChangeRestore>(edit.clone()).is_ok());
        edit["since_user_event_id"] = json!(TurnTaskId::new());
        assert!(from_value::<AgentChangeRestore>(edit).is_err());
    }
}

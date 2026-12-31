//! Session-scoped Working Task Brief for multi-turn logical tasks.
//!
//! A brief lives across turns and survives compaction verbatim because it is
//! stored in the session event stream independently from compaction summaries.
//! Archiving never deletes history or original user messages.
use crate::OpenTaskLineageSummary;
use aura_domain_common::*;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use std::collections::BTreeSet;

pub const TASK_BRIEF_UPSERT: &str = "task_brief.upsert";
pub const TASK_BRIEF_CLOSE: &str = "task_brief.close";
pub const TASK_BRIEF_HISTORY: &str = "task_brief.history";
pub const TASK_BRIEF_REOPEN: &str = "task_brief.reopen";

pub const TASK_BRIEF_MAX_CONSTRAINTS: usize = 12;
pub const TASK_BRIEF_MAX_MILESTONES: usize = 16;
pub const TASK_BRIEF_MAX_DECISIONS: usize = 12;
pub const TASK_BRIEF_MAX_SERIALIZED_BYTES: usize = 6_144;

fn default_true() -> bool {
    true
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBriefStatus {
    Active,
    Archived,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBriefMilestoneStatus {
    Pending,
    InProgress,
    Completed,
    Deferred,
    Cancelled,
    Obsolete,
}

impl TaskBriefMilestoneStatus {
    #[must_use]
    pub fn is_open(self) -> bool {
        matches!(self, Self::Pending | Self::InProgress)
    }
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBriefArchiveReason {
    Completed,
    Superseded,
    Cancelled,
    UserBoundary,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBriefActor {
    Model,
    User,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefMilestone {
    pub id: String,
    pub title: String,
    pub status: TaskBriefMilestoneStatus,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBrief {
    pub brief_id: TaskBriefId,
    pub session_id: SessionId,
    pub revision: Revision,
    pub status: TaskBriefStatus,
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub milestones: Vec<TaskBriefMilestone>,
    #[serde(default)]
    pub decisions_and_handoff: Vec<String>,
    #[serde(default)]
    pub linked_user_event_ids: Vec<EventId>,
    #[serde(default)]
    pub linked_lineage_ids: Vec<TaskLineageId>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<UtcTimestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_reason: Option<TaskBriefArchiveReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_by: Option<TaskBriefActor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_note: Option<String>,
}

impl TaskBrief {
    pub fn validate(&self) -> Result<(), &'static str> {
        if self.title.trim().is_empty() || self.goal.trim().is_empty() {
            return Err("task_brief.invalid_fields");
        }
        if self.constraints.len() > TASK_BRIEF_MAX_CONSTRAINTS {
            return Err("task_brief.constraints_limit");
        }
        if self.constraints.iter().any(|c| c.trim().is_empty()) {
            return Err("task_brief.invalid_fields");
        }
        if self.milestones.len() > TASK_BRIEF_MAX_MILESTONES {
            return Err("task_brief.milestones_limit");
        }
        let mut seen = BTreeSet::new();
        for milestone in &self.milestones {
            let id = milestone.id.trim();
            if id.is_empty() || milestone.title.trim().is_empty() || !seen.insert(id) {
                return Err("task_brief.invalid_fields");
            }
        }
        if self.decisions_and_handoff.len() > TASK_BRIEF_MAX_DECISIONS {
            return Err("task_brief.decisions_limit");
        }
        if self.decisions_and_handoff.iter().any(|d| d.trim().is_empty()) {
            return Err("task_brief.invalid_fields");
        }
        let bytes = serde_json::to_vec(self).map_err(|_| "task_brief.invalid_fields")?;
        if bytes.len() > TASK_BRIEF_MAX_SERIALIZED_BYTES {
            return Err("task_brief.size_limit");
        }
        Ok(())
    }

    #[must_use]
    pub fn summary(&self) -> TaskBriefSummary {
        let milestone_completed = self
            .milestones
            .iter()
            .filter(|m| m.status == TaskBriefMilestoneStatus::Completed)
            .count() as u32;
        let milestone_open = self.milestones.iter().filter(|m| m.status.is_open()).count() as u32;
        TaskBriefSummary {
            brief_id: self.brief_id,
            title: self.title.clone(),
            status: self.status,
            revision: self.revision,
            linked_user_event_count: self.linked_user_event_ids.len() as u32,
            milestone_total: self.milestones.len() as u32,
            milestone_completed,
            milestone_open,
            updated_at: self.updated_at,
            archived_at: self.archived_at,
            archive_reason: self.archive_reason,
            archived_by: self.archived_by,
            archive_note: self.archive_note.clone(),
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefSummary {
    pub brief_id: TaskBriefId,
    pub title: String,
    pub status: TaskBriefStatus,
    pub revision: Revision,
    pub linked_user_event_count: u32,
    pub milestone_total: u32,
    pub milestone_completed: u32,
    pub milestone_open: u32,
    pub updated_at: UtcTimestamp,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_at: Option<UtcTimestamp>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_reason: Option<TaskBriefArchiveReason>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archived_by: Option<TaskBriefActor>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub archive_note: Option<String>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefUpsertInput {
    #[serde(default)]
    pub expected_revision: Option<Revision>,
    pub title: String,
    pub goal: String,
    #[serde(default)]
    pub constraints: Vec<String>,
    #[serde(default)]
    pub milestones: Vec<TaskBriefMilestone>,
    #[serde(default)]
    pub decisions_and_handoff: Vec<String>,
    #[serde(default)]
    pub link_user_event_ids: Vec<EventId>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefMilestoneDisposition {
    pub milestone_id: String,
    pub status: TaskBriefMilestoneStatus,
    pub reason: String,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBriefCloseReason {
    Completed,
    Superseded,
    Cancelled,
}

impl From<TaskBriefCloseReason> for TaskBriefArchiveReason {
    fn from(value: TaskBriefCloseReason) -> Self {
        match value {
            TaskBriefCloseReason::Completed => Self::Completed,
            TaskBriefCloseReason::Superseded => Self::Superseded,
            TaskBriefCloseReason::Cancelled => Self::Cancelled,
        }
    }
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefCloseInput {
    pub expected_revision: Revision,
    pub reason: TaskBriefCloseReason,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default)]
    pub authority_event_id: Option<EventId>,
    #[serde(default)]
    pub milestone_dispositions: Vec<TaskBriefMilestoneDisposition>,
    #[serde(default = "default_true")]
    pub expire_linked_lineages: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefCloseResult {
    pub archived: TaskBrief,
    pub expired_lineage_ids: Vec<TaskLineageId>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefHistoryInput {
    #[serde(default)]
    pub brief_id: Option<TaskBriefId>,
    #[serde(default)]
    pub limit: Option<u32>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefHistoryResult {
    pub active: Option<TaskBriefSummary>,
    pub archived: Vec<TaskBriefSummary>,
    pub detail: Option<TaskBrief>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefReopenInput {
    pub brief_id: TaskBriefId,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default = "default_true")]
    pub link_current_turn: bool,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct TaskBriefReopenResult {
    pub reopened: TaskBrief,
    pub paused_active: Option<TaskBriefSummary>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum TaskBoundaryAction {
    Archived,
    Reopened,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentTaskBoundaryView {
    pub boundary_id: EventId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub after_turn_task_id: Option<TurnTaskId>,
    pub action: TaskBoundaryAction,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub brief_id: Option<TaskBriefId>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub title: Option<String>,
    pub by: TaskBriefActor,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<String>,
    pub at: UtcTimestamp,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentTaskBriefSessionView {
    pub session_id: SessionId,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub active: Option<TaskBrief>,
    #[serde(default)]
    pub archived: Vec<TaskBrief>,
    #[serde(default)]
    pub unrelated_open_lineages: Vec<OpenTaskLineageSummary>,
    pub revision: Revision,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentTaskBriefListRequest {
    pub session_id: SessionId,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentTaskBriefBoundaryRequest {
    pub session_id: SessionId,
    #[serde(default)]
    pub note: Option<String>,
    #[serde(default = "default_true")]
    pub expire_linked_lineages: bool,
    #[serde(default)]
    pub expire_unrelated_lineage_ids: Vec<TaskLineageId>,
}

#[derive(Clone, Debug, Deserialize, Serialize, JsonSchema, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct AgentTaskBriefReopenRequest {
    pub session_id: SessionId,
    pub brief_id: TaskBriefId,
    #[serde(default)]
    pub note: Option<String>,
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_brief() -> TaskBrief {
        let now: UtcTimestamp = "2026-12-28T00:00:00Z".parse().expect("ts");
        TaskBrief {
            brief_id: TaskBriefId::new(),
            session_id: SessionId::new(),
            revision: Revision::INITIAL,
            status: TaskBriefStatus::Active,
            title: "EP19 pipeline".into(),
            goal: "Complete phases 1 through 4".into(),
            constraints: vec!["No regressions".into()],
            milestones: vec![TaskBriefMilestone {
                id: "m1".into(),
                title: "Phase 1".into(),
                status: TaskBriefMilestoneStatus::Completed,
                note: None,
            }],
            decisions_and_handoff: vec!["Audio locked".into()],
            linked_user_event_ids: vec![EventId::new()],
            linked_lineage_ids: vec![TaskLineageId::new()],
            created_at: now,
            updated_at: now,
            archived_at: None,
            archive_reason: None,
            archived_by: None,
            archive_note: None,
        }
    }

    #[test]
    fn validates_caps_and_uniqueness_without_truncating() {
        let ok = sample_brief();
        assert_eq!(ok.validate(), Ok(()));

        let mut dup = sample_brief();
        dup.milestones.push(dup.milestones[0].clone());
        assert_eq!(dup.validate(), Err("task_brief.invalid_fields"));

        let mut too_many = sample_brief();
        too_many.constraints = (0..=TASK_BRIEF_MAX_CONSTRAINTS).map(|i| format!("c{i}")).collect();
        assert_eq!(too_many.validate(), Err("task_brief.constraints_limit"));

        let mut too_big = sample_brief();
        too_big.goal = "x".repeat(TASK_BRIEF_MAX_SERIALIZED_BYTES + 10);
        assert_eq!(too_big.validate(), Err("task_brief.size_limit"));
    }

    #[test]
    fn summary_counts_completed_and_open_milestones() {
        let mut b = sample_brief();
        b.milestones.push(TaskBriefMilestone {
            id: "m2".into(),
            title: "Phase 2".into(),
            status: TaskBriefMilestoneStatus::InProgress,
            note: None,
        });
        b.milestones.push(TaskBriefMilestone {
            id: "m3".into(),
            title: "Phase 3".into(),
            status: TaskBriefMilestoneStatus::Obsolete,
            note: Some("dropped".into()),
        });
        let s = b.summary();
        assert_eq!(s.milestone_total, 3);
        assert_eq!(s.milestone_completed, 1);
        assert_eq!(s.milestone_open, 1);
    }
}

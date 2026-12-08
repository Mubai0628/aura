use crate::MemoryVaultRequest;
use aura_domain_common::{ArtifactId, UtcTimestamp, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryImportKind {
    Files,
    Folder,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportPick {
    pub vault: MemoryVaultRequest,
    pub kind: MemoryImportKind,
}

/// The selected absolute paths originate in the authenticated Main process.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportPrepare {
    pub vault: MemoryVaultRequest,
    pub kind: MemoryImportKind,
    #[schemars(length(min = 1, max = 10_000))]
    pub paths: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportProject {
    pub workspace_id: WorkspaceId,
    pub name: String,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportProjects {
    pub projects: Vec<MemoryImportProject>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportQuery {
    pub vault: MemoryVaultRequest,
    pub after: Option<u32>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportTaskRequest {
    pub vault: MemoryVaultRequest,
    pub task_id: ArtifactId,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportConfirm {
    pub vault: MemoryVaultRequest,
    pub task_id: ArtifactId,
    #[schemars(length(max = 10_000))]
    pub include: Vec<u32>,
    #[schemars(length(max = 10_000))]
    pub exclude: Vec<u32>,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryImportPhase {
    Preview,
    Running,
    Complete,
    Cancelled,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportEntry {
    pub index: u32,
    pub name: String,
    pub title: String,
    pub similar: bool,
    pub duplicate: bool,
    pub credentials: bool,
    pub selected: bool,
    pub issue: Option<String>,
    pub created_at: Option<UtcTimestamp>,
    pub time_unknown: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportView {
    pub task_id: ArtifactId,
    pub phase: MemoryImportPhase,
    pub total: u32,
    pub selected: u32,
    pub imported: u32,
    pub next_after: Option<u32>,
    pub entries: Vec<MemoryImportEntry>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportSnapshot {
    pub task: Option<MemoryImportView>,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportOrigin {
    pub task_id: ArtifactId,
    pub filename: String,
    pub content_hash: String,
}

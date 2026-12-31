use crate::MemoryVaultRequest;
use aura_domain_common::{ArtifactId, ModelProfileId, UtcTimestamp, WorkspaceId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

fn is_false(value: &bool) -> bool {
    !*value
}

fn is_zero_u32(value: &u32) -> bool {
    *value == 0
}

#[derive(Clone, Copy, Debug, Default, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryImportMode {
    #[default]
    AuraNative,
    OtherAgent,
}

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportDefaultModel {
    pub model_profile_id: ModelProfileId,
    pub display_name: String,
    pub available: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub unavailable_reason: Option<String>,
}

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
    #[serde(default)]
    pub mode: MemoryImportMode,
}

/// The selected absolute paths originate in the authenticated Main process.
#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportPrepare {
    pub vault: MemoryVaultRequest,
    pub kind: MemoryImportKind,
    #[serde(default)]
    pub mode: MemoryImportMode,
    #[schemars(length(min = 1, max = 10_000))]
    pub paths: Vec<String>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportSwitchMode {
    pub vault: MemoryVaultRequest,
    pub task_id: ArtifactId,
    pub mode: MemoryImportMode,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub default_model: Option<MemoryImportDefaultModel>,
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
    /// A scan request can never advance a confirmed write, even if delivered late.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub scan_after: Option<u32>,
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
    Scanning,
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
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub review: Option<bool>,
    #[serde(default, skip_serializing_if = "is_false")]
    pub suggest_model_organize: bool,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryImportView {
    pub task_id: ArtifactId,
    #[serde(default)]
    pub mode: MemoryImportMode,
    pub phase: MemoryImportPhase,
    /// Number of rows with complete checks, in the original enumeration order.
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub checked: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_checked: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub vault_total: Option<u32>,
    pub total: u32,
    pub selected: u32,
    pub imported: u32,
    #[serde(default, skip_serializing_if = "is_zero_u32")]
    pub non_standard_count: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notes_created: Option<u32>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_error: Option<String>,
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

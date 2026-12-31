//! Desktop management contracts. No caller-selected absolute path or Vault root.
use crate::*;
use aura_domain_common::{SessionId, TurnTaskId, UtcTimestamp, WorkspaceId, WorkspacePath};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
/// Schema of the desktop Vault projection, versioned independently of stored Markdown and history.
#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(transparent)]
pub struct MemoryDesktopRevision(
    #[serde(deserialize_with = "desktop_revision")]
    #[schemars(range(min = 2, max = 2))]
    u8,
);

impl MemoryDesktopRevision {
    pub const CURRENT: Self = Self(2);
}

fn desktop_revision<'de, D: serde::Deserializer<'de>>(input: D) -> Result<u8, D::Error> {
    let revision = u8::deserialize(input)?;
    if revision == MemoryDesktopRevision::CURRENT.0 {
        Ok(revision)
    } else {
        Err(serde::de::Error::custom("unsupported desktop memory projection revision"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopRequest {
    pub workspace_id: Option<WorkspaceId>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryVaultRequest {
    pub workspace_id: Option<WorkspaceId>,
    pub scope: MemoryScope,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryVaultStatus {
    pub schema_version: MemoryDesktopRevision,
    pub scope: MemoryScope,
    pub directory: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub directory_identity: Option<aura_domain_common::FileIdentity>,
    pub exists: bool,
    pub valid: u64,
    pub invalid: u64,
    pub rebuilding: bool,
    pub watcher_error: Option<String>,
    pub recent_changes: Vec<MemoryHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub last_recall_failure: Option<MemoryRecallFailure>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub weight_day_recovery: Option<MemoryWeightDayRecovery>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryWeightDayRecovery {
    pub message: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub backup_path: Option<String>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryRecallFailure {
    pub code: String,
    pub at: UtcTimestamp,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopSnapshot {
    pub schema_version: MemoryDesktopRevision,
    pub vaults: Vec<MemoryVaultStatus>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryStandingListRequest {
    pub vault: MemoryVaultRequest,
    pub after: Option<WorkspacePath>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryStandingSetRequest {
    pub vault: MemoryVaultRequest,
    pub id: aura_domain_common::MemoryId,
    pub expected_hash: String,
    pub enabled: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryStandingNote {
    pub id: aura_domain_common::MemoryId,
    pub title: String,
    pub path: WorkspacePath,
    pub hash: String,
    pub status: MemoryStatus,
    pub enabled: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub withheld_for_credentials: Option<bool>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryStandingPage {
    pub notes: Vec<MemoryStandingNote>,
    pub after: Option<WorkspacePath>,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopRepairApply {
    pub vault: MemoryVaultRequest,
    pub preview_id: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryMaintenanceRetryRequest {
    pub session_id: SessionId,
    pub turn_task_id: TurnTaskId,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryDesktopActionResult {
    pub completed: bool,
    pub message: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportHandle {
    pub export_id: String,
    pub entries: u32,
    pub total_bytes: u64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportEntryRequest {
    pub export_id: String,
    pub index: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportEntry {
    pub path: String,
    pub directory: bool,
    pub length: u64,
    pub sha256: String,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportChunkRequest {
    pub export_id: String,
    pub index: u32,
    pub offset: u64,
    #[schemars(range(min = 1, max = 65536))]
    pub max_bytes: u32,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportChunk {
    pub offset: u64,
    pub next_offset: u64,
    pub bytes: Vec<u8>,
    pub eof: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryExportCloseRequest {
    pub export_id: String,
}

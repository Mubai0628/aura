use crate::{MemoryStatus, MemoryVaultRequest};
use aura_domain_common::{MemoryId, UtcTimestamp, WorkspacePath};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Eq, PartialEq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryForgetAction {
    Forget,
    Restore,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgetRequest {
    pub vault: MemoryVaultRequest,
    pub id: MemoryId,
    #[serde(deserialize_with = "expected_hash")]
    #[schemars(regex(pattern = "^[0-9a-f]{64}$"))]
    pub expected_hash: String,
}

fn expected_hash<'de, D: serde::Deserializer<'de>>(input: D) -> Result<String, D::Error> {
    let hash = String::deserialize(input)?;
    if aura_domain_common::ContentHash::is_valid_hex(&hash) {
        Ok(hash)
    } else {
        Err(serde::de::Error::custom("expected a lowercase BLAKE3 hash"))
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgetUndo {
    pub action: MemoryForgetAction,
    pub request: MemoryForgetRequest,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgetResult {
    pub id: MemoryId,
    pub hash: String,
    pub status: MemoryStatus,
    pub undo: MemoryForgetUndo,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgottenListRequest {
    pub vault: MemoryVaultRequest,
    pub after: Option<WorkspacePath>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgottenNote {
    pub id: MemoryId,
    pub title: String,
    pub path: WorkspacePath,
    pub hash: String,
    /// Imported files can predate the first record of a forget operation.
    pub forgotten_at: Option<UtcTimestamp>,
    pub restore_to: MemoryStatus,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryForgottenPage {
    pub notes: Vec<MemoryForgottenNote>,
    pub after: Option<WorkspacePath>,
}

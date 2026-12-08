use aura_domain_common::{ContentHash, ModelProfileId};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryVectorCoverage {
    pub total: u32,
    pub covered: u32,
    pub withheld: u32,
    pub pending: bool,
    pub space_id: Option<ContentHash>,
    pub failure: Option<crate::MemoryRecallFailure>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryEmbeddingChoices {
    pub online: Vec<MemoryOnlineEmbeddingChoice>,
    pub local: Vec<MemoryLocalEmbeddingChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryOnlineEmbeddingChoice {
    pub profile_id: ModelProfileId,
    pub binding: ContentHash,
    pub model: String,
    pub provider: String,
    pub endpoint: String,
    pub catalog_match: MemoryEmbeddingCatalogMatch,
    pub calibrated_dimensions: Vec<u16>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryEmbeddingCatalogMatch {
    Matched,
    Unmatched,
    Ambiguous,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryLocalEmbeddingChoice {
    pub id: String,
    pub title: String,
    pub bytes: u64,
    pub installed_bytes: u64,
    pub memory: MemoryLocalEmbeddingMemory,
    pub files: Vec<MemoryLocalEmbeddingFile>,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryLocalEmbeddingMemory {
    pub loaded_bytes: u64,
    pub peak_bytes: u64,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryLocalEmbeddingFile {
    pub name: String,
    pub license: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryLocalEmbeddingRequest {
    pub model_id: String,
}

#[derive(Clone, Copy, Debug, Default, Serialize, Deserialize, JsonSchema, PartialEq, Eq)]
#[serde(rename_all = "snake_case")]
pub enum MemoryLocalEmbeddingState {
    #[default]
    NotInstalled,
    Downloading,
    Verifying,
    Installed,
    Loading,
    Ready,
    Failed,
    Cancelled,
    NeedsReinstall,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryLocalEmbeddingStatus {
    pub model_id: Option<String>,
    pub state: MemoryLocalEmbeddingState,
    pub has_installation: bool,
    pub received_bytes: u64,
    pub total_bytes: u64,
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue_file: Option<String>,
}

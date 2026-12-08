use crate::{MemoryDocument, MemoryHistory, MemoryMetadata, MemoryScope, MemoryStatus};
use aura_domain_common::{MemoryId, WorkspacePath};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub(crate) fn no_withheld(count: &u32) -> bool {
    *count == 0
}

#[derive(Clone, Debug, Default, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearch {
    pub query: String,
    pub category: Option<String>,
    pub limit: Option<u32>,
    #[serde(default)]
    pub include_inactive: bool,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchHit {
    pub scope: MemoryScope,
    pub path: String,
    pub metadata: MemoryMetadata,
    pub title: String,
    pub hash: String,
    pub excerpt: String,
    pub score: f64,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchResult {
    #[serde(default, skip_serializing_if = "no_withheld")]
    pub withheld_for_credentials: u32,
    pub hits: Vec<MemorySearchHit>,
    pub incomplete: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchToolResult {
    #[serde(default, skip_serializing_if = "no_withheld")]
    pub withheld_for_credentials: u32,
    pub hits: Vec<MemorySearchToolHit>,
    pub incomplete: bool,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySearchToolHit {
    #[serde(flatten)]
    pub hit: MemorySearchHit,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_similarity: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by: Vec<MemoryReplacementReference>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryReplacementReference {
    pub id: MemoryId,
    pub path: String,
    pub title: String,
    pub version: String,
    pub status: MemoryStatus,
}
#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryRead {
    pub path: WorkspacePath,
    pub note: MemoryDocument,
    pub hash: String,
    pub history: Vec<MemoryHistory>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub provenance: Option<crate::MemoryProvenance>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub structured_evidence: Option<crate::StructuredEvidenceView>,
}

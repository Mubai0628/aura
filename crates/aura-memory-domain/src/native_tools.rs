use crate::{MemoryRead, MemoryScope, MemorySearchHit, MemorySelector, MemoryStatus};
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};
use serde_json::Value;

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryCreateInput {
    pub scope: Option<Value>,
    #[schemars(length(min = 1, max = 100))]
    pub items: Vec<NativeMemoryCreateItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryCreateItem {
    pub body: String,
    pub confidence: Option<Value>,
    pub changes: Option<String>,
    #[serde(default)]
    pub confirm_new: bool,
}

#[derive(Clone, Copy, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeMemoryStatus {
    Active,
    Archived,
    Forgotten,
}

impl From<NativeMemoryStatus> for MemoryStatus {
    fn from(status: NativeMemoryStatus) -> Self {
        match status {
            NativeMemoryStatus::Active => Self::Active,
            NativeMemoryStatus::Archived => Self::Archived,
            NativeMemoryStatus::Forgotten => Self::Forgotten,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryUpdateItem {
    pub reference: String,
    pub body: Option<String>,
    pub confidence: Option<Value>,
    pub status: Option<NativeMemoryStatus>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryUpdateInput {
    pub scope: Option<Value>,
    #[schemars(length(min = 1, max = 100))]
    pub items: Vec<NativeMemoryUpdateItem>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryTargets {
    pub scope: Option<Value>,
    #[schemars(length(min = 1, max = 100))]
    pub targets: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(untagged)]
pub enum NativeMemorySelector {
    Reference { reference: String },
    Searchable(MemorySelector),
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryReadInput {
    pub target: NativeMemorySelector,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryShownNote {
    pub reference: String,
    #[serde(flatten)]
    pub read: MemoryRead,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryAssociationReference {
    pub reference: String,
    pub score: f64,
    pub shared_terms: Vec<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemorySimilarReference {
    pub reference: String,
    pub score: f64,
    pub closest_existing_passage: String,
    pub closest_new_passage: String,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryMutationResult {
    pub scope: MemoryScope,
    pub entries: Vec<NativeMemoryMutation>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub notices: Vec<String>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemoryMutation {
    #[schemars(range(max = 99))]
    pub item: u32,
    pub state: NativeMemoryMutationState,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub note: Option<MemoryShownNote>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub reference: Option<String>,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub issue: Option<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub similar: Vec<MemorySimilarReference>,
}

#[derive(Clone, Copy, Debug, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum NativeMemoryMutationState {
    Applied,
    Similar,
    Conflict,
    Rejected,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemorySearchHit {
    #[serde(flatten)]
    pub hit: MemorySearchHit,
    pub reference: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub semantic_similarity: Option<f32>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub superseded_by: Vec<crate::MemoryReplacementReference>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub related: Vec<MemoryAssociationReference>,
}

#[derive(Clone, Debug, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct NativeMemorySearchResult {
    #[serde(default, skip_serializing_if = "crate::recall::no_withheld")]
    pub withheld_for_credentials: u32,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub notice: Option<String>,
    pub hits: Vec<NativeMemorySearchHit>,
    pub incomplete: bool,
}

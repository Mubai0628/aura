use aura_domain_common::ContentHash;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MEMORY_TEST_EMBED_MAX_TEXTS: usize = 16;
pub const TEST_ASSOCIATION_MAX_NOTES: usize = 8;

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestAssociationRequest {
    pub expected_revision: u64,
    #[schemars(length(min = 1, max = TEST_ASSOCIATION_MAX_NOTES))]
    pub notes: Vec<String>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestAssociationChunk {
    pub text: String,
    pub span_start: usize,
    pub span_end: usize,
    pub token_count: usize,
    pub vector: Vec<f32>,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestAssociationNote {
    pub chunks: Vec<MemoryTestAssociationChunk>,
    pub over_limit: bool,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestAssociationRecording {
    pub space_id: ContentHash,
    pub dimensions: usize,
    pub notes: Vec<MemoryTestAssociationNote>,
}

#[derive(Clone, Copy, Debug, Deserialize, Serialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum MemoryTestEmbedKind {
    Note,
    Query,
}

#[derive(Debug, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestEmbedRequest {
    pub kind: MemoryTestEmbedKind,
    #[schemars(length(min = 1, max = MEMORY_TEST_EMBED_MAX_TEXTS))]
    pub texts: Vec<String>,
    pub expected_revision: u64,
}

#[derive(Clone, Debug, PartialEq, Eq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestEmbeddingIdentity {
    pub catalog_provider_id: String,
    pub catalog_model_id: String,
    pub model: String,
    pub endpoint_fingerprint: ContentHash,
    pub space_id: ContentHash,
    #[schemars(range(min = 1, max = 4096))]
    pub dimensions: u16,
    #[schemars(range(min = 4, max = 16384))]
    pub max_input_bytes: u16,
}

#[derive(Debug, PartialEq, Deserialize, Serialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct MemoryTestEmbedResponse {
    pub identity: MemoryTestEmbeddingIdentity,
    #[schemars(length(min = 1, max = MEMORY_TEST_EMBED_MAX_TEXTS))]
    pub vectors: Vec<Vec<f32>>,
}

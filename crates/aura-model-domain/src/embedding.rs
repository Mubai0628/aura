use std::{collections::BTreeSet, sync::OnceLock};

use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

pub const MAX_EMBEDDING_DIMENSIONS: u16 = 4096;
const CATALOG: &str =
    include_str!("../../../resources/models/memory-embedding-online-models.v1.json");

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingProtocol {
    #[default]
    OpenaiEmbeddings,
    CohereV2Embed,
    GeminiEmbedContent,
    DashscopeTextEmbedding,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingAuthentication {
    #[default]
    Endpoint,
    Bearer,
    GoogleApiKey,
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingModelLocation {
    #[default]
    Body,
    Path,
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EmbeddingInputKindPolicy {
    #[default]
    Shared,
    Field {
        name: String,
        query: String,
        document: String,
    },
    Prefix {
        query: String,
        document: String,
    },
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(rename_all = "snake_case")]
pub enum EmbeddingResponseLayout {
    #[default]
    IndexedData,
    OrderedData,
    Values,
    FloatArray,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(tag = "kind", rename_all = "snake_case", deny_unknown_fields)]
pub enum EmbeddingDimensionOptions {
    Range { min: u16, max: u16 },
    Values { values: Vec<u16> },
}

impl EmbeddingDimensionOptions {
    #[must_use]
    pub fn contains(&self, count: u16) -> bool {
        match self {
            Self::Range { min, max } => (*min..=*max).contains(&count),
            Self::Values { values } => values.contains(&count),
        }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct EmbeddingDimensions {
    pub default: Option<u16>,
    pub parameter: Option<String>,
    pub allowed: Option<EmbeddingDimensionOptions>,
}

impl EmbeddingDimensions {
    /// A model without a published default can be configured with the dimension
    /// actually returned by the server without adding a wire parameter.
    #[must_use]
    pub fn permits(&self, count: u16) -> bool {
        (1..=MAX_EMBEDDING_DIMENSIONS).contains(&count)
            && match (&self.default, &self.allowed, &self.parameter) {
                (Some(native), Some(choices), Some(_)) => {
                    count == *native || choices.contains(count)
                }
                (Some(native), ..) => count == *native,
                (None, ..) => true,
            }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(default, deny_unknown_fields)]
pub struct OnlineEmbeddingCapability {
    pub protocol: EmbeddingProtocol,
    pub path: String,
    pub authentication: EmbeddingAuthentication,
    pub model_location: EmbeddingModelLocation,
    pub dimensions: EmbeddingDimensions,
    pub input_kind: EmbeddingInputKindPolicy,
    pub max_batch_items: u16,
    pub max_input_tokens: u32,
    pub max_batch_tokens: u32,
    pub truncation: Option<EmbeddingTruncationSetting>,
    pub response: EmbeddingResponseLayout,
    pub normalize: bool,
    pub mrl: bool,
    pub response_aliases: Vec<String>,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingTruncationSetting {
    pub field: String,
    pub value: serde_json::Value,
}

impl Default for OnlineEmbeddingCapability {
    fn default() -> Self {
        Self {
            protocol: EmbeddingProtocol::OpenaiEmbeddings,
            path: "embeddings".into(),
            authentication: EmbeddingAuthentication::Endpoint,
            model_location: EmbeddingModelLocation::Body,
            dimensions: EmbeddingDimensions::default(),
            input_kind: EmbeddingInputKindPolicy::Shared,
            max_batch_items: 1,
            max_input_tokens: 4096,
            max_batch_tokens: 4096,
            truncation: None,
            response: EmbeddingResponseLayout::IndexedData,
            normalize: false,
            mrl: false,
            response_aliases: Vec::new(),
        }
    }
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OnlineEmbeddingCapabilityTable {
    pub schema_version: u32,
    pub revision: u32,
    pub models: Vec<OnlineEmbeddingCapabilityEntry>,
}

#[derive(Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct OnlineEmbeddingCapabilityEntry {
    pub providers: Vec<String>,
    pub model: String,
    pub catalog_fallback: bool,
    pub capability: OnlineEmbeddingCapability,
}

impl OnlineEmbeddingCapabilityTable {
    #[must_use]
    pub fn valid(&self) -> bool {
        let mut keys = BTreeSet::new();
        self.schema_version == 1
            && self.revision > 0
            && self.models.iter().all(|entry| {
                let cap = &entry.capability;
                !entry.model.trim().is_empty()
                    && !entry.providers.is_empty()
                    && entry.providers.iter().all(|provider| {
                        !provider.is_empty() && keys.insert((provider, &entry.model))
                    })
                    && cap.max_batch_items > 0
                    && cap.max_input_tokens > 0
                    && cap.max_batch_tokens >= cap.max_input_tokens
                    && cap.dimensions.default.is_some_and(|dim| cap.dimensions.permits(dim))
                    && !cap.path.is_empty()
                    && cap.path.split('/').all(|part| {
                        !part.is_empty()
                            && part != "."
                            && part != ".."
                            && part
                                .bytes()
                                .all(|byte| byte.is_ascii_alphanumeric() || b"_-".contains(&byte))
                    })
            })
    }
}

#[must_use]
pub fn online_embedding_capabilities() -> &'static OnlineEmbeddingCapabilityTable {
    static TABLE: OnceLock<OnlineEmbeddingCapabilityTable> = OnceLock::new();
    TABLE.get_or_init(|| {
        let table: OnlineEmbeddingCapabilityTable =
            serde_json::from_str(CATALOG).expect("bundled online embedding capability contract");
        assert!(table.valid(), "bundled online embedding capabilities");
        table
    })
}

#[must_use]
pub fn embedding_capability(
    provider: &str,
    model: &str,
) -> Option<&'static OnlineEmbeddingCapability> {
    online_embedding_capabilities()
        .models
        .iter()
        .find(|entry| entry.model == model && entry.providers.iter().any(|id| id == provider))
        .map(|entry| &entry.capability)
}

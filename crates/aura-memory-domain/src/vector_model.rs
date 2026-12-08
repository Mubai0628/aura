use aura_domain_common::EndpointId;
use schemars::JsonSchema;
use serde::{Deserialize, Serialize};

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorEndpoints {
    pub endpoints: Vec<VectorEndpoint>,
    pub issue: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorEndpoint {
    pub endpoint_id: EndpointId,
    pub provider: String,
    pub endpoint: String,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorModelsRequest {
    pub endpoint_id: EndpointId,
    #[serde(default)]
    #[schemars(length(min = 1, max = 256))]
    pub manual_model: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorModels {
    pub endpoint: VectorEndpoint,
    pub models: Vec<VectorModelChoice>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorModelChoice {
    pub model: String,
    pub default_dimensions: Option<u16>,
    pub dimensions_min: Option<u16>,
    pub dimensions_max: Option<u16>,
    pub dimensions_choices: Vec<u16>,
    pub calibration_key_prefix: String,
    pub calibrated_dimensions: Vec<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorProbeRequest {
    pub endpoint_id: EndpointId,
    #[schemars(length(min = 1, max = 256))]
    pub model: String,
    #[serde(default)]
    #[schemars(range(min = 1, max = 4096))]
    pub dimensions: Option<u16>,
}

#[derive(Clone, Debug, Serialize, Deserialize, JsonSchema)]
#[serde(deny_unknown_fields)]
pub struct VectorProbeResult {
    pub dimensions: u16,
    pub elapsed_ms: u64,
}

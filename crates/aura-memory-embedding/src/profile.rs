use crate::EmbeddingError;
use serde::{Deserialize, Serialize};

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Deserialize, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum SegmentAggregation {
    #[default]
    Maximum,
    MeanVector,
}

#[derive(Clone, Copy, Debug, PartialEq, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct HybridProfile {
    pub minimum_cosine: f32,
    pub rrf_k: usize,
    pub aggregation: SegmentAggregation,
}

impl HybridProfile {
    pub fn validate(self) -> Result<Self, EmbeddingError> {
        if !(0.0..=1.0).contains(&self.minimum_cosine) || !(1..=1_000).contains(&self.rrf_k) {
            return Err(EmbeddingError::Manifest);
        }
        Ok(self)
    }
}

impl Default for HybridProfile {
    fn default() -> Self {
        Self { minimum_cosine: 0.80, rrf_k: 60, aggregation: SegmentAggregation::Maximum }
    }
}

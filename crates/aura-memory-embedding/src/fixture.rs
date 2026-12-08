//! Explicitly supplied deterministic vectors for offline tests.
use crate::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingSource, EmbeddingSpace, EncodedInput,
    SpaceSpec,
};

pub struct DeterministicSource<F> {
    space: EmbeddingSpace,
    encoder: F,
}

impl<F> DeterministicSource<F> {
    pub fn new(
        revision: &str,
        dimensions: usize,
        max_input_bytes: usize,
        encoder: F,
    ) -> Result<Self, EmbeddingError> {
        let space = EmbeddingSpace::new(SpaceSpec {
            source: format!("fixture:{revision}"),
            model_files: Default::default(),
            tokenizer: "fixture:utf8".into(),
            query_prefix: String::new(),
            note_prefix: String::new(),
            pooling: "fixture".into(),
            normalization: "cosine".into(),
            dimensions,
            quantization: "none".into(),
            numeric_profile: "float32".into(),
            segment_strategy: "utf8-paragraph-without-managed-links-v2".into(),
            max_input_bytes,
            batch: 1,
            runtime_version: "fixture".into(),
            worker_version: None,
        })?;
        Ok(Self { space, encoder })
    }
}

impl<F> EmbeddingSource for DeterministicSource<F>
where
    F: Fn(EmbeddingInput<'_>) -> Result<Vec<f32>, EmbeddingError> + Send + Sync,
{
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let inputs = inputs
            .iter()
            .map(|&input| Ok(EncodedInput::whole(input, (self.encoder)(input)?)))
            .collect::<Result<Vec<_>, _>>()?;
        Ok(EmbeddingBatch { space_id: self.space.id().clone(), inputs })
    }
}

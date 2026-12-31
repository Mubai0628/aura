use super::{Split, StudyResult};
use aura_domain_common::{ContentHash, ContentHashAlgorithm};
use aura_memory::MemoryTestEmbeddingIdentity;
use aura_memory_embedding::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingSource, EmbeddingSpace, EncodedInput,
    SpaceSpec,
};
use serde::Deserialize;
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Mutex,
};

#[derive(Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Recording {
    pub schema_version: u32,
    pub input_version: String,
    pub split: Split,
    pub corpus_sha256: String,
    pub identity: MemoryTestEmbeddingIdentity,
    pub vectors: BTreeMap<String, Vec<f32>>,
}

pub(super) struct Replay {
    pub identity: MemoryTestEmbeddingIdentity,
    space: EmbeddingSpace,
    vectors: BTreeMap<String, Vec<f32>>,
    missing: Mutex<BTreeSet<String>>,
}

impl Replay {
    pub fn open(
        bytes: &[u8],
        split: Split,
        corpus_sha256: &str,
        expected_identity: Option<&MemoryTestEmbeddingIdentity>,
    ) -> StudyResult<Self> {
        let Recording {
            schema_version,
            input_version,
            split: recorded_split,
            corpus_sha256: recorded_corpus,
            identity,
            vectors,
        } = serde_json::from_slice(bytes)?;
        if schema_version != 1
            || split != recorded_split
            || corpus_sha256 != recorded_corpus
            || input_version != super::INPUT_VERSION
        {
            return Err("recording belongs to a different corpus or evaluation split".into());
        }
        if expected_identity.is_some_and(|expected| expected != &identity) {
            return Err(
                "recording does not match the frozen model, dimensions, endpoint or space".into()
            );
        }
        let dimensions = usize::from(identity.dimensions);
        if identity.catalog_provider_id.is_empty()
            || identity.catalog_model_id.is_empty()
            || identity.model.is_empty()
            || !matches!(
                identity.endpoint_fingerprint.algorithm,
                ContentHashAlgorithm::Blake3 | ContentHashAlgorithm::Sha256
            )
            || identity.space_id.algorithm != ContentHashAlgorithm::Sha256
        {
            return Err("recording is missing its verified online model identity".into());
        }
        let space = replay_space(
            usize::from(identity.max_input_bytes),
            dimensions,
            &identity.space_id.hex,
        )?;
        if vectors.is_empty()
            || vectors.iter().any(|(hash, vector)| {
                !ContentHash::is_valid_hex(hash)
                    || vector.len() != dimensions
                    || vector.iter().any(|value| !value.is_finite())
                    || vector.iter().all(|&value| value == 0.0)
            })
        {
            return Err("recording contains an invalid text digest or vector".into());
        }
        Ok(Self { identity, space, vectors, missing: Mutex::default() })
    }

    // Recall normally falls back to literal results on embedding errors. A study must fail instead.
    pub fn require_complete(&self) -> StudyResult<()> {
        let missing = self.missing.lock().expect("replay missing inputs");
        if missing.is_empty() {
            return Ok(());
        }
        Err(format!(
            "recording has no vector for SHA-256: {}",
            missing.iter().cloned().collect::<Vec<_>>().join(", ")
        )
        .into())
    }
}

impl EmbeddingSource for Replay {
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let mut encoded = Vec::with_capacity(inputs.len());
        for &input in inputs {
            let hash = input.revision().hex;
            let Some(vector) = self.vectors.get(&hash) else {
                self.missing.lock().expect("replay missing inputs").insert(hash);
                return Err(EmbeddingError::InvalidResponse);
            };
            if input.text.len() > self.space.spec().max_input_bytes {
                return Err(EmbeddingError::InputLimit);
            }
            encoded.push(EncodedInput::whole(input, vector.clone()));
        }
        Ok(EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded })
    }
}

pub(super) fn replay_space(
    max_input_bytes: usize,
    dimensions: usize,
    source: &str,
) -> Result<EmbeddingSpace, EmbeddingError> {
    if !(4..=16 * 1024).contains(&max_input_bytes) {
        return Err(EmbeddingError::InputLimit);
    }
    EmbeddingSpace::new(SpaceSpec {
        source: format!("offline-recording:{source}"),
        model_files: BTreeMap::new(),
        tokenizer: "pre-encoded".into(),
        query_prefix: String::new(),
        note_prefix: String::new(),
        pooling: "provider".into(),
        normalization: "cosine-at-search".into(),
        dimensions,
        quantization: "provider-opaque".into(),
        numeric_profile: "json-f32".into(),
        segment_strategy: "utf8-paragraph-v1".into(),
        max_input_bytes,
        batch: 1,
        runtime_version: "offline-recording-v1".into(),
        worker_version: None,
    })
}

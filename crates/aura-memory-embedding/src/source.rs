use aura_domain_common::{ContentHash, ContentHashAlgorithm};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

#[derive(Clone, Copy, Debug, PartialEq, Eq, thiserror::Error)]
pub enum EmbeddingError {
    #[error("memory.embedding_manifest_invalid")]
    Manifest,
    #[error("memory.embedding_download_failed")]
    Download,
    #[error("memory.embedding_install_integrity")]
    Integrity,
    #[error("memory.embedding_install_cancelled")]
    Cancelled,
    #[error("memory.embedding_install_busy")]
    Busy,
    #[error("memory.embedding_not_installed")]
    NotInstalled,
    #[error("memory.embedding_runtime_modified")]
    Modified,
    #[error("memory.embedding_load_failed")]
    Load,
    #[error("memory.embedding_timeout")]
    Timeout,
    #[error("memory.embedding_warmup_timeout")]
    WarmupTimeout,
    #[error("memory.embedding_worker_unverified")]
    WorkerUnverified,
    #[error("memory.embedding_crt_missing")]
    CrtMissing,
    #[error("memory.embedding_crt_unverified")]
    CrtUnverified,
    #[error("memory.embedding_crt_load_failed")]
    CrtLoad,
    #[error("memory.embedding_avx2_required")]
    UnsupportedCpu,
    #[error("memory.embedding_uncalibrated")]
    Uncalibrated,
    #[error("memory.embedding_online_failed")]
    Online,
    #[error("memory.embedding_credentials_withheld")]
    Credentials,
    #[error("memory.embedding_input_limit")]
    InputLimit,
    #[error("memory.embedding_index_pending")]
    Pending,
    #[error("memory.embedding_cache_failed")]
    Cache,
    #[error("memory.embedding_selection_changed")]
    SelectionChanged,
    #[error("memory.embedding_invalid_response")]
    InvalidResponse,
}

impl EmbeddingError {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Manifest => "memory.embedding_manifest_invalid",
            Self::Download => "memory.embedding_download_failed",
            Self::Integrity => "memory.embedding_install_integrity",
            Self::Cancelled => "memory.embedding_install_cancelled",
            Self::Busy => "memory.embedding_install_busy",
            Self::NotInstalled => "memory.embedding_not_installed",
            Self::Modified => "memory.embedding_runtime_modified",
            Self::Load => "memory.embedding_load_failed",
            Self::Timeout => "memory.embedding_timeout",
            Self::WarmupTimeout => "memory.embedding_warmup_timeout",
            Self::WorkerUnverified => "memory.embedding_worker_unverified",
            Self::CrtMissing => "memory.embedding_crt_missing",
            Self::CrtUnverified => "memory.embedding_crt_unverified",
            Self::CrtLoad => "memory.embedding_crt_load_failed",
            Self::UnsupportedCpu => "memory.embedding_avx2_required",
            Self::Uncalibrated => "memory.embedding_uncalibrated",
            Self::Online => "memory.embedding_online_failed",
            Self::Credentials => "memory.embedding_credentials_withheld",
            Self::InputLimit => "memory.embedding_input_limit",
            Self::Pending => "memory.embedding_index_pending",
            Self::Cache => "memory.embedding_cache_failed",
            Self::SelectionChanged => "memory.embedding_selection_changed",
            Self::InvalidResponse => "memory.embedding_invalid_response",
        }
    }
}

/// The remote source records the revision of the provider's model record in `source`.
/// Local sources also bind all model and tokenizer file digests.
#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct SpaceSpec {
    pub source: String,
    pub model_files: BTreeMap<String, ContentHash>,
    pub tokenizer: String,
    pub query_prefix: String,
    pub note_prefix: String,
    pub pooling: String,
    pub normalization: String,
    pub dimensions: usize,
    pub quantization: String,
    pub numeric_profile: String,
    pub segment_strategy: String,
    pub max_input_bytes: usize,
    pub batch: usize,
    pub runtime_version: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub worker_version: Option<String>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EmbeddingSpace {
    id: ContentHash,
    spec: SpaceSpec,
}

impl EmbeddingSpace {
    pub fn new(spec: SpaceSpec) -> Result<Self, EmbeddingError> {
        if spec.source.is_empty()
            || !(1..=2048).contains(&spec.batch)
            || !(1..=4096).contains(&spec.dimensions)
            || !(4..=64 * 1024).contains(&spec.max_input_bytes)
        {
            return Err(EmbeddingError::InvalidResponse);
        }
        let digest = aura_domain_common::jcs::canonical_sha256(&spec)
            .map_err(|_| EmbeddingError::InvalidResponse)?;
        let id = ContentHash::new(ContentHashAlgorithm::Sha256, digest.hex())
            .map_err(|_| EmbeddingError::InvalidResponse)?;
        Ok(Self { id, spec })
    }

    pub fn id(&self) -> &ContentHash {
        &self.id
    }

    pub fn spec(&self) -> &SpaceSpec {
        &self.spec
    }

    pub fn text(&self, input: EmbeddingInput<'_>) -> String {
        let prefix = match input.kind {
            EmbeddingKind::Query => &self.spec.query_prefix,
            EmbeddingKind::Note => &self.spec.note_prefix,
        };
        format!("{prefix}{}", input.text)
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum EmbeddingKind {
    Query,
    Note,
}

#[derive(Clone, Copy, Debug)]
pub struct EmbeddingInput<'a> {
    pub kind: EmbeddingKind,
    pub text: &'a str,
}

impl EmbeddingInput<'_> {
    pub fn revision(&self) -> ContentHash {
        ContentHash::sha256(self.text.as_bytes())
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq, Eq)]
#[serde(deny_unknown_fields)]
pub struct EncodedCoverage {
    pub start_byte: usize,
    pub end_byte: usize,
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EncodedInput {
    pub vector: Vec<f32>,
    pub input_revision: ContentHash,
    pub encoded_coverage: EncodedCoverage,
    pub truncated: bool,
}

impl EncodedInput {
    pub fn whole(input: EmbeddingInput<'_>, vector: Vec<f32>) -> Self {
        Self {
            vector,
            input_revision: input.revision(),
            encoded_coverage: EncodedCoverage { start_byte: 0, end_byte: input.text.len() },
            truncated: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize, PartialEq)]
#[serde(deny_unknown_fields)]
pub struct EmbeddingBatch {
    pub space_id: ContentHash,
    pub inputs: Vec<EncodedInput>,
}

/// Implementations run on blocking workers. They must bound wait time and report the actual
/// encoded bytes, including any truncation by the tokenizer.
/// Rechecks authorization of the material at the boundary where a queued send or retry runs.
#[derive(Clone, Default)]
pub struct EmbeddingGuard(
    Option<std::sync::Arc<dyn Fn() -> Result<(), EmbeddingError> + Send + Sync>>,
);

impl EmbeddingGuard {
    pub fn new(check: impl Fn() -> Result<(), EmbeddingError> + Send + Sync + 'static) -> Self {
        Self(Some(std::sync::Arc::new(check)))
    }

    pub fn check(&self) -> Result<(), EmbeddingError> {
        self.0.as_ref().map_or(Ok(()), |check| check())
    }
}

pub trait EmbeddingSource: Send + Sync {
    fn space(&self) -> &EmbeddingSpace;
    /// A readiness read that neither starts work nor consumes a warmup failure.
    fn ready_for_cache(&self) -> bool {
        true
    }

    /// Starts any prerequisite work and reports Pending until encoding can run.
    fn prepare(&self) -> Result<(), EmbeddingError> {
        Ok(())
    }
    /// Clears any delay after a failed warm-up on explicit user request.
    fn clear_backoff(&self) {}

    fn remote(&self) -> bool {
        false
    }

    fn encode_guarded(
        &self,
        inputs: &[EmbeddingInput<'_>],
        guard: EmbeddingGuard,
    ) -> Result<EmbeddingBatch, EmbeddingError> {
        guard.check()?;
        self.encode(inputs)
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError>;
}

pub fn validate_batch(
    space: &EmbeddingSpace,
    inputs: &[EmbeddingInput<'_>],
    batch: &EmbeddingBatch,
) -> Result<(), EmbeddingError> {
    if &batch.space_id != space.id() || inputs.len() != batch.inputs.len() {
        return Err(EmbeddingError::InvalidResponse);
    }
    for (input, response) in inputs.iter().zip(&batch.inputs) {
        let coverage = &response.encoded_coverage;
        if response.input_revision != input.revision()
            || coverage.start_byte != 0
            || !input.text.is_char_boundary(coverage.end_byte)
            || coverage.end_byte == 0
            || response.truncated != (coverage.end_byte < input.text.len())
            || response.vector.len() != space.spec.dimensions
            || response.vector.iter().any(|value| !value.is_finite())
            || response.vector.iter().all(|&value| value == 0.0)
        {
            return Err(EmbeddingError::InvalidResponse);
        }
    }
    Ok(())
}

pub fn split(text: &str, max_bytes: usize) -> impl Iterator<Item = &str> {
    let mut rest = text;
    let max_bytes = max_bytes.max(4);
    std::iter::from_fn(move || {
        if rest.is_empty() {
            return None;
        }
        let mut end = rest.len().min(max_bytes);
        while !rest.is_char_boundary(end) {
            end -= 1;
        }
        if end < rest.len()
            && let Some(paragraph) = rest[..end].rfind('\n')
            && paragraph + 1 >= end / 2
        {
            end = paragraph + 1;
        }
        let (segment, next) = rest.split_at(end);
        rest = next;
        Some(segment)
    })
}

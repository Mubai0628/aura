#![forbid(unsafe_code)]

mod io_runtime;
pub mod local;
mod online;
mod profile;
pub use profile::{HybridProfile, SegmentAggregation};
mod scheduler;

pub use io_runtime::{io_runtime, wait_for_io};
pub use online::{
    OnlineEmbeddingResponse, OnlineSource, embedding_request, embedding_response,
    parse_online_vector, reported_embedding_model,
};
mod source;

pub use scheduler::{EmbeddingScheduler, Priority};
pub use source::{
    EmbeddingBatch, EmbeddingError, EmbeddingGuard, EmbeddingInput, EmbeddingKind, EmbeddingSource,
    EmbeddingSpace, EncodedCoverage, EncodedInput, SpaceSpec, split, validate_batch,
};
#[cfg(any(test, feature = "test-fixtures"))]
pub mod fixture;

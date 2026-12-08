//! Derived semantic coverage. The Markdown and the lexical index remain authoritative.
#[cfg(feature = "memory-test-profile")]
mod association_recording;
#[cfg(feature = "memory-test-profile")]
pub use association_recording::record_association;
mod background;
mod canvas;
mod controls;
pub(crate) use canvas::{CanvasVectorSnapshot, canvas_vectors};
#[cfg(feature = "memory-test-profile")]
pub use controls::AssociationRecording;
pub use controls::{EmbeddingControls, OnlineVectorControls};
mod matrix;
mod update_hint;
pub(crate) use update_hint::encode_for_update;
mod rebuild;
mod recall;
mod store;

pub use aura_memory_embedding::{HybridProfile, SegmentAggregation};
pub(crate) use background::VaultVectors;
pub use background::{SelectedEmbedding, SemanticEngine};

pub(crate) use recall::{SemanticRecall, semantic_recall};
pub use recall::{VectorCacheRevision, vector_cache_revision};

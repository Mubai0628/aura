//! Independent, disposable per-Vault indexes. Core supplies a cache path outside
//! the Vault. No project discovery or cross-Vault query exists in this module,
//! and none of these tables is part of the shared V2 database.
mod cache;
mod canvas;
mod catalog;
mod field_search;
mod history;
mod index;
mod maintenance;
mod ranked;
mod reconcile;
mod relations;
mod search_index;
mod semantic;
mod standing;
mod structure;
mod term_frequency;

pub use aura_memory_domain::{MemorySearch, MemorySearchHit, MemorySearchResult};
pub use cache::CACHE_SCHEMA_VERSION;
pub use canvas::{CanvasChanges, CanvasSourceRow};
pub use catalog::{ActiveMemoryCatalogRow, HighPriorityPreferenceRow};
pub use index::{IndexedFile, IndexedFileStamp, MemoryIndex, VaultIndexStatus};
pub use ranked::RankedCandidate;
pub use reconcile::IndexedRevision;
pub use relations::{DanglingRelation, PartnerKind, RelatedNote};
pub use search_index::body_hash;
pub use standing::StandingPath;
pub use structure::IndexedStructuredNote;

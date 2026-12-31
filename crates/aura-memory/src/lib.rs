#![forbid(unsafe_code)]

//! File-authoritative, independent Vaults. All roots are explicit constructor
//! arguments. No environment lookup, profile fallback or global singleton.
pub use aura_memory_domain::*;
mod audit;
pub mod canvas;
#[cfg(test)]
mod canvas_contracts;
#[cfg(test)]
mod canvas_performance;
mod desktop;
mod display;
mod error;
mod events;
mod export;
mod forget;
mod forgotten;
mod host_load;
mod import;
mod index;
#[cfg(any(test, feature = "test-fixtures"))]
mod index_fixture;
mod index_sync;
mod journal;
mod maintenance;
mod maintenance_log;
mod maintenance_runs;
mod native_tools;
mod organized_turns;
mod provenance;
pub mod recall;
mod repair;
mod roots;
#[cfg(any(test, feature = "test-fixtures"))]
pub mod search_probe;
pub mod semantic;
mod service;
mod standing;
mod structure;
mod timeline;
pub use standing::{STANDING_BODY_MAX_BYTES, StandingContext, StandingMemory};
mod tools;
mod validation;
mod vault;
mod watcher;
mod writer;
pub use aura_persistence_v2::memory::{
    IndexedStructuredNote, MemorySearch, MemorySearchHit, MemorySearchResult, VaultIndexStatus,
};
pub use display::title as shown_title;
pub use error::{MemoryError, MemoryResult};
pub use events::ProjectEvent;
pub use import::{ModelImportItemOutcome, NextModelImportItem, StagedImportDocument};
#[cfg(any(test, feature = "test-fixtures"))]
pub use index_fixture::ReconcilePause;
pub use maintenance::{AppliedMemoryItem, AppliedMemoryKind, validate_maintenance_output};
pub use organized_turns::{ArchiveRunSources, OrganizedTurn};
pub use roots::VaultRoots;
pub use service::{MemoryService, MemoryWorkspace};
pub use validation::VaultValidation;
#[cfg(test)]
mod tests;
pub use vault::{MemoryRead, Vault};
pub use watcher::VaultWatcher;
pub use writer::{MemoryWrite, WriteActor};

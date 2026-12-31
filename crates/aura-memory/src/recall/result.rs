use crate::{MemoryError, MemoryScope, MemorySearchHit, Vault, semantic::VectorCacheRevision};
use aura_persistence_core::{PersistenceCoreError, SqliteFailureClass};
pub use aura_persistence_v2::memory::{PartnerKind, RelatedNote};

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum RecallFailureKind {
    Busy,
    Rebuilding,
    IndexNotReady,
    ReadFailed,
    Changed,
    ExpansionTimeout,
    Embedding(aura_memory_embedding::EmbeddingError),
}

impl RecallFailureKind {
    pub const fn code(self) -> &'static str {
        match self {
            Self::Busy => "memory.recall_busy",
            Self::Rebuilding => "memory.recall_rebuilding",
            Self::IndexNotReady => "memory.recall_index_not_ready",
            Self::ReadFailed => "memory.recall_read_failed",
            Self::Changed => "memory.recall_changed",
            Self::ExpansionTimeout => "memory.recall_expansion_timeout",
            Self::Embedding(error) => error.code(),
        }
    }
}

#[derive(Debug)]
pub struct RecallFailure {
    pub scope: MemoryScope,
    pub vault_id: Option<String>,
    pub kind: RecallFailureKind,
    pub(super) error: Option<MemoryError>,
}

impl RecallFailure {
    pub fn read(scope: MemoryScope, vault_id: Option<String>, error: MemoryError) -> Self {
        let kind = match &error {
            MemoryError::ReadBusy => RecallFailureKind::Busy,
            MemoryError::Store(PersistenceCoreError::Sqlite(error))
                if error.sqlite_error_code().and_then(SqliteFailureClass::of)
                    == Some(SqliteFailureClass::Busy) =>
            {
                RecallFailureKind::Busy
            }
            _ => RecallFailureKind::ReadFailed,
        };
        Self { scope, vault_id, kind, error: Some(error) }
    }

    pub(super) fn state(vault: &Vault, kind: RecallFailureKind) -> Self {
        Self {
            scope: vault.scope().scope(),
            vault_id: Some(vault.identity().into()),
            kind,
            error: None,
        }
    }
}

#[derive(Clone, Debug)]
pub struct RecallHit {
    pub vault_id: String,
    pub note: MemorySearchHit,
    pub semantic_similarity: Option<f32>,
    pub associated: bool,
}

#[derive(Clone, Debug)]
pub struct RecallPartners {
    pub vault_id: String,
    pub source_path: String,
    pub references: Vec<RelatedNote>,
}

#[derive(Debug, Default)]
pub struct RecallResult {
    /// Unique source revisions let history references share the direct hits' withholding count.
    pub withheld_revisions: std::collections::BTreeSet<String>,
    pub hits: Vec<RecallHit>,
    pub partners: Vec<RecallPartners>,
    pub incomplete: bool,
    pub semantic_requested: bool,
    pub vector_revision: Option<VectorCacheRevision>,
    /// The semantic candidate scan and rank fusion, excluding embedding inference.
    pub semantic_ranking_time: std::time::Duration,
    pub failures: Vec<RecallFailure>,
}

pub struct CachedRecall<'a> {
    pub hits: &'a [RecallHit],
    pub partners: &'a [RecallPartners],
    pub vectors: &'a VectorCacheRevision,
}

impl RecallResult {
    pub fn cached(&self) -> Option<CachedRecall<'_>> {
        Some(CachedRecall {
            hits: &self.hits,
            partners: &self.partners,
            vectors: self.vector_revision.as_ref()?,
        })
    }
}

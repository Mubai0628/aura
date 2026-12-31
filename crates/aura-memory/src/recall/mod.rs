mod association;
mod connection;
pub(crate) mod history;
mod intent;
mod maintenance;
mod pipeline;
mod result;
mod verify;

pub use association::{
    ASSOCIATION_MAX_CANDIDATES, ASSOCIATION_RECENT_ROUNDS, association_note_fragments,
    association_query, association_token_budget,
};
pub(crate) use connection::RecallReader;
pub use intent::DeliveryFocus;
pub use maintenance::{
    ActivePreferenceRule, MaintenanceCandidate, MaintenanceCatalogEntry, MaintenanceHitRef,
    MaintenanceNoteSnapshot,
};
#[cfg(feature = "test-fixtures")]
pub use pipeline::RecallTrial;
pub(crate) use pipeline::safe_tool_document;
pub use pipeline::{search, search_for_task};
pub use result::{
    CachedRecall, PartnerKind, RecallFailure, RecallFailureKind, RecallHit, RecallPartners,
    RecallResult,
};
pub(crate) use verify::{read_current_document, read_document_with};

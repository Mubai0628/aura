#[derive(Debug, thiserror::Error)]
pub enum MemoryError {
    #[error(
        "memory association control data could not be verified; check the data folder or restore its backup and retry"
    )]
    AssociationControl,
    #[error("saved canvas positions could not be read; restore the pin file and retry")]
    CanvasPositions,
    #[error("canvas session or graph version changed")]
    CanvasViewChanged,
    #[error("node no longer belongs to the current canvas view")]
    CanvasNodeGone,
    #[error("canvas Vault is busy, no position was saved")]
    CanvasBusy,
    #[error("canvas pin revision changed to {current_revision}")]
    CanvasPinConflict { current_revision: u64 },
    #[error("automatic canvas tag has expired; clear the filter or choose a current tag")]
    CanvasTagExpired { tag_id: String },
    #[error("{0}")]
    Format(#[from] aura_memory_domain::MemoryFormatError),
    #[error("{0}")]
    File(#[from] aura_fs_tools::vault::VaultFileError),
    #[error("memory index failed: {0}")]
    Store(#[from] aura_persistence_core::PersistenceCoreError),
    #[error("memory I/O failed: {0}")]
    Io(#[from] std::io::Error),
    #[error("memory not found or invalid")]
    NotFound,
    #[error("invalid memory request: {0}")]
    Invalid(&'static str),
    #[error("memory contains a secret-like value ({kind}); content was not written")]
    Secret { kind: &'static str },
    #[error("memory expected_hash conflict; current hash: {current_hash}")]
    Conflict { current_hash: String },
    #[error(
        "memory visibility changed; refresh the note and choose the action for its current state"
    )]
    ForgetState,
    #[error(
        "the previous state of this memory could not be verified; check the control record and retry"
    )]
    ForgetRecordInvalid,
    #[error("Vault capacity is 10,000 user notes; move notes out of this Vault and retry")]
    Capacity,
    #[error("memory watcher unavailable: {0}")]
    Watcher(String),
    #[error("memory read is busy; retry the recall")]
    ReadBusy,
    #[error("the Vault index is still synchronizing; retry the rebuild after it finishes")]
    RebuildBusy,
    #[error("an import source must be a local file or folder outside every Vault")]
    ImportLocation,
    #[error("the import selection exceeds the file, path, or byte limit")]
    ImportLimit,
    #[error("the import task is missing, finished, or has a different selection")]
    ImportState,
    #[error("memory writer requires reconciliation")]
    RecoveryRequired,
    /// The batch failed after it began changing files, and every file it had
    /// changed was restored and confirmed: nothing of it remains.
    #[error("memory write failed and every changed file was restored: {cause}")]
    RolledBack { cause: String },
}
pub type MemoryResult<T> = Result<T, MemoryError>;

impl MemoryError {
    pub fn kind(&self) -> &'static str {
        match self {
            Self::AssociationControl => "AssociationControl",
            Self::CanvasPositions => "CanvasPositions",
            Self::CanvasViewChanged => "CanvasViewChanged",
            Self::CanvasNodeGone => "CanvasNodeGone",
            Self::CanvasBusy => "CanvasBusy",
            Self::CanvasPinConflict { .. } => "CanvasPinConflict",
            Self::CanvasTagExpired { .. } => "CanvasTagExpired",
            Self::Format(_) => "Format",
            Self::File(_) => "File",
            Self::Store(_) => "Store",
            Self::Io(_) => "Io",
            Self::NotFound => "NotFound",
            Self::Invalid(_) => "Invalid",
            Self::Secret { .. } => "Secret",
            Self::Conflict { .. } => "Conflict",
            Self::ForgetState => "ForgetState",
            Self::ForgetRecordInvalid => "ForgetRecordInvalid",
            Self::Capacity => "Capacity",
            Self::Watcher(_) => "Watcher",
            Self::ReadBusy => "ReadBusy",
            Self::RebuildBusy => "RebuildBusy",
            Self::ImportLocation => "ImportLocation",
            Self::ImportLimit => "ImportLimit",
            Self::ImportState => "ImportState",
            Self::RecoveryRequired => "RecoveryRequired",
            Self::RolledBack { .. } => "RolledBack",
        }
    }

    /// The file is authoritative; a later metadata/index failure cannot prove
    /// the write did not occur. Only these cases preclude a surviving write.
    pub fn write_may_have_committed(&self) -> bool {
        !matches!(
            self,
            Self::Format(_)
                | Self::Secret { .. }
                | Self::Conflict { .. }
                | Self::Invalid(_)
                | Self::NotFound
                | Self::ForgetState
                | Self::CanvasPositions
                | Self::CanvasViewChanged
                | Self::CanvasNodeGone
                | Self::CanvasBusy
                | Self::CanvasPinConflict { .. }
                | Self::CanvasTagExpired { .. }
                | Self::AssociationControl
                | Self::ForgetRecordInvalid
                | Self::Capacity
                | Self::RebuildBusy
                | Self::ImportLocation
                | Self::ImportLimit
                | Self::ImportState
                | Self::RolledBack { .. }
                | Self::File(aura_fs_tools::vault::VaultFileError::Conflict { .. })
        )
    }
}

use crate::{MemoryError, MemoryResult, MemoryStatus, VaultScope};
use aura_domain_common::{MemoryId, UtcTimestamp, WorkspacePath};
use aura_fs_tools::vault::{VaultChange, VaultFileError, VaultFileSystem, VaultRead};
use serde::{Deserialize, Serialize};
use std::path::{Path, PathBuf};

/// Published from the same committed journal as the Markdown transition.
#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(crate) struct ForgetRecord {
    pub id: MemoryId,
    pub previous: MemoryStatus,
    pub after_hash: String,
    pub at: UtcTimestamp,
}

pub(crate) struct ForgetRecords(PathBuf);

impl ForgetRecords {
    pub fn new(cache: &Path, scope: VaultScope) -> Self {
        let owner = match scope {
            VaultScope::Global => "global".to_owned(),
            VaultScope::Project { workspace_id } => workspace_id.to_string(),
        };
        let controls = cache.parent().unwrap_or(cache).with_file_name("memory-association-control");
        Self(controls.join("forgotten-v1").join(owner))
    }

    fn read(fs: &VaultFileSystem, path: &WorkspacePath) -> MemoryResult<Option<VaultRead>> {
        match fs.read_bounded(path, 2048) {
            Ok(bytes) => Ok(Some(bytes)),
            Err(VaultFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }

    fn path(id: MemoryId) -> WorkspacePath {
        WorkspacePath::parse(format!("{id}.json")).expect("typed memory ID")
    }

    pub fn get(&self, id: MemoryId) -> MemoryResult<Option<ForgetRecord>> {
        let fs = VaultFileSystem::new(self.0.clone())?;
        let Some(read) = Self::read(&fs, &Self::path(id))? else { return Ok(None) };
        let record: ForgetRecord =
            serde_json::from_slice(&read.bytes).map_err(|_| MemoryError::ForgetRecordInvalid)?;
        if record.id != id
            || record.previous == MemoryStatus::Forgotten
            || !aura_domain_common::ContentHash::is_valid_hex(&record.after_hash)
        {
            return Err(MemoryError::ForgetRecordInvalid);
        }
        Ok(Some(record))
    }

    pub fn publish(&self, records: &[ForgetRecord]) -> MemoryResult<()> {
        if records.is_empty() {
            return Ok(());
        }
        let fs = VaultFileSystem::new(self.0.clone())?;
        for record in records {
            let path = Self::path(record.id);
            let previous = Self::read(&fs, &path)?;
            let bytes = serde_json::to_vec(record).map_err(|_| MemoryError::ForgetRecordInvalid)?;
            if previous.as_ref().is_some_and(|old| old.bytes == bytes) {
                continue;
            }
            fs.apply(&[VaultChange {
                path,
                expected_hash: previous.map(|old| old.hash),
                bytes: Some(bytes),
            }])?;
        }
        Ok(())
    }
}

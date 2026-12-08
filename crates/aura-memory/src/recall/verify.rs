use crate::{MemoryDocument, MemoryError, MemoryMetadata, MemoryResult, MemoryStatus, Vault};
use aura_domain_common::WorkspacePath;
use aura_fs_tools::vault::{VaultFileError, VaultRead};

pub(super) fn read_matching(
    vault: &Vault,
    path: &str,
    version: &str,
    include_inactive: bool,
) -> MemoryResult<Option<MemoryMetadata>> {
    Ok(read_document(vault, path, Some(version), include_inactive)?.map(|note| note.metadata))
}

pub(super) fn read_document(
    vault: &Vault,
    path: &str,
    version: Option<&str>,
    include_inactive: bool,
) -> MemoryResult<Option<MemoryDocument>> {
    read_document_with(vault, path, version, include_inactive, |path| vault.fs.read(path))
}

pub(super) fn read_document_with(
    vault: &Vault,
    path: &str,
    version: Option<&str>,
    include_inactive: bool,
    read: impl FnOnce(&WorkspacePath) -> Result<VaultRead, VaultFileError>,
) -> MemoryResult<Option<MemoryDocument>> {
    let path = WorkspacePath::parse(path).map_err(|_| MemoryError::Invalid("indexed path"))?;
    Ok(current_document(vault, version, || read(&path))?
        .and_then(|(_, note)| (include_inactive || active(note.metadata.status)).then_some(note)))
}

pub(crate) fn read_current_document(
    vault: &Vault,
    path: &WorkspacePath,
    expected_hash: Option<&str>,
) -> MemoryResult<Option<(String, MemoryDocument)>> {
    current_document(vault, expected_hash, || vault.fs.read(path))
}

fn current_document(
    vault: &Vault,
    expected_hash: Option<&str>,
    read: impl FnOnce() -> Result<VaultRead, VaultFileError>,
) -> MemoryResult<Option<(String, MemoryDocument)>> {
    vault.require_available()?;
    // The held file handle can verify content while the writer rebuilds SQLite.
    let read = match read() {
        Ok(read) => read,
        Err(VaultFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
            return Ok(None);
        }
        Err(error) => return Err(error.into()),
    };
    vault.require_available()?;
    if expected_hash.is_some_and(|expected| expected != read.hash) {
        return Ok(None);
    }
    let note = std::str::from_utf8(&read.bytes).ok().and_then(|text| crate::parse(text).ok());
    Ok(note
        .filter(|note| note.metadata.scope == vault.scope().scope())
        .map(|note| (read.hash, note)))
}

fn active(status: MemoryStatus) -> bool {
    matches!(status, MemoryStatus::Active | MemoryStatus::Conflicted)
}

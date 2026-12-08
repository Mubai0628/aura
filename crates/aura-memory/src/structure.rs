use crate::{IndexedStructuredNote, MemoryResult, Vault};
use aura_domain_common::MemoryId;

impl Vault {
    /// The cache can lag an external write or delete. A stale row cannot lend evidence.
    pub fn indexed_structure(&self, id: MemoryId) -> MemoryResult<Option<IndexedStructuredNote>> {
        let state = self.lock();
        self.require_available()?;
        let Some(row) = state.index.indexed_structure(id)? else {
            return Ok(None);
        };
        if row.vault_id != self.identity() || row.scope != self.scope() {
            return Ok(None);
        }
        let read = match state.fs.read(&row.path) {
            Ok(read) => read,
            Err(aura_fs_tools::vault::VaultFileError::Io(error))
                if error.kind() == std::io::ErrorKind::NotFound =>
            {
                return Ok(None);
            }
            Err(error) => return Err(error.into()),
        };
        Ok((read.hash == row.source_revision).then_some(row))
    }
}

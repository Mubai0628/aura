use crate::{MemoryInvalidFile, MemoryResult, MemoryValidation, Vault};
use aura_persistence_v2::memory::DanglingRelation;

#[derive(Debug)]
pub struct VaultValidation {
    pub files: MemoryValidation,
    pub dangling_relations: Vec<DanglingRelation>,
}

impl Vault {
    pub fn validation_report(&self) -> MemoryResult<MemoryValidation> {
        Ok(self.validation_details()?.files)
    }

    pub fn validation_details(&self) -> MemoryResult<VaultValidation> {
        self.reconcile()?;
        let state = self.lock();
        // Well-formed inactive files still count when validating the Vault.
        let files = MemoryValidation {
            valid: state.index.valid_file_count()?,
            invalid: state
                .index
                .invalid_files()?
                .into_iter()
                .map(|(path, reason)| MemoryInvalidFile { path, reason })
                .collect(),
            rebuilding: state.index.status()?.rebuilding,
        };
        Ok(VaultValidation { files, dangling_relations: state.index.dangling_relations()? })
    }
}

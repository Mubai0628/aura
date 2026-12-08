use super::{VaultFileError, VaultFileSystem, VaultRead, read_leaf, size_as_unsafe};
use aura_domain_common::WorkspacePath;
use aura_windows_platform::{VerifiedFile, hold_directory_chain};
use std::{collections::BTreeMap, io};

/// Reuses only held directories during one query. Each leaf is opened and hashed again.
pub struct VaultReadBatch<'a> {
    fs: &'a VaultFileSystem,
    directories: BTreeMap<String, Vec<VerifiedFile>>,
}

impl VaultFileSystem {
    pub fn read_batch(&self) -> VaultReadBatch<'_> {
        VaultReadBatch { fs: self, directories: BTreeMap::new() }
    }
}

impl VaultReadBatch<'_> {
    pub fn read(&mut self, path: &WorkspacePath) -> Result<VaultRead, VaultFileError> {
        if path.is_root() {
            return Err(VaultFileError::UnsafePath);
        }
        let (folder, leaf) = path.as_str().rsplit_once('/').unwrap_or(("", path.as_str()));
        if !self.directories.contains_key(folder) {
            // Bound open handles even when every hit comes from a different folder.
            if self.directories.len() == 8 {
                self.directories.clear();
            }
            let chain = hold_directory_chain(&self.fs.root().join(folder), false)?
                .ok_or_else(|| io::Error::from(io::ErrorKind::NotFound))?;
            let directory = chain.last().expect("held directory");
            // The volume-to-folder chain must resolve to the parent in the registered Vault.
            if directory.info().identity != self.fs.parents(path, false)?.parent().info().identity {
                return Err(VaultFileError::UnsafePath);
            }
            self.directories.insert(folder.to_owned(), chain);
        }
        let parent = self.directories[folder].last().expect("held directory");
        read_leaf(parent, leaf, self.fs.file_limit).map_err(size_as_unsafe)
    }
}

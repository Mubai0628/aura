use crate::MemoryResult;
use std::path::{Path, PathBuf};

/// Resolved once by process composition and then passed to all Memory services. Production
/// takes global memory's folder from `aura_data_location`; tests use `new` with TEMP paths.
#[derive(Clone, Debug)]
pub struct VaultRoots {
    pub global: PathBuf,
    pub cache: PathBuf,
}
impl VaultRoots {
    const PROJECT_DIRECTORY: &'static str = ".memories";

    pub fn new(global: PathBuf, cache: PathBuf) -> Self {
        Self { global, cache }
    }
    pub fn project(workspace: &Path) -> PathBuf {
        workspace.join(Self::PROJECT_DIRECTORY)
    }

    /// Classify canonical workspace-relative names when selecting context.
    /// Access to a file still requires the regular file and Vault checks.
    #[must_use]
    pub fn is_project_entry(path: &aura_domain_common::WorkspacePath) -> bool {
        path.as_str()
            .split('/')
            .next()
            .is_some_and(|first| first.eq_ignore_ascii_case(Self::PROJECT_DIRECTORY))
    }
}

pub(crate) fn normalize_root(root: &Path) -> MemoryResult<PathBuf> {
    // Check before canonicalizing: otherwise a junction would disappear into its target.
    aura_fs_tools::vault::VaultFileSystem::new(root.to_path_buf())?;
    let mut existing = root;
    while !existing.try_exists()? {
        existing = existing.parent().ok_or(crate::MemoryError::Invalid("Vault ancestor"))?;
    }
    let tail =
        root.strip_prefix(existing).map_err(|_| crate::MemoryError::Invalid("Vault root"))?;
    if tail.components().any(|c| !matches!(c, std::path::Component::Normal(_))) {
        return Err(crate::MemoryError::Invalid("Vault root components"));
    }
    let canonical = std::fs::canonicalize(existing)?;
    Ok(if tail.as_os_str().is_empty() { canonical } else { canonical.join(tail) })
}

use crate::{MemoryError, MemoryResult, Vault};
use aura_domain_common::WorkspacePath;
use std::collections::BTreeSet;

pub(crate) const CATEGORY: &str = "experience";

pub(crate) fn used_filenames(vault: &Vault) -> MemoryResult<BTreeSet<String>> {
    Ok(vault
        .lock()
        .index
        .files()?
        .into_iter()
        .filter_map(|(path, _)| {
            let (folder, name) = path.split_once('/')?;
            (folder.eq_ignore_ascii_case(CATEGORY) && !name.contains('/')).then(|| name.to_owned())
        })
        .collect())
}

pub(crate) fn native_path(
    title: &str,
    used: &BTreeSet<String>,
) -> MemoryResult<(String, WorkspacePath)> {
    let name = aura_memory_association_core::placement::filename(title, used);
    let path = WorkspacePath::parse(format!("{CATEGORY}/{name}"))
        .map_err(|_| MemoryError::Invalid("memory filename"))?;
    Ok((name, path))
}

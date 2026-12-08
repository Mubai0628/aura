use crate::{MemoryError, MemoryResult};
use aura_domain_common::WorkspacePath;
use aura_fs_tools::vault::{VaultChange, VaultFileError, VaultFileSystem, VaultRead};
use serde::{Serialize, de::DeserializeOwned};
use std::{
    io::{self, Write},
    path::Path,
};

pub(super) const MAX_DERIVED_BYTES: u64 = 64 * 1024 * 1024;

struct ControlFile {
    fs: VaultFileSystem,
    leaf: WorkspacePath,
    _directories: Vec<aura_windows_platform::VerifiedFile>,
}

fn location(path: &Path, create: bool) -> MemoryResult<Option<ControlFile>> {
    let parent = path.parent().ok_or(MemoryError::Invalid("canvas data parent"))?;
    let name = path
        .file_name()
        .and_then(|value| value.to_str())
        .ok_or(MemoryError::Invalid("canvas data file"))?;
    let leaf = WorkspacePath::parse(name).map_err(|_| MemoryError::AssociationControl)?;
    let Some(directories) = aura_windows_platform::hold_directory_chain(parent, create)
        .map_err(|_| MemoryError::AssociationControl)?
    else {
        return Ok(None);
    };
    let fs = VaultFileSystem::with_file_limit(parent.to_owned(), MAX_DERIVED_BYTES)
        .map_err(|_| MemoryError::AssociationControl)?;
    Ok(Some(ControlFile { fs, leaf, _directories: directories }))
}

fn optional(fs: &VaultFileSystem, leaf: &WorkspacePath) -> MemoryResult<Option<VaultRead>> {
    match fs.read_bounded(leaf, MAX_DERIVED_BYTES) {
        Ok(current) => Ok(Some(current)),
        Err(VaultFileError::Io(e)) if e.kind() == io::ErrorKind::NotFound => Ok(None),
        Err(_) => Err(MemoryError::AssociationControl),
    }
}

pub(crate) fn read<T: DeserializeOwned>(path: &Path) -> MemoryResult<Option<T>> {
    Ok(read_versioned(path)?.map(|(data, _)| data))
}

pub(super) fn read_versioned<T: DeserializeOwned>(
    path: &Path,
) -> MemoryResult<Option<(T, String)>> {
    let Some(file) = location(path, false)? else {
        return Ok(None);
    };
    optional(&file.fs, &file.leaf)?
        .map(|data| {
            serde_json::from_slice(&data.bytes)
                .map(|decoded| (decoded, data.hash))
                .map_err(|_| MemoryError::AssociationControl)
        })
        .transpose()
}

/// Disposable projections can be rebuilt if a valid checkpoint is unavailable.
pub(crate) fn load<T: DeserializeOwned>(path: &Path) -> Option<T> {
    read(path).ok().flatten()
}

pub(crate) fn save<T: Serialize>(path: &Path, data: &T) -> MemoryResult<()> {
    let file = location(path, true)?.ok_or(MemoryError::AssociationControl)?;
    let expected_hash = optional(&file.fs, &file.leaf)?.map(|read| read.hash);
    publish(file, expected_hash, data).map(|_| ())
}

pub(super) fn save_if_current<T: Serialize>(
    path: &Path,
    expected_hash: Option<String>,
    data: &T,
) -> MemoryResult<String> {
    let file = location(path, true)?.ok_or(MemoryError::AssociationControl)?;
    publish(file, expected_hash, data)
}

fn publish<T: Serialize>(
    file: ControlFile,
    expected_hash: Option<String>,
    data: &T,
) -> MemoryResult<String> {
    let mut bytes = BoundedBytes(Vec::new());
    serde_json::to_writer(&mut bytes, data).map_err(|_| MemoryError::AssociationControl)?;
    let hash = blake3::hash(&bytes.0).to_hex().to_string();
    file.fs.apply(&[VaultChange { path: file.leaf, bytes: Some(bytes.0), expected_hash }])?;
    Ok(hash)
}

struct BoundedBytes(Vec<u8>);

impl Write for BoundedBytes {
    fn write(&mut self, bytes: &[u8]) -> io::Result<usize> {
        if bytes.len() > (MAX_DERIVED_BYTES as usize).saturating_sub(self.0.len()) {
            return Err(io::Error::other("canvas data exceeds its size limit"));
        }
        self.0.extend_from_slice(bytes);
        Ok(bytes.len())
    }

    fn flush(&mut self) -> io::Result<()> {
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    #[test]
    fn a_control_file_requires_one_ordinary_file_identity_to_read_or_replace() {
        let temp = tempfile::tempdir().expect("isolated control state");
        let path = temp.path().join("pins.json");
        let second = temp.path().join("duplicate.json");
        fs::write(&path, b"7").expect("ordinary record");
        fs::hard_link(&path, &second).expect("two names inside the fixture");
        assert!(load::<u32>(&path).is_none());
        assert!(save(&path, &8).is_err());
        assert_eq!(fs::read(&second).expect("original data"), b"7");
    }

    #[test]
    fn a_valid_control_file_can_exceed_a_markdown_note_in_size() {
        let temp = tempfile::tempdir().expect("isolated control state");
        let path = temp.path().join("state").join("rows.json");
        let value = "x".repeat(1_200_000);
        save(&path, &value).expect("bounded control data");
        assert_eq!(load::<String>(&path).as_ref(), Some(&value));
    }
    #[test]
    fn control_publication_keeps_the_data_directory_bound_during_serialization() {
        struct DuringWrite<'a>(&'a Path);
        impl Serialize for DuringWrite<'_> {
            fn serialize<S: serde::Serializer>(&self, serializer: S) -> Result<S::Ok, S::Error> {
                assert!(
                    fs::rename(self.0, self.0.with_file_name("moved")).is_err(),
                    "the control directory must remain bound until publication finishes"
                );
                serializer.serialize_u32(5)
            }
        }
        let temp = tempfile::tempdir().expect("isolated control data");
        let directory = temp.path().join("controls");
        fs::create_dir_all(directory.join("global")).expect("fixture directories");
        let file = directory.join("global/record.json");
        save(&file, &DuringWrite(&directory)).expect("publish to bound directory");
        assert_eq!(read::<u32>(&file).expect("read verified record"), Some(5));
        fs::rename(&directory, temp.path().join("after-write")).expect("binding released");
    }
}

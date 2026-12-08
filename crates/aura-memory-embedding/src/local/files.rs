use super::manifest::{ModelFile, ModelPackage};
use crate::EmbeddingError;
use sha2::{Digest, Sha256};
use std::{
    collections::BTreeSet,
    fs,
    io::{BufReader, Read},
    path::{Path, PathBuf},
};

pub(super) fn verify(root: &Path, package: &ModelPackage) -> Result<(), EmbeddingError> {
    verified_files(root, package).map(drop)
}

pub(super) fn verified_files(
    root: &Path,
    package: &ModelPackage,
) -> Result<Vec<fs::File>, EmbeddingError> {
    let root = checked_directory(root)?;
    inventory(&root, package)?;
    package
        .files
        .iter()
        .map(|entry| {
            let path = checked_file(&root, entry)?;
            let before = stamp(&path, entry)?;
            let mut reader = BufReader::new(open_read_pinned(&path).map_err(modified)?);
            let mut digest = Sha256::new();
            let mut buffer = vec![0_u8; 64 * 1024];
            loop {
                let length = reader.read(&mut buffer).map_err(modified)?;
                if length == 0 {
                    break;
                }
                digest.update(&buffer[..length]);
            }
            if format!("{:x}", digest.finalize()) != entry.sha256.hex
                || stamp(&path, entry)? != before
            {
                return Err(EmbeddingError::Modified);
            }
            Ok(reader.into_inner())
        })
        .collect()
}

fn inventory(root: &Path, package: &ModelPackage) -> Result<(), EmbeddingError> {
    let entries = package
        .files
        .iter()
        .map(|entry| {
            entry.path.as_str().split('/').fold(root.to_path_buf(), |path, step| path.join(step))
        })
        .collect::<BTreeSet<_>>();
    let allowed_dirs =
        entries.iter().flat_map(|path| path.ancestors().skip(1)).collect::<BTreeSet<_>>();
    let mut dirs = vec![root.to_path_buf()];
    while let Some(dir) = dirs.pop() {
        for entry in fs::read_dir(dir).map_err(modified)? {
            let entry = entry.map_err(modified)?;
            let path = entry.path();
            let meta = fs::symlink_metadata(&path).map_err(modified)?;
            if unsafe_entry(&meta) {
                return Err(EmbeddingError::Modified);
            }
            if meta.is_dir() && allowed_dirs.contains(path.as_path()) {
                dirs.push(path);
            } else if !meta.is_file()
                || (!entries.contains(&path) && path != root.join("installation.json"))
            {
                return Err(EmbeddingError::Modified);
            }
        }
    }
    Ok(())
}

pub(super) type FileStamp = std::time::SystemTime;

fn stamp(path: &Path, entry: &ModelFile) -> Result<FileStamp, EmbeddingError> {
    let metadata = fs::symlink_metadata(path).map_err(modified)?;
    if unsafe_entry(&metadata) || !metadata.is_file() || metadata.len() != entry.bytes {
        return Err(EmbeddingError::Modified);
    }
    metadata.modified().map_err(modified)
}

fn checked_file(root: &Path, entry: &ModelFile) -> Result<PathBuf, EmbeddingError> {
    let path =
        entry.path.as_str().split('/').fold(root.to_path_buf(), |path, step| path.join(step));
    let actual = fs::canonicalize(&path).map_err(modified)?;
    if actual != path || !actual.starts_with(root) {
        return Err(EmbeddingError::Modified);
    }
    for parent in path.ancestors().skip(1).take_while(|parent| *parent != root) {
        let metadata = fs::symlink_metadata(parent).map_err(modified)?;
        if unsafe_entry(&metadata) || !metadata.is_dir() {
            return Err(EmbeddingError::Modified);
        }
    }
    Ok(path)
}

pub(super) fn checked_directory(path: &Path) -> Result<PathBuf, EmbeddingError> {
    let metadata = fs::symlink_metadata(path).map_err(modified)?;
    if unsafe_entry(&metadata) || !metadata.is_dir() {
        return Err(EmbeddingError::Modified);
    }
    let parent = path.parent().ok_or(EmbeddingError::Modified)?;
    let leaf = path.file_name().ok_or(EmbeddingError::Modified)?;
    let resolved = fs::canonicalize(path).map_err(modified)?;
    if resolved != fs::canonicalize(parent).map_err(modified)?.join(leaf) {
        return Err(EmbeddingError::Modified);
    }
    Ok(resolved)
}

pub(super) fn remove_owned(parent: &Path, path: &Path) -> Result<(), EmbeddingError> {
    if !path.try_exists().map_err(modified)? {
        return Ok(());
    }
    let resolved = checked_directory(path)?;
    if resolved.parent() != Some(checked_directory(parent)?.as_path()) {
        return Err(EmbeddingError::Modified);
    }
    fs::remove_dir_all(resolved).map_err(modified)
}

pub(super) fn unsafe_entry(metadata: &fs::Metadata) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const REPARSE_POINT: u32 = 0x400;
        metadata.file_attributes() & REPARSE_POINT != 0
    }
    #[cfg(not(windows))]
    metadata.file_type().is_symlink()
}

pub(super) fn open_read_pinned(path: &Path) -> std::io::Result<fs::File> {
    let mut options = fs::OpenOptions::new();
    options.read(true);
    #[cfg(windows)]
    {
        use std::os::windows::fs::OpenOptionsExt;
        const FILE_SHARE_READ: u32 = 1;
        options.share_mode(FILE_SHARE_READ);
    }
    options.open(path)
}

fn modified(_: std::io::Error) -> EmbeddingError {
    EmbeddingError::Modified
}

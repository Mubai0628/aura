use super::manifest::{ArchiveMember, ModelFile};
use crate::EmbeddingError;
use sha2::{Digest, Sha256};
use std::{
    fs::{File, OpenOptions},
    io::{Read, Write},
    path::Path,
};
use tokio::sync::watch;

pub(super) fn extract(
    archive_path: &Path,
    spec: &ArchiveMember,
    output: &Path,
    entry: &ModelFile,
    cancelled: &watch::Receiver<bool>,
) -> Result<(), EmbeddingError> {
    let mut archive =
        zip::ZipArchive::new(File::open(archive_path).map_err(integrity)?).map_err(integrity)?;
    if archive.len() > 16_384 {
        return Err(EmbeddingError::Integrity);
    }
    let member = spec.member.as_str();
    let mut found = None;
    for index in 0..archive.len() {
        let candidate = archive.by_index_raw(index).map_err(integrity)?;
        if candidate.name() == member && found.replace(index).is_some() {
            return Err(EmbeddingError::Integrity);
        }
    }
    let mut file = archive.by_index(found.ok_or(EmbeddingError::Integrity)?).map_err(integrity)?;
    if !file.is_file()
        || file.is_symlink()
        || file.enclosed_name().as_deref() != Some(Path::new(member))
        || file.size() != entry.bytes
    {
        return Err(EmbeddingError::Integrity);
    }
    let mut output =
        OpenOptions::new().create_new(true).write(true).open(output).map_err(integrity)?;
    let mut digest = Sha256::new();
    let mut written = 0;
    let mut buffer = vec![0; 64 * 1024];
    loop {
        if *cancelled.borrow() {
            return Err(EmbeddingError::Cancelled);
        }
        let read = file.read(&mut buffer).map_err(integrity)?;
        if read == 0 {
            break;
        }
        written += read as u64;
        if written > entry.bytes {
            return Err(EmbeddingError::Integrity);
        }
        digest.update(&buffer[..read]);
        output.write_all(&buffer[..read]).map_err(integrity)?;
    }
    if written != entry.bytes || format!("{:x}", digest.finalize()) != entry.sha256.hex {
        return Err(EmbeddingError::Integrity);
    }
    output.sync_all().map_err(integrity)
}

fn integrity<E>(_: E) -> EmbeddingError {
    EmbeddingError::Integrity
}

pub(super) fn verify_signature(path: &Path, entry: &ModelFile) -> Result<(), EmbeddingError> {
    if entry.authenticode {
        let file = super::files::open_read_pinned(path).map_err(integrity)?;
        aura_windows_platform::authenticode::verify(path, &file).map_err(integrity)?;
    }
    Ok(())
}

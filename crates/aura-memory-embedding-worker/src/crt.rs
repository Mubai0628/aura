#[cfg(windows)]
use aura_memory_domain::embedding_worker::{CRT_LIBRARIES, StartupFailureKind};
#[cfg(windows)]
use sha2::{Digest, Sha256};
#[cfg(windows)]
use std::{
    fs::{self, File, OpenOptions},
    io,
    os::windows::fs::{MetadataExt, OpenOptionsExt},
    path::Path,
};

#[cfg(windows)]
pub(super) fn preload(root: &Path, hashes: &[String; 4]) -> Result<Vec<File>, StartupFailureKind> {
    let root = root.canonicalize().map_err(|_| StartupFailureKind::CrtMissing)?;
    let pinned = CRT_LIBRARIES
        .iter()
        .zip(hashes)
        .map(|(name, expected)| {
            let path = root.join(name);
            let meta = fs::symlink_metadata(&path).map_err(|error| {
                if error.kind() == io::ErrorKind::NotFound {
                    StartupFailureKind::CrtMissing
                } else {
                    StartupFailureKind::CrtUnverified
                }
            })?;
            if !meta.is_file() || meta.file_attributes() & 0x400 != 0 {
                return Err(StartupFailureKind::CrtUnverified);
            }
            let mut file = OpenOptions::new()
                .read(true)
                .share_mode(1)
                // Refuse a reparse point introduced between the metadata read and the open.
                .custom_flags(0x0020_0000)
                .open(&path)
                .map_err(|_| StartupFailureKind::CrtUnverified)?;
            if file.metadata().map_err(|_| StartupFailureKind::CrtUnverified)?.file_attributes()
                & 0x400
                != 0
                || path.canonicalize().map_err(|_| StartupFailureKind::CrtUnverified)? != path
            {
                return Err(StartupFailureKind::CrtUnverified);
            }
            let mut digest = Sha256::new();
            io::copy(&mut file, &mut digest).map_err(|_| StartupFailureKind::CrtUnverified)?;
            if format!("{:x}", digest.finalize()) != *expected {
                return Err(StartupFailureKind::CrtUnverified);
            }
            Ok((path, file))
        })
        .collect::<Result<Vec<_>, _>>()?;
    // Verify the complete set before Windows can run any of its initializers.
    for (path, _) in &pinned {
        super::loader::load_absolute(path).map_err(|_| StartupFailureKind::CrtLoad)?;
    }
    Ok(pinned.into_iter().map(|(_, file)| file).collect())
}

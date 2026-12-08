//! Holds ordinary directories from the volume root to the requested folder during a publication.
use crate::{
    HandlePublishError, VerifiedFile, final_path_within, handle_bound_create_directory,
    path::open_native_with_desired_access, volume_root_of,
};
use std::{
    io,
    path::{Component, Path},
};
use windows_sys::Win32::Storage::FileSystem::{
    FILE_READ_ATTRIBUTES, FILE_SHARE_READ, FILE_SHARE_WRITE, FILE_TRAVERSE,
};

fn open_directory(path: &Path) -> io::Result<VerifiedFile> {
    // Attribute-only handles do not participate in Windows delete-sharing checks.
    let held = open_native_with_desired_access(
        path,
        FILE_TRAVERSE | FILE_READ_ATTRIBUTES,
        false,
        // Publishing a child requires write sharing on its directory, but never delete sharing.
        FILE_SHARE_READ | FILE_SHARE_WRITE,
    )?;
    if !held.info().is_directory || held.info().is_reparse_point {
        return Err(io::Error::other("directory is not an ordinary folder"));
    }
    Ok(held)
}

pub fn hold_directory_chain(
    path: &Path,
    create_missing: bool,
) -> Result<Option<Vec<VerifiedFile>>, HandlePublishError> {
    let root = volume_root_of(path)
        .filter(|root| root.is_absolute())
        .ok_or(HandlePublishError::InvalidFileName)?;
    let relative = path.strip_prefix(&root).map_err(|_| HandlePublishError::InvalidFileName)?;
    let mut chain = vec![open_directory(&root)?];
    for component in relative.components() {
        let Component::Normal(name) = component else {
            return Err(HandlePublishError::InvalidFileName);
        };
        let parent = chain.last().expect("volume root");
        let target = parent.info().final_path.join(name);
        let child = match open_directory(&target) {
            Ok(held) => held,
            Err(error) if error.kind() == io::ErrorKind::NotFound => {
                if !create_missing {
                    return Ok(None);
                }
                let created = match handle_bound_create_directory(parent, name) {
                    Ok(receipt) => Some(receipt),
                    Err(HandlePublishError::Windows(e))
                        if e.kind() == io::ErrorKind::AlreadyExists =>
                    {
                        None
                    }
                    Err(error) => return Err(error),
                };
                let held = open_directory(&target)?;
                if created
                    .as_ref()
                    .is_some_and(|receipt| receipt.info().identity != held.info().identity)
                {
                    return Err(HandlePublishError::TargetIdentityChanged);
                }
                held
            }
            Err(error) => return Err(error.into()),
        };
        if !final_path_within(parent.info(), child.info())
            || child.info().identity.volume_serial_number
                != parent.info().identity.volume_serial_number
        {
            return Err(HandlePublishError::ParentIdentityChanged);
        }
        chain.push(child);
    }
    Ok(Some(chain))
}

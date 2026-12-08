use crate::{VerifiedFile, open_held_for_move, path::open_native_with_desired_access};
use std::{io, path::Path};
use windows_sys::Win32::Storage::FileSystem::{DELETE, FILE_READ_ATTRIBUTES, FILE_SHARE_READ};

/// Opens an ordinary recovery candidate without following the leaf. A file with unreadable
/// contents can still be preserved by a caller that has delete and attribute access.
pub fn open_held_for_recovery(path: &Path) -> io::Result<VerifiedFile> {
    match open_held_for_move(path) {
        Err(error) if error.kind() == io::ErrorKind::PermissionDenied => {
            open_native_with_desired_access(
                path,
                DELETE | FILE_READ_ATTRIBUTES,
                false,
                FILE_SHARE_READ,
            )
        }
        other => other,
    }
}

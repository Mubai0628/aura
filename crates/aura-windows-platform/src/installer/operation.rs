//! One kernel object per installed location, shared by the user's sessions. The first handle
//! reserves the name. There is no file to leave behind after a crash or copy during relocation.
use super::wide_null;
use crate::{credential_lock::MUTEX_USE, handle::OwnedHandle, security::ObjectSecurityDescriptor};
use sha2::{Digest, Sha256};
use std::{io, path::Path};
use windows_sys::Win32::{
    Foundation::{ERROR_ALREADY_EXISTS, GetLastError, SetLastError},
    System::Threading::CreateMutexExW,
};

pub struct InstallationGuard {
    _handle: OwnedHandle,
}

pub fn reserve_installation(root: &Path) -> io::Result<InstallationGuard> {
    let root = std::path::absolute(root)?;
    let ancestor = root
        .ancestors()
        .find(|path| path.is_dir())
        .ok_or_else(|| io::Error::other("无法确定安装目录所在的磁盘。"))?;
    let canonical =
        dunce::canonicalize(ancestor)?.join(root.strip_prefix(ancestor).map_err(io::Error::other)?);
    let key = canonical.to_string_lossy().trim_end_matches(['\\', '/']).to_lowercase();
    let user = crate::security::current_user_sid_string()?;
    let hash = Sha256::digest(format!("{user}/{key}").as_bytes());
    let name = wide_null(&format!(r"Global\Aura.Setup.{hash:x}"));
    let mut security = ObjectSecurityDescriptor::for_credential_lock(&user)?;
    // SAFETY: the name is terminated, the descriptor lives through the call and the returned
    // handle is owned immediately. Ownership of the mutex is never requested or transferred.
    let (raw, error) = unsafe {
        SetLastError(0);
        let handle = CreateMutexExW(security.attributes_ptr().cast(), name.as_ptr(), 0, MUTEX_USE);
        (handle, GetLastError())
    };
    if raw.is_null() {
        return Err(io::Error::from_raw_os_error(error as i32));
    }
    let handle = OwnedHandle::from_raw(raw)?;
    if error == ERROR_ALREADY_EXISTS {
        return Err(io::Error::new(
            io::ErrorKind::WouldBlock,
            "这个安装位置正在启动、安装或移动。请等待操作结束后重试。",
        ));
    }
    Ok(InstallationGuard { _handle: handle })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn installer_exit_reserves_a_target_before_it_exists_and_does_not_block_a_second_root() {
        let parent = tempfile::tempdir().expect("isolated roots");
        let first = parent.path().join("first");
        let reserved = reserve_installation(&first).expect("reserve");
        std::fs::create_dir(&first).expect("create");
        assert!(reserve_installation(&first).is_err());
        let _other = reserve_installation(&parent.path().join("second")).expect("independent");
        drop(reserved);
        assert!(reserve_installation(&first).is_ok());
    }
}

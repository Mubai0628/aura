//! Verify a pinned release asset using Windows Authenticode without certificate downloads.
use std::{fs::File, io, path::Path};

#[cfg(windows)]
pub fn verify(path: &Path, file: &File) -> io::Result<()> {
    use std::{
        mem::size_of,
        os::windows::{ffi::OsStrExt, io::AsRawHandle},
    };
    use windows_sys::Win32::{
        Foundation::{HWND, INVALID_HANDLE_VALUE},
        Security::WinTrust::{
            WINTRUST_ACTION_GENERIC_VERIFY_V2, WINTRUST_DATA, WINTRUST_DATA_0, WINTRUST_FILE_INFO,
            WTD_CACHE_ONLY_URL_RETRIEVAL, WTD_CHOICE_FILE, WTD_REVOKE_NONE, WTD_STATEACTION_CLOSE,
            WTD_STATEACTION_VERIFY, WTD_UI_NONE, WinVerifyTrustEx,
        },
    };
    let name: Vec<u16> = path.as_os_str().encode_wide().chain([0]).collect();
    let mut subject = WINTRUST_FILE_INFO {
        cbStruct: size_of::<WINTRUST_FILE_INFO>() as u32,
        pcwszFilePath: name.as_ptr(),
        hFile: file.as_raw_handle(),
        pgKnownSubject: std::ptr::null_mut(),
    };
    let mut trust = WINTRUST_DATA {
        cbStruct: size_of::<WINTRUST_DATA>() as u32,
        dwUIChoice: WTD_UI_NONE,
        fdwRevocationChecks: WTD_REVOKE_NONE,
        dwUnionChoice: WTD_CHOICE_FILE,
        Anonymous: WINTRUST_DATA_0 { pFile: &mut subject },
        dwStateAction: WTD_STATEACTION_VERIFY,
        dwProvFlags: WTD_CACHE_ONLY_URL_RETRIEVAL,
        ..Default::default()
    };
    let mut policy = WINTRUST_ACTION_GENERIC_VERIFY_V2;
    // SAFETY: the path, file handle and policy data stay live until the corresponding close.
    let status = unsafe { WinVerifyTrustEx(INVALID_HANDLE_VALUE as HWND, &mut policy, &mut trust) };
    trust.dwStateAction = WTD_STATEACTION_CLOSE;
    let _ = unsafe { WinVerifyTrustEx(INVALID_HANDLE_VALUE as HWND, &mut policy, &mut trust) };
    if status == 0 {
        Ok(())
    } else {
        Err(io::Error::other(format!("untrusted Authenticode signature: {status:#x}")))
    }
}

#[cfg(not(windows))]
pub fn verify(_path: &Path, _file: &File) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

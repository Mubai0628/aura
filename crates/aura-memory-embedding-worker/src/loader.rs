use aura_memory_domain::embedding_worker::StartupFailureKind;
use std::{fs::File, io, path::Path};

pub(crate) fn preload(root: &Path, hashes: &[String; 4]) -> Result<Vec<File>, StartupFailureKind> {
    restrict_dll_search().map_err(|_| StartupFailureKind::CrtLoad)?;
    #[cfg(windows)]
    {
        crate::crt::preload(root, hashes)
    }
    #[cfg(not(windows))]
    {
        let _ = (root, hashes);
        Err(StartupFailureKind::CrtLoad)
    }
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(crate) fn initialize(path: &Path) -> io::Result<()> {
    use ort::sys::OrtApiBase;
    use windows_sys::Win32::System::LibraryLoader::GetProcAddress;

    // The dynamic ort initializer constructs its own errors with the API it is trying
    // to initialize. Resolve the API ourselves so a malformed DLL can fail normally.
    let module = load_absolute(path)?;
    // SAFETY: the module is loaded from the pinned path and remains live until this process
    // exits. The named export has the ONNX Runtime C ABI and supplies the versioned API table.
    let api = unsafe {
        let address = GetProcAddress(module, c"OrtGetApiBase".as_ptr().cast())
            .ok_or_else(io::Error::last_os_error)?;
        let get: unsafe extern "system" fn() -> *const OrtApiBase = std::mem::transmute(address);
        let base = get().as_ref().ok_or(io::ErrorKind::InvalidData)?;
        let api = (base.GetApi)(ort::MINOR_VERSION);
        if api.is_null() {
            return Err(io::ErrorKind::InvalidData.into());
        }
        // OrtApi is a C table of function pointers. Copy the table while the DLL stays loaded.
        api.read()
    };
    if !ort::set_api(api) || !ort::init().with_telemetry(false).commit() {
        return Err(io::Error::other("ORT was already initialized"));
    }
    Ok(())
}

#[cfg(not(windows))]
pub(crate) fn initialize(_: &Path) -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

#[cfg(windows)]
#[allow(unsafe_code)]
pub(super) fn load_absolute(path: &Path) -> io::Result<windows_sys::Win32::Foundation::HMODULE> {
    use std::{
        ffi::OsString,
        os::windows::ffi::{OsStrExt, OsStringExt},
        path::PathBuf,
        ptr,
    };
    use windows_sys::Win32::System::LibraryLoader::{
        GetModuleFileNameW, GetModuleHandleW, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    if !path.is_absolute() {
        return Err(io::ErrorKind::InvalidInput.into());
    }
    let path = path.canonicalize()?;
    let wide: Vec<_> = path.as_os_str().encode_wide().chain([0]).collect();
    let name: Vec<_> =
        path.file_name().ok_or(io::ErrorKind::InvalidInput)?.encode_wide().chain([0]).collect();
    // SAFETY: Core or the CRT verifier pinned the expected bytes. Both strings are
    // NUL-terminated and live across the calls. Refuse any existing module of the same name.
    let module = unsafe {
        if !GetModuleHandleW(name.as_ptr()).is_null() {
            return Err(io::Error::other("a module with this name was already loaded"));
        }
        LoadLibraryExW(wide.as_ptr(), ptr::null_mut(), LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    if module.is_null() {
        return Err(io::Error::last_os_error());
    }
    let mut actual = vec![0_u16; 32768];
    // SAFETY: actual is a writable buffer with the supplied length.
    let count =
        unsafe { GetModuleFileNameW(module, actual.as_mut_ptr(), actual.len() as u32) } as usize;
    if count == 0
        || count >= actual.len()
        || PathBuf::from(OsString::from_wide(&actual[..count])).canonicalize()? != path
    {
        return Err(io::Error::other("Windows loaded a different module path"));
    }
    Ok(module)
}

#[cfg(all(test, windows))]
#[test]
fn a_malformed_onnx_runtime_returns_a_loader_error() {
    restrict_dll_search().expect("restrict Windows loader search");
    let temp = tempfile::tempdir().expect("isolated runtime");
    let runtime = temp.path().join("onnxruntime.dll");
    std::fs::write(&runtime, b"synthetic malformed DLL").expect("write malformed library");
    assert!(initialize(&runtime).is_err());
}

#[cfg(windows)]
#[allow(unsafe_code)]
fn restrict_dll_search() -> io::Result<()> {
    use windows_sys::Win32::System::{
        Diagnostics::Debug::{
            GetErrorMode, SEM_FAILCRITICALERRORS, SEM_NOGPFAULTERRORBOX, SetErrorMode,
        },
        LibraryLoader::{LOAD_LIBRARY_SEARCH_SYSTEM32, SetDefaultDllDirectories},
    };
    // SAFETY: only this worker's process settings change. Loader failures must settle on
    // stdio instead of opening a Windows error dialog, and implicit loads use only System32.
    let restricted = unsafe {
        SetErrorMode(GetErrorMode() | SEM_FAILCRITICALERRORS | SEM_NOGPFAULTERRORBOX);
        SetDefaultDllDirectories(LOAD_LIBRARY_SEARCH_SYSTEM32)
    };
    if restricted == 0 {
        return Err(io::Error::last_os_error());
    }
    Ok(())
}

#[cfg(not(windows))]
fn restrict_dll_search() -> io::Result<()> {
    Err(io::ErrorKind::Unsupported.into())
}

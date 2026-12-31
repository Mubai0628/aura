//! The Recycle Bin, for deletions the user can take back: the model's file deletions and Skills
//! deleted from the user's own folders.
//!
//! Windows' `IFileOperation` loads third-party Shell extensions into the calling process, where a
//! fault can terminate the entire Core. Product runs invoke a short-lived single-operation child
//! process serialized behind [`HELPER_LOCK`] so a shell extension crash fails only that call.
use std::io::{self, Read, Write};
#[cfg(any(test, not(feature = "test-hooks")))]
use std::os::windows::process::CommandExt;
use std::path::Path;
#[cfg(any(test, not(feature = "test-hooks")))]
use std::process::{Command, Stdio};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Mutex, PoisonError};
#[cfg(any(test, not(feature = "test-hooks")))]
use std::time::{Duration, Instant};

use aura_windows_platform::RecycleOutcome;
use serde::{Deserialize, Serialize};

pub const INTERNAL_RECYCLE_FLAG: &str = "--internal-recycle-bin";

#[cfg(any(test, not(feature = "test-hooks")))]
const CREATE_NO_WINDOW: u32 = 0x0800_0000;
const MAX_REQUEST_BYTES: u64 = 64 * 1024;
#[cfg(any(test, not(feature = "test-hooks")))]
const MAX_OUTPUT_BYTES: u64 = 64 * 1024;
#[cfg(not(any(test, feature = "test-hooks")))]
const HELPER_TIMEOUT: Duration = Duration::from_secs(60);

static ISOLATED_HELPER: AtomicBool = AtomicBool::new(false);
static HELPER_LOCK: Mutex<()> = Mutex::new(());

#[derive(Debug, Serialize, Deserialize)]
struct HelperRequest {
    path: String,
}

#[derive(Debug, PartialEq, Eq, Serialize, Deserialize)]
#[serde(tag = "status", rename_all = "snake_case")]
enum HelperResponse {
    Recycled,
    NotRecyclable,
    Error {
        #[serde(default)]
        raw_os_error: Option<i32>,
        message: String,
    },
}

/// Enables isolated child-process execution for subsequent `move_to_recycle_bin` calls.
pub fn enable_isolated_helper() {
    ISOLATED_HELPER.store(true, Ordering::Release);
}

/// Handles `--internal-recycle-bin`: reads one JSON path from stdin, recycles it in this process
/// with error dialogs suppressed, writes one JSON result line to `out`, and exits.
pub fn command(arguments: &[String], out: &mut dyn Write) -> Option<u8> {
    if arguments.len() != 2 || arguments[1] != INTERNAL_RECYCLE_FLAG {
        return None;
    }
    aura_windows_platform::suppress_recycle_error_dialogs();
    let mut input = Vec::new();
    let read_result = io::stdin().take(MAX_REQUEST_BYTES + 1).read_to_end(&mut input);
    let response = match read_result {
        Ok(_) if input.len() as u64 > MAX_REQUEST_BYTES => HelperResponse::Error {
            raw_os_error: None,
            message: "recycle helper request exceeded size limit".to_owned(),
        },
        Ok(_) => execute_helper_request(&input, aura_windows_platform::move_to_recycle_bin),
        Err(error) => error_response(&error),
    };
    let line = match serde_json::to_string(&response) {
        Ok(line) => line,
        Err(error) => format!(
            "{{\"status\":\"error\",\"raw_os_error\":null,\"message\":\"{}\"}}",
            error.to_string().replace('"', "'")
        ),
    };
    let _ = writeln!(out, "{line}");
    let _ = out.flush();
    Some(0)
}

fn error_response(error: &io::Error) -> HelperResponse {
    HelperResponse::Error { raw_os_error: error.raw_os_error(), message: error.to_string() }
}

fn execute_helper_request(
    input: &[u8],
    recycle: impl FnOnce(&Path) -> io::Result<RecycleOutcome>,
) -> HelperResponse {
    let request: HelperRequest = match serde_json::from_slice(input) {
        Ok(request) => request,
        Err(error) => {
            return HelperResponse::Error {
                raw_os_error: None,
                message: format!("invalid recycle helper request: {error}"),
            };
        }
    };
    if request.path.is_empty() {
        return HelperResponse::Error {
            raw_os_error: None,
            message: "empty recycle helper path".to_owned(),
        };
    }
    match recycle(Path::new(&request.path)) {
        Ok(RecycleOutcome::Recycled) => HelperResponse::Recycled,
        Ok(RecycleOutcome::NotRecyclable) => HelperResponse::NotRecyclable,
        Err(error) => error_response(&error),
    }
}

#[cfg(any(test, not(feature = "test-hooks")))]
fn read_bounded(mut reader: impl Read) -> Vec<u8> {
    let mut buffer = Vec::new();
    let _ = reader.by_ref().take(MAX_OUTPUT_BYTES).read_to_end(&mut buffer);
    buffer
}

#[cfg(any(test, not(feature = "test-hooks")))]
fn run_helper_process(
    executable: &Path,
    args: &[&str],
    path: &Path,
    timeout: Duration,
) -> io::Result<RecycleOutcome> {
    let request = serde_json::to_vec(&HelperRequest { path: path.to_string_lossy().into_owned() })
        .map_err(|error| io::Error::other(format!("serialize recycle helper request: {error}")))?;
    let mut child = Command::new(executable)
        .args(args)
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::piped())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn()?;
    if let Some(mut stdin) = child.stdin.take() {
        let write_result = stdin.write_all(&request);
        drop(stdin);
        if let Err(error) = write_result
            && error.kind() != io::ErrorKind::BrokenPipe
        {
            return Err(error);
        }
    }
    let stdout_reader =
        child.stdout.take().map(|out| std::thread::spawn(move || read_bounded(out)));
    let stderr_reader =
        child.stderr.take().map(|err| std::thread::spawn(move || read_bounded(err)));
    let deadline = Instant::now() + timeout;
    let status = loop {
        match child.try_wait()? {
            Some(status) => break status,
            None if Instant::now() >= deadline => {
                let _ = child.kill();
                let _ = child.wait();
                crate::append_core_log(
                    "recycle_helper_failed",
                    serde_json::json!({
                        "reason": "timeout",
                        "timeout_ms": timeout.as_millis() as u64,
                    }),
                );
                drop(stdout_reader);
                drop(stderr_reader);
                return Err(io::Error::new(
                    io::ErrorKind::TimedOut,
                    "the Recycle Bin helper timed out",
                ));
            }
            None => std::thread::sleep(Duration::from_millis(10)),
        }
    };
    let stdout = stdout_reader.and_then(|handle| handle.join().ok()).unwrap_or_default();
    let stderr = stderr_reader.and_then(|handle| handle.join().ok()).unwrap_or_default();
    if !status.success() {
        let code = status.code();
        let detail = code
            .map(|c| format!("exit code 0x{:08x}", c as u32))
            .unwrap_or_else(|| "terminated".to_owned());
        let stderr_text = String::from_utf8_lossy(&stderr);
        crate::append_core_log(
            "recycle_helper_failed",
            serde_json::json!({
                "exit_code": code,
                "stderr": stderr_text.chars().take(512).collect::<String>(),
            }),
        );
        return Err(io::Error::other(format!(
            "the Recycle Bin helper stopped unexpectedly ({detail})"
        )));
    }
    let response: HelperResponse = serde_json::from_slice(&stdout).map_err(|error| {
        crate::append_core_log(
            "recycle_helper_failed",
            serde_json::json!({
                "reason": "invalid_output",
                "error": error.to_string(),
            }),
        );
        io::Error::other(format!("the Recycle Bin helper returned an invalid response: {error}"))
    })?;
    match response {
        HelperResponse::Recycled => Ok(RecycleOutcome::Recycled),
        HelperResponse::NotRecyclable => Ok(RecycleOutcome::NotRecyclable),
        HelperResponse::Error { raw_os_error: Some(code), .. } => {
            Err(io::Error::from_raw_os_error(code))
        }
        HelperResponse::Error { raw_os_error: None, message } => Err(io::Error::other(message)),
    }
}

#[cfg(not(any(test, feature = "test-hooks")))]
pub fn move_to_recycle_bin(path: &Path) -> io::Result<RecycleOutcome> {
    let _guard = HELPER_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    if ISOLATED_HELPER.load(Ordering::Acquire)
        && let Ok(exe) = std::env::current_exe()
    {
        return run_helper_process(&exe, &[INTERNAL_RECYCLE_FLAG], path, HELPER_TIMEOUT);
    }
    aura_windows_platform::move_to_recycle_bin(path)
}

/// Tests never touch the user's Recycle Bin: the item moves to a bin folder beside it, and a name
/// with `not-recyclable` in it is one the bin cannot take.
#[cfg(any(test, feature = "test-hooks"))]
pub fn move_to_recycle_bin(path: &Path) -> io::Result<RecycleOutcome> {
    let _guard = HELPER_LOCK.lock().unwrap_or_else(PoisonError::into_inner);
    let name = path.file_name().map(|n| n.to_string_lossy().into_owned()).unwrap_or_default();
    if name.contains("not-recyclable") {
        return Ok(RecycleOutcome::NotRecyclable);
    }
    let bin = path.parent().unwrap_or(path).join(".test-recycle-bin");
    std::fs::create_dir_all(&bin)?;
    std::fs::rename(path, bin.join(name))?;
    Ok(RecycleOutcome::Recycled)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::path::PathBuf;

    #[test]
    fn execute_helper_request_round_trips_outcomes_and_os_errors() {
        let req = serde_json::to_vec(&HelperRequest { path: r"D:\tmp\a.txt".to_owned() })
            .expect("serialize request");
        assert_eq!(
            execute_helper_request(&req, |_| Ok(RecycleOutcome::Recycled)),
            HelperResponse::Recycled
        );
        assert_eq!(
            execute_helper_request(&req, |_| Ok(RecycleOutcome::NotRecyclable)),
            HelperResponse::NotRecyclable
        );
        assert_eq!(
            execute_helper_request(&req, |_| Err(io::Error::from_raw_os_error(5))),
            HelperResponse::Error {
                raw_os_error: Some(5),
                message: io::Error::from_raw_os_error(5).to_string(),
            }
        );
        assert_eq!(
            execute_helper_request(&req, |_| Err(io::Error::other("shell failed"))),
            HelperResponse::Error { raw_os_error: None, message: "shell failed".to_owned() }
        );
    }

    #[test]
    fn run_helper_process_contains_simulated_access_violation_and_parses_json() {
        let cmd = std::env::var_os("ComSpec")
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
        let crash = run_helper_process(
            &cmd,
            &["/D", "/C", "exit /B -1073741819"],
            Path::new(r"D:\tmp\crash.txt"),
            Duration::from_secs(10),
        )
        .expect_err("simulated 0xC0000005 must return an error");
        assert!(crash.to_string().contains("0xc0000005"), "{crash}");

        let dir =
            std::env::temp_dir().join(format!("aura-recycle-helper-test-{}", std::process::id()));
        std::fs::create_dir_all(&dir).expect("create temp dir for helper responses");
        let ok_file = dir.join("ok.json");
        let not_recyclable_file = dir.join("not_recyclable.json");
        let win32_file = dir.join("win32.json");
        std::fs::write(&ok_file, r#"{"status":"recycled"}"#).expect("write ok response");
        std::fs::write(&not_recyclable_file, r#"{"status":"not_recyclable"}"#)
            .expect("write not_recyclable response");
        std::fs::write(&win32_file, r#"{"status":"error","raw_os_error":32,"message":"sharing"}"#)
            .expect("write win32 error response");

        let ok_arg = ok_file.to_string_lossy().into_owned();
        let not_recyclable_arg = not_recyclable_file.to_string_lossy().into_owned();
        let win32_arg = win32_file.to_string_lossy().into_owned();

        let ok = run_helper_process(
            &cmd,
            &["/D", "/C", "type", &ok_arg],
            Path::new(r"D:\tmp\ok.txt"),
            Duration::from_secs(10),
        );
        let not_recyclable = run_helper_process(
            &cmd,
            &["/D", "/C", "type", &not_recyclable_arg],
            Path::new(r"D:\tmp\big.txt"),
            Duration::from_secs(10),
        );
        let win32 = run_helper_process(
            &cmd,
            &["/D", "/C", "type", &win32_arg],
            Path::new(r"D:\tmp\busy.txt"),
            Duration::from_secs(10),
        );
        let _ = std::fs::remove_dir_all(&dir);

        assert_eq!(ok.expect("valid JSON helper output"), RecycleOutcome::Recycled);
        assert_eq!(not_recyclable.expect("not_recyclable output"), RecycleOutcome::NotRecyclable);
        assert_eq!(win32.expect_err("os error must propagate").raw_os_error(), Some(32));
    }

    #[test]
    fn run_helper_process_kills_timed_out_child() {
        let ping = Path::new(r"C:\Windows\System32\PING.EXE");
        let error = if ping.exists() {
            run_helper_process(
                ping,
                &["-n", "10", "127.0.0.1"],
                Path::new(r"D:\tmp\slow.txt"),
                Duration::from_millis(200),
            )
        } else {
            let cmd = std::env::var_os("ComSpec")
                .map(PathBuf::from)
                .unwrap_or_else(|| PathBuf::from(r"C:\Windows\System32\cmd.exe"));
            run_helper_process(
                &cmd,
                &["/D", "/C", "ping -n 10 127.0.0.1 >nul"],
                Path::new(r"D:\tmp\slow.txt"),
                Duration::from_millis(200),
            )
        }
        .expect_err("timed-out helper must error");
        assert_eq!(error.kind(), io::ErrorKind::TimedOut);
    }
}

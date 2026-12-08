//! The execution store keeps what older versions wrote and nothing reads again, and `aura.db` keeps
//! retired workspace text, old projections, catalog versions and pages they left free, until
//! the version's own Core clears them (`aura-core --store-slim`, `aura_store_maintenance`). The
//! launcher runs it before a newer version's first start, and at a later start while a run is still
//! owed (the marker beside either store), with a progress window, before the desktop opens them.
//! A run that fails never keeps Aura from starting; after three runs that never ended only a newer
//! version's first start tries again.
use std::{
    io::{BufRead, BufReader},
    path::Path,
    process::{Command, Stdio},
    sync::mpsc,
    time::Duration,
};

use aura_pixel_window::Progress;
use serde_json::Value;

const STORE: &str = "data/v2-execution/aura-v2.db";
/// The first version whose Core has `--store-slim`; an older one refuses the argument.
const SINCE: &str = "0.1.10";
const MARKER: &str = "data/v2-execution/store-slimming.json";
const LEGACY_STORE: &str = "data/aura.db";
/// Beside `aura.db`: its last run and whether one is owed (`aura_persistence::slimming`).
const LEGACY_MARKER: &str = "data/aura-db-slimming.json";
/// The first version whose Core slims `aura.db` too.
const LEGACY_SINCE: &str = "0.3.0";
/// Runs that started on the marker without ending it, after which only a newer version's first
/// start tries again.
const RUNS: u64 = 3;
/// Core reports at least every second while it works; this long without a word is a run that hung.
const SILENCE: Duration = Duration::from_secs(120);

/// Whether a run is owed before `version` starts: at a version's first start whenever there is a
/// store, otherwise only while the marker says one is.
pub fn owed(data_root: &Path, version: &str, first_start: bool) -> bool {
    if crate::install_state::newer(SINCE, version) {
        return false;
    }
    let slims_aura_db = !crate::install_state::newer(LEGACY_SINCE, version);
    if first_start {
        return data_root.join(STORE).is_file()
            || (slims_aura_db && data_root.join(LEGACY_STORE).is_file());
    }
    // A marker's runs count the runs that started on it without ending it.
    let unfinished = |marker: &str, runs: &str| {
        std::fs::read(data_root.join(marker))
            .ok()
            .and_then(|bytes| serde_json::from_slice::<Value>(&bytes).ok())
            .and_then(|marker| marker[runs].as_u64())
            .is_some_and(|runs| runs < RUNS)
    };
    unfinished(MARKER, "runs") || (slims_aura_db && unfinished(LEGACY_MARKER, "owed_runs"))
}

#[derive(Debug, PartialEq)]
pub enum Outcome {
    /// Core's report of the run, `null` when there was no store.
    Report(Value),
    Failed(String),
}

/// Applies one line of Core's answer to `progress`; the outcome when the line ends the run.
fn read_line(line: &str, progress: &Progress) -> Option<Outcome> {
    let value: Value = serde_json::from_str(line).ok()?;
    if let Some(stage) = match value["step"].as_str() {
        Some("checking") => Some("检查数据库"),
        Some("clearing_workspace_text") => Some("清理旧工作区全文"),
        Some("pruning_projections") => Some("清理旧的状态记录"),
        Some("dropping_catalogs") => Some("清理旧模型目录"),
        Some("rebuilding") => Some("整理数据库文件"),
        _ => None,
    } {
        progress.set_stage(stage, true);
        return None;
    }
    match value["step"].as_str() {
        Some("deleting") => {
            progress.set_stage("删除旧记录", false);
            progress.set_total(value["total"].as_u64().unwrap_or(0));
            progress.set_done(value["done"].as_u64().unwrap_or(0));
            None
        }
        _ => match (value.get("report"), value["error"].as_str()) {
            (Some(report), _) => Some(Outcome::Report(report.clone())),
            (None, Some(error)) => Some(Outcome::Failed(error.to_owned())),
            (None, None) => None,
        },
    }
}

/// Runs the Core at `core` on the store in `data_root`, reporting to `progress` as it goes.
pub fn run(core: &Path, data_root: &Path, first_start: bool, progress: &Progress) -> Outcome {
    use std::os::windows::process::CommandExt;
    const CREATE_NO_WINDOW: u32 = 0x0800_0000;
    let mut command = Command::new(core);
    command.arg("--store-slim").arg(data_root);
    if first_start {
        command.arg("--first-start");
    }
    let child = command
        .stdin(Stdio::null())
        .stdout(Stdio::piped())
        .stderr(Stdio::null())
        .creation_flags(CREATE_NO_WINDOW)
        .spawn();
    let mut child = match child {
        Ok(child) => child,
        Err(error) => return Outcome::Failed(format!("Core did not start: {error}")),
    };
    let Some(stdout) = child.stdout.take() else {
        let _ = child.kill();
        let _ = child.wait();
        return Outcome::Failed("Core's output is not readable".to_owned());
    };
    let (lines, heard) = mpsc::channel();
    std::thread::spawn(move || {
        for line in BufReader::new(stdout).lines() {
            let Ok(line) = line else { break };
            if lines.send(line).is_err() {
                break;
            }
        }
    });
    let mut outcome = None;
    loop {
        match heard.recv_timeout(SILENCE) {
            Ok(line) => {
                if let Some(ended) = read_line(&line, progress) {
                    outcome = Some(ended);
                }
            }
            Err(mpsc::RecvTimeoutError::Disconnected) => break,
            Err(mpsc::RecvTimeoutError::Timeout) => {
                let _ = child.kill();
                let _ = child.wait();
                return Outcome::Failed(format!("Core said nothing for {} s", SILENCE.as_secs()));
            }
        }
    }
    let status = child.wait();
    match (outcome, status) {
        (Some(outcome), _) => outcome,
        (None, Ok(status)) => Outcome::Failed(format!("Core ended without a report: {status}")),
        (None, Err(error)) => Outcome::Failed(format!("Core's end is unknown: {error}")),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_run_is_owed_at_a_first_start_or_while_the_marker_says_so_and_not_after_three() {
        let root = tempfile::tempdir().expect("data");
        let owed = |first_start| owed(root.path(), "0.1.10", first_start);
        assert!(!owed(true), "no store yet");
        std::fs::create_dir_all(root.path().join("data/v2-execution")).expect("folder");
        std::fs::write(root.path().join(STORE), b"").expect("store");
        assert!(owed(true));
        assert!(!owed(false));
        let marker = |runs: u32| {
            std::fs::write(
                root.path().join(MARKER),
                format!("{{\"schema_version\":1,\"stage\":\"rebuild\",\"runs\":{runs}}}\n"),
            )
            .expect("marker");
        };
        marker(0);
        assert!(owed(false));
        marker(2);
        assert!(owed(false));
        marker(3);
        assert!(!owed(false));
        assert!(owed(true), "a newer version's first start tries again");
        // A version before slimming refuses the argument, so it is never asked.
        assert!(!super::owed(root.path(), "0.1.9", true));
        assert!(super::owed(root.path(), "0.1.11", true));
    }

    #[test]
    fn cores_lines_move_the_window_and_the_last_one_ends_the_run() {
        let progress = Progress::default();
        assert_eq!(read_line(r#"{"step":"deleting","done":50,"total":200}"#, &progress), None);
        assert_eq!(progress.snapshot().fraction(), Some(0.25));
        for (step, stage) in [
            ("checking", "检查数据库"),
            ("clearing_workspace_text", "清理旧工作区全文"),
            ("pruning_projections", "清理旧的状态记录"),
            ("dropping_catalogs", "清理旧模型目录"),
            ("rebuilding", "整理数据库文件"),
        ] {
            assert_eq!(read_line(&format!(r#"{{"step":"{step}"}}"#), &progress), None);
            let visible = progress.snapshot();
            assert_eq!(visible.stage.as_deref(), Some(stage));
            assert!(visible.unmeasured, "{step}");
        }
        assert_eq!(read_line("not json", &progress), None);
        assert_eq!(
            read_line(r#"{"report":{"rebuild":{"state":"done"}}}"#, &progress),
            Some(Outcome::Report(serde_json::json!({ "rebuild": { "state": "done" } })))
        );
        assert_eq!(
            read_line(r#"{"error":"database is locked"}"#, &progress),
            Some(Outcome::Failed("database is locked".to_owned()))
        );
        assert_eq!(read_line(r#"{"report":null}"#, &progress), Some(Outcome::Report(Value::Null)));
    }

    #[test]
    fn an_aura_db_run_is_owed_while_its_marker_says_so_from_the_version_that_slims_it() {
        let root = tempfile::tempdir().expect("data");
        std::fs::create_dir_all(root.path().join("data")).expect("folder");
        let marker = |runs: Option<u32>| {
            let marker =
                serde_json::json!({"schema_version": 1, "kept_bytes": 1, "owed_runs": runs});
            std::fs::write(root.path().join(LEGACY_MARKER), marker.to_string()).expect("marker");
        };
        assert!(!owed(root.path(), "0.3.0", false), "no marker");
        marker(None);
        assert!(!owed(root.path(), "0.3.0", false), "nothing owed");
        marker(Some(0));
        assert!(owed(root.path(), "0.3.0", false));
        assert!(owed(root.path(), "0.3.1", false));
        assert!(!owed(root.path(), "0.2.0", false), "an older Core leaves aura.db alone");
        marker(Some(2));
        assert!(owed(root.path(), "0.3.0", false));
        marker(Some(3));
        assert!(!owed(root.path(), "0.3.0", false), "three runs that never ended");
        // A first start runs it when there is only aura.db, from the version that slims it.
        std::fs::write(root.path().join(LEGACY_STORE), b"").expect("store");
        assert!(owed(root.path(), "0.3.0", true));
        assert!(!owed(root.path(), "0.2.0", true));
    }
}

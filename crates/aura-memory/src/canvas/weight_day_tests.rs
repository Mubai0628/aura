use super::*;
use crate::{MemoryScope, MemoryWorkspace, VaultRoots};
use serde_json::Value;
use std::fs;

fn day_notice(memory: &MemoryService, scope: MemoryScope) -> Option<Value> {
    let workspace = MemoryWorkspace {
        workspace_id: WorkspaceId::new(),
        root: memory.roots().global.with_file_name("project"),
    };
    fs::create_dir_all(&workspace.root).expect("isolated project");
    let vault = memory.desktop_vault(scope, Some(&workspace)).expect("available Vault");
    serde_json::to_value(memory.desktop_status(&vault).expect("Vault status"))
        .expect("serialize Vault status")
        .get("weight_day_recovery")
        .cloned()
}

#[test]
fn weight_day_missing_is_initialized_quietly_and_an_existing_valid_day_is_retained() {
    let temp = tempfile::tempdir().expect("isolated data folder");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let path = temp.path().join("memory-association-control/weight-day.v1.json");
    let memory = MemoryService::new(roots.clone());
    let today = UtcTimestamp::now().value().unix_timestamp().div_euclid(86_400);
    assert_eq!(
        fs::read_to_string(&path).expect("read stored day").parse::<i64>().expect("parse day"),
        today
    );
    assert!(day_notice(&memory, MemoryScope::Global).is_none());
    drop(memory);
    fs::write(&path, b"18300").expect("seed a valid day");
    let memory = MemoryService::new(roots);
    assert_eq!(memory.canvas.graph.lock().expect("graph state").evaluation_day, 18300);
    assert!(day_notice(&memory, MemoryScope::Global).is_none());
}

#[test]
fn weight_day_recovery_retains_the_original_bytes_and_explains_the_effect_in_each_vault() {
    let temp = tempfile::tempdir().expect("isolated data folder");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let folder = temp.path().join("memory-association-control");
    fs::create_dir(&folder).expect("create control directory");
    let path = folder.join("weight-day.v1.json");
    let bytes = b"\xff invalid evaluation day\r\n";
    fs::write(&path, bytes).expect("create damaged day file");
    let backups = || {
        fs::read_dir(&folder)
            .expect("enumerate preserved files")
            .map(|entry| entry.expect("read backup entry"))
            .map(|e| e.path())
            .filter(|p| {
                p.file_name()
                    .expect("file name")
                    .to_string_lossy()
                    .starts_with("weight-day.v1.json.corrupt-")
            })
            .collect::<Vec<_>>()
    };
    let memory = MemoryService::new(roots.clone());
    let saved = backups();
    assert_eq!(saved.len(), 1, "quarantine the original before resetting the date");
    assert_eq!(fs::read(&saved[0]).expect("read preserved original"), bytes);
    let today = UtcTimestamp::now().value().unix_timestamp().div_euclid(86_400);
    assert_eq!(
        fs::read_to_string(&path)
            .expect("read initialized date")
            .parse::<i64>()
            .expect("parse initialized date"),
        today
    );
    assert_eq!(memory.canvas.graph.lock().expect("current graph state").evaluation_day, today);
    for scope in [MemoryScope::Global, MemoryScope::Project] {
        let notice = day_notice(&memory, scope).expect("visible recovery notice");
        assert_eq!(
            fs::read(notice["backup_path"].as_str().expect("retained file location"))
                .expect("read original at reported path"),
            bytes
        );
        let message = notice["message"].as_str().expect("recovery message");
        assert!(
            message.contains("JSON")
                && message.contains("评价日")
                && message.contains("今天")
                && message.contains("权重")
        );
    }
    drop(memory);
    let reopened = MemoryService::new(roots);
    assert_eq!(reopened.canvas.graph.lock().expect("reopened graph state").evaluation_day, today);
    assert_eq!(backups(), saved);
}

#[test]
fn weight_day_keeps_a_locked_original_in_place_and_recovers_after_release() {
    use std::os::windows::fs::OpenOptionsExt;
    let temp = tempfile::tempdir().expect("temporary control files");
    let roots = VaultRoots::new(temp.path().join("global"), temp.path().join("cache"));
    let dir = temp.path().join("memory-association-control");
    fs::create_dir(&dir).expect("create control folder");
    let path = dir.join("weight-day.v1.json");
    fs::write(&path, b"damaged date").expect("write damaged date");
    let held = fs::OpenOptions::new()
        .read(true)
        .share_mode(0)
        .open(&path)
        .expect("exclusive fixture lock");
    let memory = MemoryService::new(roots.clone());
    let notice = day_notice(&memory, MemoryScope::Global).expect("the file could not be moved");
    assert!(notice.get("backup_path").is_none());
    assert!(notice["message"].as_str().expect("locked file notice").contains("原件保留"));
    drop(memory);
    drop(held);
    assert_eq!(fs::read(&path).expect("read released original"), b"damaged date");
    let reopened = MemoryService::new(roots);
    let notice = day_notice(&reopened, MemoryScope::Global).expect("recovery after release");
    assert_eq!(
        fs::read(notice["backup_path"].as_str().expect("reported backup location"))
            .expect("read preserved backup"),
        b"damaged date"
    );
}

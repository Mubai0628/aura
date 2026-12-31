//! What the data takes on disk by what it is for: every file counts once, the folder that never
//! moves does not, and a link is neither followed nor counted.
#![allow(clippy::unwrap_used)]
use std::process::Command;

use aura_data_move::{StorageUse, StorageUseKind, data_use, plan};

use crate::support::{Profile, production, test_namespace, write};

fn bytes_of(uses: &[StorageUse], kind: StorageUseKind) -> u64 {
    uses.iter().find(|used| used.kind == kind).map_or(0, |used| used.bytes)
}

#[test]
fn every_kind_is_listed_in_one_order_and_together_they_are_the_whole() {
    let profile = Profile::new(production());
    let at = profile.default_place();
    for (path, length) in [
        ("data/aura.db-wal", 10),
        ("data/v2-message-captures/a.json", 20),
        ("data/v2-attachment-entries/b.json", 30),
        ("data/artifact-objects/ab/cd", 40),
        ("data/task-checkpoints/snapshots.sqlite3", 143),
        ("data/task-checkpoints/legacy/record.sealed", 37),
        ("data/migration-backups/aura.db", 50),
        ("config-history/models/1.json", 60),
        ("memory-embedding/model.onnx", 70),
        ("worktrees/one/readme.md", 80),
        ("plugins/kit/plugin.json", 90),
        ("data/tool-package-store/x", 100),
        ("data/v2-mcp/y", 110),
        ("something-new/z", 120),
    ] {
        write(&at.data_root.join(path), &vec![1; length]);
    }
    let uses = data_use(&at, true).unwrap();
    assert_eq!(
        uses.iter().map(|used| used.kind).collect::<Vec<_>>(),
        [
            StorageUseKind::Sessions,
            StorageUseKind::Execution,
            StorageUseKind::Backups,
            StorageUseKind::Memory,
            StorageUseKind::Window,
            StorageUseKind::Worktrees,
            StorageUseKind::Extensions,
            StorageUseKind::Other,
        ]
    );
    let of = |kind| bytes_of(&uses, kind);
    assert_eq!(of(StorageUseKind::Sessions), 12 + 10 + 20 + 30);
    assert_eq!(of(StorageUseKind::Execution), 15 + 40 + 143 + 37);
    assert_eq!(of(StorageUseKind::Backups), 22 + 50 + 60);
    assert_eq!(of(StorageUseKind::Memory), 11 + 70 + 12, "the vault records, the model, the notes");
    assert_eq!(of(StorageUseKind::Window), 12 + 6 + 4096 + 9 + 512, "with Chromium's caches");
    assert_eq!(of(StorageUseKind::Worktrees), 80);
    assert_eq!(of(StorageUseKind::Extensions), 90 + 100 + 110);
    assert_eq!(of(StorageUseKind::Other), 2 + 28 + 25 + 120, "the launcher's files and the logs");
    let copied = plan(&at, &at, true).unwrap().bytes;
    assert_eq!(uses.iter().map(|used| used.bytes).sum::<u64>(), copied + 4096 + 512);
}

#[test]
fn a_link_in_the_data_does_not_hide_what_the_rest_takes() {
    let profile = Profile::new(test_namespace());
    let at = profile.default_place();
    let elsewhere = profile.here("elsewhere");
    write(&elsewhere.join("big"), &[1; 4096]);
    let link = at.data_root.join("worktrees");
    let made = Command::new("cmd")
        .args(["/c", "mklink", "/J"])
        .arg(&link)
        .arg(&elsewhere)
        .output()
        .unwrap();
    assert!(made.status.success());
    plan(&at, &at, false).unwrap_err();
    let uses = data_use(&at, false).unwrap();
    assert_eq!(bytes_of(&uses, StorageUseKind::Worktrees), 0);
    assert_eq!(bytes_of(&uses, StorageUseKind::Execution), 15);
}

#[test]
fn before_the_first_start_nothing_is_taken() {
    let profile = Profile::new(test_namespace());
    let mut at = profile.default_place();
    at.data_root = profile.here("not-there");
    at.ui_profile = profile.here("no-window");
    at.core_log = profile.here("no-log");
    let uses = data_use(&at, false).unwrap();
    assert_eq!(uses.len(), 8);
    assert!(uses.iter().all(|used| used.bytes == 0));
}

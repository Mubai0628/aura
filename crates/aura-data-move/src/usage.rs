//! What the data takes on disk, by what it is for.
use std::{
    fs, io,
    os::windows::fs::MetadataExt,
    path::{Component, Path},
};

use aura_data_location::Locations;

use crate::{
    contract::{StorageUse, StorageUseKind},
    plan::{FILE_ATTRIBUTE_REPARSE_POINT, Item, Part, moving},
};

/// In the order the page lists them.
const KINDS: [StorageUseKind; 8] = [
    StorageUseKind::Sessions,
    StorageUseKind::Execution,
    StorageUseKind::Backups,
    StorageUseKind::Memory,
    StorageUseKind::Window,
    StorageUseKind::Worktrees,
    StorageUseKind::Extensions,
    StorageUseKind::Other,
];

/// What the places a move takes along hold now, every kind listed. Unlike a move, this counts the
/// caches Chromium rebuilds, and passes over a link or a folder that cannot be read.
pub fn data_use(current: &Locations, production: bool) -> io::Result<Vec<StorageUse>> {
    let mut uses = KINDS.map(|kind| StorageUse { kind, bytes: 0 });
    for item in moving(current, current, production)?.items {
        each_file(&item, &mut |below, bytes| {
            let kind = kind_of(item.part, below);
            if let Some(used) = uses.iter_mut().find(|used| used.kind == kind) {
                used.bytes += bytes;
            }
        });
    }
    Ok(uses.into())
}

fn each_file(item: &Item, count: &mut dyn FnMut(&Path, u64)) {
    if item.from.is_file() {
        count(Path::new(""), fs::metadata(&item.from).map_or(0, |metadata| metadata.len()));
        return;
    }
    let mut pending = vec![item.from.clone()];
    while let Some(folder) = pending.pop() {
        let top = folder == item.from;
        for entry in fs::read_dir(&folder).into_iter().flatten().flatten() {
            let Ok(metadata) = entry.metadata() else { continue };
            if metadata.file_attributes() & FILE_ATTRIBUTE_REPARSE_POINT != 0
                || top && item.stays(&entry.file_name().to_string_lossy())
            {
                continue;
            }
            let path = entry.path();
            if metadata.is_dir() {
                pending.push(path);
            } else {
                count(path.strip_prefix(&item.from).unwrap_or(&path), metadata.len());
            }
        }
    }
}

/// What a file is for, from its part and its path below that part's folder.
fn kind_of(part: Part, below: &Path) -> StorageUseKind {
    match part {
        Part::CoreLog => return StorageUseKind::Other,
        Part::WindowProfile => return StorageUseKind::Window,
        Part::GlobalMemory => return StorageUseKind::Memory,
        Part::Data => {}
    }
    let mut names = below.components().filter_map(|component| match component {
        Component::Normal(name) => Some(name.to_string_lossy().to_lowercase()),
        _ => None,
    });
    let first = names.next().unwrap_or_default();
    match first.as_str() {
        "data" => store_kind(&names.next().unwrap_or_default()),
        "backups" | "config-history" => StorageUseKind::Backups,
        "memory-embedding" => StorageUseKind::Memory,
        "ui-profile" => StorageUseKind::Window,
        "worktrees" => StorageUseKind::Worktrees,
        "plugins" | "skills" | "tools" | "runtime" => StorageUseKind::Extensions,
        _ => StorageUseKind::Other,
    }
}

/// What an entry of the stores' folder is for.
fn store_kind(name: &str) -> StorageUseKind {
    match name {
        "v2-message-captures" | "v2-attachment-entries" => StorageUseKind::Sessions,
        "v2-execution" | "artifact-objects" | "task-checkpoints" => StorageUseKind::Execution,
        "migration-backups" => StorageUseKind::Backups,
        "tool-package-store" | "v2-packages" | "v2-hooks" | "v2-mcp" => StorageUseKind::Extensions,
        _ if name.starts_with("aura.db") => StorageUseKind::Sessions,
        _ if name.starts_with("memory-") => StorageUseKind::Memory,
        _ => StorageUseKind::Other,
    }
}

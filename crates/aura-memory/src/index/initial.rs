//! Bound cold reads across Vaults. The calling thread owns the index and audit log.
//! A worker returns only one verified slice, never a database handle.
use super::{
    INDEX_READ_SLICE, IndexedFile, MemoryScope, VaultFileSystem, WorkspacePath, index_file,
};
use crate::{
    MemoryError, MemoryResult,
    host_load::{Host, Pressure},
};
use std::{
    sync::Mutex,
    thread,
    time::{Duration, Instant},
};

const PARALLEL_THRESHOLD: usize = 1_024;
const MAX_READERS: usize = 4;
const SAMPLE_PERIOD: Duration = Duration::from_millis(500);
static EXTRA_READERS: Mutex<()> = Mutex::new(());

pub(super) fn read_files(
    fs: &VaultFileSystem,
    paths: &[WorkspacePath],
    scope: MemoryScope,
) -> MemoryResult<Vec<IndexedFile>> {
    // Never fan out concurrent rebuilds. Normal edits and small Vaults stay on the caller.
    let permit =
        (paths.len() >= PARALLEL_THRESHOLD).then(|| EXTRA_READERS.try_lock().ok()).flatten();
    let limit = if permit.is_some() {
        thread::available_parallelism().map_or(1, |n| (n.get() / 2).clamp(1, MAX_READERS))
    } else {
        1
    };
    let mut capacity = Capacity::default();
    let mut host = Host::new();
    let mut files = Vec::with_capacity(paths.len());
    while files.len() < paths.len() {
        let readers =
            if limit > 1 && capacity.ready(Instant::now(), || host.sample()) { limit } else { 1 };
        let rest = &paths[files.len()..];
        let slice = &rest[..rest.len().min(INDEX_READ_SLICE * readers)];
        extend(fs, slice, scope, &mut files)?;
    }
    Ok(files)
}

#[derive(Default)]
struct Capacity {
    sampled: Option<Instant>,
    consecutive: u8,
}

impl Capacity {
    fn ready(&mut self, now: Instant, sample: impl FnOnce() -> Pressure) -> bool {
        if self.sampled.is_none_or(|at| now.duration_since(at) >= SAMPLE_PERIOD) {
            self.sampled = Some(now);
            self.consecutive =
                if sample() == Pressure::Low { self.consecutive.saturating_add(1) } else { 0 };
        }
        self.consecutive >= 2
    }
}

fn extend(
    fs: &VaultFileSystem,
    page: &[WorkspacePath],
    scope: MemoryScope,
    files: &mut Vec<IndexedFile>,
) -> MemoryResult<()> {
    let mut parts = page.chunks(INDEX_READ_SLICE);
    let Some(first) = parts.next() else { return Ok(()) };
    if parts.len() == 0 {
        files.extend(read_slice(fs, first, scope));
        return Ok(());
    }
    thread::scope(|group| {
        let workers = parts
            .map(|part| {
                let worker = thread::Builder::new()
                    .name("memory-index-read".into())
                    .spawn_scoped(group, move || read_slice(fs, part, scope));
                (part, worker)
            })
            .collect::<Vec<_>>();
        files.extend(read_slice(fs, first, scope));
        // Merge by path order even if a later batch finishes first. A failed launch has
        // not read anything; in that case the caller can still process the entire slice.
        for (part, worker) in workers {
            let verified = match worker {
                Ok(handle) => {
                    handle.join().map_err(|_| MemoryError::Invalid("Vault index reader failed"))?
                }
                Err(_) => read_slice(fs, part, scope),
            };
            files.extend(verified);
        }
        Ok(())
    })
}

fn read_slice(
    fs: &VaultFileSystem,
    paths: &[WorkspacePath],
    scope: MemoryScope,
) -> Vec<IndexedFile> {
    let mut batch = fs.read_batch();
    paths.iter().map(|path| index_file(batch.read(path), path, scope)).collect()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::{MemoryDocument, MemoryMetadata};

    #[test]
    fn extra_readers_require_sustained_headroom_and_release_on_pressure() {
        let start = Instant::now();
        let mut available = Capacity::default();
        let sample = |ms| start + Duration::from_millis(ms);
        assert!(!available.ready(start, || Pressure::Low));
        assert!(!available.ready(sample(100), || panic!("sampled too soon")));
        assert!(available.ready(sample(500), || Pressure::Low));
        assert!(!available.ready(sample(1000), || Pressure::Elevated));
        assert!(!available.ready(sample(1500), || Pressure::Low));
        assert!(!available.ready(sample(2000), || Pressure::High));
        assert!(!available.ready(sample(2500), || Pressure::Low));
        assert!(available.ready(sample(3000), || Pressure::Low));
    }

    #[test]
    fn slices_keep_order_and_do_not_substitute_or_drop_missing_invalid_and_changed_files() {
        let directory = tempfile::tempdir().expect("test directory");
        let root = directory.path().to_path_buf();
        let fs = VaultFileSystem::new(root.clone()).expect("open Vault");
        let scope = MemoryScope::Global;
        let write = |name: &str, body: &str, scope| {
            let note = MemoryDocument {
                metadata: MemoryMetadata::new(scope, "fact".into()),
                body: body.into(),
            };
            std::fs::write(root.join(name), crate::render(&note).expect("render note"))
                .expect("write");
        };
        let mut paths = vec![];
        for i in 0..(3 * INDEX_READ_SLICE + 3) {
            let name = format!("title-{i:03}.md");
            write(&name, &format!("# Verified note {i}"), scope);
            paths.push(WorkspacePath::parse(name).expect("relative note"));
        }
        let name = |i: usize| paths[i].as_str();
        let split = INDEX_READ_SLICE;
        std::fs::remove_file(root.join(name(split - 1))).expect("remove on disk");
        write(name(split), "# Changed after listing", scope);
        write(name(2 * split), "# Other scope", MemoryScope::Project);
        std::fs::write(root.join(name(3 * split)), b"invalid").expect("damage note");
        let mut files = Vec::new();
        extend(&fs, &paths, scope, &mut files).expect("rebuild slices");
        assert_eq!(files.len(), paths.len());
        for (i, file) in files.iter().enumerate() {
            assert_eq!(file.path, name(i));
            let invalid = [split - 1, 2 * split, 3 * split].contains(&i);
            assert_eq!(file.note.is_none(), invalid);
            if !invalid {
                let bytes = std::fs::read(root.join(name(i))).expect("verify file");
                assert_eq!(file.hash, blake3::hash(&bytes).to_hex().as_str());
            }
        }
    }
}

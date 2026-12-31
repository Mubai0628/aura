mod initial;
use crate::{MemoryHistory, MemoryResult, MemoryScope, Vault};
use crate::{audit::AuditLog, canvas::tag_sources::TagSources, vault::VaultState};
use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_fs_tools::vault::{VaultFileError, VaultFileStamp, VaultFileSystem, VaultRead};
use aura_persistence_v2::memory::{IndexedFile, IndexedFileStamp, IndexedRevision, MemoryIndex};
use std::collections::BTreeMap;

pub(crate) const MAX_USER_NOTES: usize = 10_000;
impl Vault {
    pub fn rebuild(&self) -> MemoryResult<()> {
        self.synchronize(true, false)
    }

    pub(crate) fn reconcile(&self) -> MemoryResult<()> {
        self.synchronize(false, false)
    }

    pub(crate) fn synchronize(&self, rebuild: bool, recovered_journal: bool) -> MemoryResult<()> {
        let Some(_permit) = self.begin_index_sync(rebuild)? else {
            return Ok(());
        };
        #[cfg(any(test, feature = "test-fixtures"))]
        if !rebuild {
            self.pause_reconcile_for_fixture();
        }
        let mut state = self.lock();
        self.synchronize_index(&mut state, rebuild, recovered_journal)
    }

    pub(crate) fn synchronize_index(
        &self,
        state: &mut VaultState,
        rebuild: bool,
        recovered_journal: bool,
    ) -> MemoryResult<()> {
        self.require_available()?;
        let result = (|| {
            let identity = if state.fs.exists()? {
                let root = state.fs.identity()?;
                Some(serde_json::json!({"volume_serial_number":root.volume_serial_number.to_string(),"file_id":root.file_id.iter().map(|b|format!("{b:02x}")).collect::<String>()}).to_string())
            } else {
                None
            };
            let prior_identity = state.index.root_identity()?;
            let prior_state = state.index.readiness()?;
            let rebuild = rebuild
                || prior_identity
                    .as_ref()
                    .zip(identity.as_ref())
                    .is_some_and(|(prior, current)| prior != current);
            if rebuild {
                state.index.set_state("rebuilding", None)?;
                rebuild_files(state, self.scope().scope())?;
            } else {
                if recovered_journal || prior_state != "ready" {
                    let records = state.audit.all()?;
                    state.index.append_history(&records)?;
                }
                reconcile_files(state, self.scope().scope(), &self.tag_sources)?;
            }
            // Writes stay stopped until an interrupted batch is settled; say so.
            let ready = if state.recovery_required { crate::journal::NOTICE } else { "ready" };
            if rebuild || prior_state != ready || (identity.is_some() && identity != prior_identity)
            {
                state.index.set_state(ready, identity.as_deref())?;
            }
            Ok(())
        })();
        if let Err(error) = &result {
            let message = match error {
                crate::MemoryError::File(aura_fs_tools::vault::VaultFileError::NoteLimit {
                    ..
                }) => {
                    "watcher_error:用户笔记超过 10,000 条，索引核对已暂停。请移出部分笔记后重建索引。"
                }
                crate::MemoryError::File(aura_fs_tools::vault::VaultFileError::TraversalLimit) => {
                    "watcher_error:目录和文件过多，索引未能遍历完毕。请移出无关目录后重建索引。"
                }
                _ => "watcher_error:索引核对失败；请校验后重建",
            };
            let _ = state.index.set_state(message, None);
        }
        result
    }
    pub(crate) fn refresh_paths(&self, paths: &[WorkspacePath]) -> MemoryResult<()> {
        let mut state = self.lock();
        self.require_available()?;
        let VaultState { fs, index, audit, .. } = &mut *state;
        refresh_paths(fs, index, audit, paths, self.scope().scope(), Some(&self.tag_sources))
    }
    pub(crate) fn refresh_recalled_paths(&self, paths: &[WorkspacePath]) -> MemoryResult<()> {
        let state = self.try_recall_lock()?;
        let mut index = MemoryIndex::open_recall_updater(&self.cache)?;
        index.recall_readiness(self.identity(), self.scope())?;
        let result =
            refresh_paths(&state.fs, &mut index, &state.audit, paths, self.scope().scope(), None);
        self.recall_updates.fetch_add(1, std::sync::atomic::Ordering::Release);
        result
    }
}

// Bound the time a scan can prevent a user from renaming a directory.
// Share verified ancestors inside each slice, never the file data or the file handle.
const INDEX_READ_SLICE: usize = 64;

fn rebuild_files(state: &mut VaultState, scope: MemoryScope) -> MemoryResult<()> {
    let paths = state.fs.list_markdown(MAX_USER_NOTES)?;
    let old = state.index.files()?.into_iter().collect::<BTreeMap<_, _>>();
    let files = initial::read_files(&state.fs, &paths, scope)?;
    let present = files.iter().map(|f| f.path.as_str()).collect::<std::collections::BTreeSet<_>>();
    let removed = old.keys().filter(|p| !present.contains(p.as_str())).cloned().collect::<Vec<_>>();
    let mut records = state.audit.all()?;
    let history = external_history(&old, &files, &removed, &records);
    state.audit.append(&history)?;
    records.extend(history);
    state.index.replace_files_and_history(&files, &records)?;
    // Run records only feed the settings list; they never block the index.
    if let Ok(runs) = state.audit.runs() {
        state.index.replace_maintenance_runs(&runs)?;
    }
    Ok(())
}

fn reconcile_files(
    state: &mut VaultState,
    scope: MemoryScope,
    tags: &TagSources,
) -> MemoryResult<()> {
    let mut indexed = state.index.indexed_revisions()?;
    let mut delta = FileDelta::default();
    let entries = state.fs.list_markdown_stamps(MAX_USER_NOTES)?;
    for group in entries.chunks(INDEX_READ_SLICE) {
        let mut batch = state.fs.read_batch();
        for (path, stamp) in group {
            let prior = indexed.remove(path.as_str());
            if prior.as_ref().zip(*stamp).is_some_and(|(prior, stamp)| unchanged(prior, stamp)) {
                continue;
            }
            delta.record(index_file(batch.read(path), path, scope), prior);
        }
    }
    for (path, prior) in indexed {
        delta.remove(path, prior);
    }
    delta.apply(&mut state.index, &state.audit, Some(tags))
}

fn unchanged(prior: &IndexedRevision, stamp: VaultFileStamp) -> bool {
    let Ok(size) = i64::try_from(stamp.size) else {
        return false;
    };
    file_mtime(stamp.modified).is_some_and(|mtime| {
        prior.size == Some(size)
            && prior.modified_ns == Some(mtime)
            && i128::from(mtime) < prior.indexed_at.value().unix_timestamp_nanos()
    })
}

fn refresh_paths(
    fs: &VaultFileSystem,
    index: &mut MemoryIndex,
    audit: &AuditLog,
    paths: &[WorkspacePath],
    scope: MemoryScope,
    tags: Option<&TagSources>,
) -> MemoryResult<()> {
    let mut delta = FileDelta::default();
    for path in paths {
        let prior = index.indexed_revision(path.as_str())?;
        match fs.root().join(path.as_str()).try_exists() {
            Ok(false) => {
                if let Some(prior) = prior {
                    delta.remove(path.as_str().to_owned(), prior);
                }
            }
            _ => delta.record(index_file(fs.read(path), path, scope), prior),
        }
    }
    delta.apply(index, audit, tags)
}

#[derive(Default)]
struct FileDelta {
    old: BTreeMap<String, String>,
    files: Vec<IndexedFile>,
    removed: Vec<String>,
    stamps: Vec<(String, IndexedFileStamp)>,
}

impl FileDelta {
    fn record(&mut self, file: IndexedFile, prior: Option<IndexedRevision>) {
        if let Some(prior) = prior {
            if prior.hash == file.hash {
                if let Some(stamp) = file.stamp
                    && (prior.size != Some(stamp.size) || prior.modified_ns != stamp.modified_ns)
                {
                    self.stamps.push((file.path, stamp));
                }
                return;
            }
            self.old.insert(file.path.clone(), prior.hash);
        }
        self.files.push(file);
    }

    fn remove(&mut self, path: String, prior: IndexedRevision) {
        self.old.insert(path.clone(), prior.hash);
        self.removed.push(path);
    }

    fn apply(
        self,
        index: &mut MemoryIndex,
        audit: &AuditLog,
        tags: Option<&TagSources>,
    ) -> MemoryResult<()> {
        if !self.files.is_empty() || !self.removed.is_empty() {
            let touched = self
                .files
                .iter()
                .map(|file| file.path.clone())
                .chain(self.removed.iter().cloned())
                .collect::<Vec<_>>();
            let mut authoritative = audit.latest_for(&touched)?;
            let history = external_history(&self.old, &self.files, &self.removed, &authoritative);
            if let Some(tags) = tags {
                let edited = history
                    .iter()
                    .filter(|item| item.action == "external_edit")
                    .map(|item| item.path.as_str())
                    .collect::<std::collections::BTreeSet<_>>();
                tags.observe(
                    index,
                    self.files.iter().filter(|file| edited.contains(file.path.as_str())),
                )?;
            }
            audit.append(&history)?;
            authoritative.extend(history);
            index.update_files_and_history(&self.files, &self.removed, &authoritative)?;
        }
        index.refresh_stamps(&self.stamps)?;
        Ok(())
    }
}

fn index_file(
    result: Result<VaultRead, VaultFileError>,
    path: &WorkspacePath,
    scope: MemoryScope,
) -> IndexedFile {
    let read = match result {
        Ok(r) => r,
        Err(_) => {
            return IndexedFile {
                path: path.as_str().into(),
                hash: String::new(),
                note: None,
                invalid_reason: Some("unsafe, missing or unreadable file".into()),
                stamp: None,
            };
        }
    };
    let stamp = Some(indexed_stamp(&read));
    let note = std::str::from_utf8(&read.bytes).ok().and_then(|s| crate::parse(s).ok());
    match note {
        Some(note) if note.metadata.scope == scope => IndexedFile {
            path: path.as_str().into(),
            hash: read.hash,
            note: Some(note),
            invalid_reason: None,
            stamp,
        },
        _ => IndexedFile {
            path: path.as_str().into(),
            hash: read.hash,
            note: None,
            invalid_reason: Some("invalid UTF-8, frontmatter or scope".into()),
            stamp,
        },
    }
}

pub(crate) fn indexed_stamp(read: &VaultRead) -> IndexedFileStamp {
    IndexedFileStamp {
        size: read.bytes.len() as i64,
        modified_ns: read.modified.and_then(file_mtime),
    }
}

fn file_mtime(modified: std::time::SystemTime) -> Option<i64> {
    use std::time::UNIX_EPOCH;
    let nanos = match modified.duration_since(UNIX_EPOCH) {
        Ok(duration) => duration.as_nanos() as i128,
        Err(error) => -(error.duration().as_nanos() as i128),
    };
    i64::try_from(nanos).ok()
}

fn external_history(
    old: &BTreeMap<String, String>,
    files: &[IndexedFile],
    removed: &[String],
    known: &[MemoryHistory],
) -> Vec<MemoryHistory> {
    let latest = known.iter().map(|h| (h.path.as_str(), h)).collect::<BTreeMap<_, _>>();
    let mut changes = vec![];
    for file in files {
        if old.get(&file.path) == Some(&file.hash)
            || latest
                .get(file.path.as_str())
                .is_some_and(|h| h.after_hash.as_ref() == Some(&file.hash))
        {
            continue;
        }
        let previous = latest.get(file.path.as_str());
        let title = file
            .note
            .as_ref()
            .map_or_else(|| previous.map_or_else(String::new, |h| h.title.clone()), |n| n.title());
        changes.push(MemoryHistory {
            id: file.note.as_ref().map(|n| n.metadata.id).or_else(|| previous.and_then(|h| h.id)),
            path: file.path.clone(),
            action: if old.contains_key(&file.path) { "external_edit" } else { "external_create" }
                .into(),
            actor: "external".into(),
            session_id: None,
            turn_id: None,
            before_hash: old.get(&file.path).cloned(),
            after_hash: Some(file.hash.clone()),
            title: safe_title(title),
            at: UtcTimestamp::now(),
            import_source: None,
        });
    }
    for path in removed {
        let previous = latest.get(path.as_str());
        if !old.contains_key(path) || previous.is_some_and(|h| h.after_hash.is_none()) {
            continue;
        }
        changes.push(MemoryHistory {
            id: previous.and_then(|h| h.id),
            path: path.clone(),
            action: "external_delete".into(),
            actor: "external".into(),
            session_id: None,
            turn_id: None,
            before_hash: old.get(path).cloned(),
            after_hash: None,
            title: safe_title(previous.map_or_else(String::new, |h| h.title.clone())),
            at: UtcTimestamp::now(),
            import_source: None,
        });
    }
    changes
}
fn safe_title(title: String) -> String {
    if aura_secret_scanner::detect_text(&title).is_some() {
        "<含密钥的标题>".into()
    } else {
        title
    }
}

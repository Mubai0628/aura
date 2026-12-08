mod note;
mod source;
#[cfg(test)]
mod tests;

use crate::{
    canvas::persistence,
    index::MAX_USER_NOTES,
    native_tools::similar::{LiteralMatches, import_body_hash},
    writer::placement::{native_path, used_filenames},
    *,
};
use aura_domain_common::{ArtifactId, MemoryId, UtcTimestamp};
use aura_fs_tools::vault::VaultFileError;
use serde::{Deserialize, Serialize};
use source::{Contents, Sources};
use std::{collections::BTreeSet, path::PathBuf};

const PAGE: usize = 48;
const BATCH: usize = 16;
const SOURCE_CHANGED: &str = "来源已变化，请重新预览。";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Candidate {
    entry: MemoryImportEntry,
    path: PathBuf,
    id: MemoryId,
    raw_hash: String,
    body_hash: String,
    imported: bool,
}

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Task {
    id: ArtifactId,
    owner: VaultScope,
    timestamp: UtcTimestamp,
    phase: MemoryImportPhase,
    candidates: Vec<Candidate>,
}

impl Task {
    fn view(&self, after: Option<u32>) -> MemoryImportSnapshot {
        let offset = after.map_or(0, |n| n as usize).min(self.candidates.len());
        let mut page = self
            .candidates
            .iter()
            .filter(|c| {
                self.phase == MemoryImportPhase::Preview
                    || (c.entry.selected && c.entry.issue.is_some())
            })
            .skip(offset)
            .take(PAGE + 1);
        let entries = page.by_ref().take(PAGE).map(|c| c.entry.clone()).collect();
        MemoryImportSnapshot {
            task: Some(MemoryImportView {
                task_id: self.id,
                phase: self.phase,
                total: self.candidates.len() as u32,
                selected: self.candidates.iter().filter(|c| c.entry.selected).count() as u32,
                imported: self.candidates.iter().filter(|c| c.imported).count() as u32,
                next_after: page.next().map(|_| (offset + PAGE) as u32),
                entries,
            }),
        }
    }
}

impl MemoryService {
    pub fn prepare_import(
        &self,
        vault: &Vault,
        request: &MemoryImportPrepare,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        if vault.read_import()?.is_some_and(|task| {
            matches!(task.phase, MemoryImportPhase::Preview | MemoryImportPhase::Running)
        }) {
            return Err(MemoryError::ImportState);
        }
        let sources = Sources::new(&self.roots().global)?;
        let paths = sources.enumerate(request.kind, &request.paths)?;
        if paths.is_empty() {
            return Err(MemoryError::ImportLocation);
        }
        {
            let _sync = vault.reserve_index_rebuild()?;
            vault.synchronize_index(&mut vault.lock(), false, false)?;
        }
        let timestamp = UtcTimestamp::now();
        let mut slots = vault.import_capacity()?;
        let mut similar = LiteralMatches::from_vault(vault)?;
        let mut candidates = Vec::with_capacity(paths.len());
        let mut scanned = 0usize;
        for (i, file) in paths.into_iter().enumerate() {
            let mut candidate = Candidate::new(i as u32, file.path);
            match file.issue.map_or_else(|| sources.read(&candidate.path), Err) {
                Err(issue) => candidate.issue(issue.message()),
                Ok(Contents::TooLarge) => candidate.issue("文件超过 1 MiB。请缩短后重新选择。"),
                Ok(Contents::Bytes(bytes)) => {
                    scanned += bytes.len();
                    if scanned > source::MAX_BYTES {
                        return Err(MemoryError::ImportLimit);
                    }
                    candidate.inspect(
                        &bytes,
                        vault.scope().scope(),
                        timestamp,
                        &mut similar,
                        &mut slots,
                    )?;
                }
            }
            candidates.push(candidate);
        }
        vault.require_available()?;
        let task = Task {
            id: ArtifactId::new(),
            owner: vault.scope(),
            timestamp,
            phase: MemoryImportPhase::Preview,
            candidates,
        };
        vault.save_import(&task)?;
        Ok(task.view(None))
    }

    pub fn advance_import(
        &self,
        vault: &Vault,
        id: ArtifactId,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = vault.import_task(id)?;
        if matches!(task.phase, MemoryImportPhase::Complete | MemoryImportPhase::Cancelled) {
            return Ok(task.view(None));
        }
        if task.phase != MemoryImportPhase::Running {
            return Err(MemoryError::ImportState);
        }
        let sources = Sources::new(&self.roots().global)?;
        let mut used = used_filenames(vault)?;
        let mut writes = Vec::new();
        let mut origins = Vec::new();
        let mut committed = Vec::new();
        for candidate in task.candidates.iter_mut().filter(|row| row.pending()).take(BATCH) {
            let origin = candidate.origin(task.id);
            if candidate.already_written(vault, &origin)? {
                candidate.imported = true;
                continue;
            }
            let bytes = match sources.read(&candidate.path) {
                Ok(Contents::Bytes(bytes))
                    if blake3::hash(&bytes).to_hex().as_str() == candidate.raw_hash =>
                {
                    bytes
                }
                _ => {
                    candidate.issue(SOURCE_CHANGED);
                    continue;
                }
            };
            let Ok(source) = note::parse(&bytes) else {
                candidate.issue(SOURCE_CHANGED);
                continue;
            };
            let note = note::document(
                source,
                &candidate.path,
                vault.scope().scope(),
                candidate.id,
                task.timestamp,
            );
            let (name, path) = native_path(safe_title(&note.title()), &used)?;
            used.insert(name);
            writes.push(MemoryWrite { path, note, expected_hash: None });
            origins.push(origin);
            committed.push(candidate);
        }
        if !writes.is_empty() {
            vault.write_imported(&writes, &origins)?;
            self.record_content_weight_day();
            for candidate in committed {
                candidate.imported = true;
            }
        }
        if !task.candidates.iter().any(Candidate::pending) {
            task.phase = MemoryImportPhase::Complete;
        }
        vault.save_import(&task)?;
        Ok(task.view(None))
    }
}

impl Vault {
    fn import_path(&self) -> PathBuf {
        let stem = self.cache.file_stem().expect("Vault cache stem").to_string_lossy();
        self.cache
            .parent()
            .expect("Vault cache directory")
            .with_file_name("memory-association-control")
            .join("imports-v1")
            .join(format!("{stem}.json"))
    }

    fn read_import(&self) -> MemoryResult<Option<Task>> {
        self.require_available()?;
        let result: Option<Task> = persistence::read(&self.import_path())?;
        if result.as_ref().is_some_and(|task| {
            task.owner != self.scope()
                || task.candidates.len() > MAX_USER_NOTES
                || task.candidates.iter().enumerate().any(|(i, c)| i != c.entry.index as usize)
        }) {
            return Err(MemoryError::ImportState);
        }
        Ok(result)
    }

    fn save_import(&self, task: &Task) -> MemoryResult<()> {
        persistence::save(&self.import_path(), task)
    }

    fn import_task(&self, id: ArtifactId) -> MemoryResult<Task> {
        self.read_import()?.filter(|task| task.id == id).ok_or(MemoryError::ImportState)
    }

    pub fn import_status(&self, after: Option<u32>) -> MemoryResult<MemoryImportSnapshot> {
        let task = self.read_import()?;
        Ok(task.map_or(MemoryImportSnapshot { task: None }, |task| task.view(after)))
    }

    pub fn confirm_import(
        &self,
        request: &MemoryImportConfirm,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = self.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = self.import_task(request.task_id)?;
        if task.phase != MemoryImportPhase::Preview {
            return Err(MemoryError::ImportState);
        }
        let include = request.include.iter().copied().collect::<BTreeSet<_>>();
        let exclude = request.exclude.iter().copied().collect::<BTreeSet<_>>();
        if !include.is_disjoint(&exclude)
            || include.union(&exclude).any(|&index| index as usize >= task.candidates.len())
        {
            return Err(MemoryError::ImportState);
        }
        for c in &mut task.candidates {
            if exclude.contains(&c.entry.index) {
                c.entry.selected = false;
            } else if include.contains(&c.entry.index) {
                if c.entry.issue.is_some() {
                    return Err(MemoryError::ImportState);
                }
                c.entry.selected = true;
            }
        }
        let count = task.candidates.iter().filter(|c| c.entry.selected).count();
        if count == 0 {
            return Err(MemoryError::ImportState);
        }
        if count > self.import_capacity()? {
            return Err(MemoryError::Capacity);
        }
        task.phase = MemoryImportPhase::Running;
        self.save_import(&task)?;
        Ok(task.view(None))
    }

    pub fn cancel_import(&self, id: ArtifactId) -> MemoryResult<MemoryImportSnapshot> {
        let _guard = self.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = self.import_task(id)?;
        if task.phase == MemoryImportPhase::Running {
            // A lost progress receipt can be at most one writer batch behind the journal.
            for candidate in task.candidates.iter_mut().filter(|c| c.pending()).take(BATCH) {
                candidate.imported = candidate.already_written(self, &candidate.origin(id))?;
            }
        }
        if matches!(task.phase, MemoryImportPhase::Preview | MemoryImportPhase::Running) {
            task.phase = MemoryImportPhase::Cancelled;
            self.save_import(&task)?;
        }
        Ok(task.view(None))
    }

    fn import_capacity(&self) -> MemoryResult<usize> {
        match self.fs.list_markdown_stamps(MAX_USER_NOTES) {
            Ok(paths) => Ok(MAX_USER_NOTES - paths.len()),
            Err(VaultFileError::NoteLimit { .. }) => Ok(0),
            Err(err) => Err(err.into()),
        }
    }
}

impl Candidate {
    fn pending(&self) -> bool {
        self.entry.selected && !self.imported && self.entry.issue.is_none()
    }

    fn origin(&self, task_id: ArtifactId) -> MemoryImportOrigin {
        MemoryImportOrigin {
            task_id,
            filename: self.entry.name.clone(),
            content_hash: self.body_hash.clone(),
        }
    }

    fn already_written(&self, vault: &Vault, origin: &MemoryImportOrigin) -> MemoryResult<bool> {
        // The creation event commits with the file and survives a later move or deletion.
        match vault.lock().index.creation_history(&self.id.to_string())? {
            Some(event) if event.import_source.as_ref() == Some(origin) => Ok(true),
            Some(_) => Err(MemoryError::ImportState),
            None => Ok(false),
        }
    }

    fn new(index: u32, path: PathBuf) -> Self {
        let name = path.file_name().and_then(|n| n.to_str()).unwrap_or("来源文件");
        Self {
            entry: MemoryImportEntry {
                index,
                name: safe_title(name).chars().take(255).collect(),
                title: String::new(),
                similar: false,
                duplicate: false,
                credentials: false,
                selected: false,
                issue: None,
                created_at: None,
                time_unknown: false,
            },
            path,
            id: MemoryId::new(),
            raw_hash: String::new(),
            body_hash: String::new(),
            imported: false,
        }
    }

    fn issue(&mut self, message: &str) {
        self.entry.issue = Some(message.into());
    }

    fn inspect(
        &mut self,
        bytes: &[u8],
        scope: MemoryScope,
        timestamp: UtcTimestamp,
        similar: &mut LiteralMatches,
        slots: &mut usize,
    ) -> MemoryResult<()> {
        let parsed = match note::parse(bytes) {
            Ok(note) => note,
            Err(message) => {
                self.issue(message);
                return Ok(());
            }
        };
        let unknown = parsed.created_at.is_none();
        let mut document = note::document(parsed, &self.path, scope, self.id, timestamp);
        let actor = WriteActor { kind: "settings_import".into(), ..Default::default() };
        provenance::stamp(&mut document, None, &actor, timestamp)?;
        let rendered = match render_with_weights(&document, false, false) {
            Ok(bytes) => bytes,
            Err(MemoryFormatError::TooLarge) => {
                self.issue("加上 Aura 属性后超过单条笔记上限。请缩短后重新选择。");
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        self.entry.credentials =
            [&rendered, std::str::from_utf8(bytes).expect("source encoding was verified")]
                .into_iter()
                .any(|s| aura_secret_scanner::detect_text(s).is_some())
                || self
                    .path
                    .file_name()
                    .and_then(|s| s.to_str())
                    .is_some_and(|s| aura_secret_scanner::detect_text(s).is_some());
        self.raw_hash = blake3::hash(bytes).to_hex().to_string();
        self.body_hash = import_body_hash(&document.body);
        let title = document.title();
        (self.entry.similar, self.entry.duplicate) = similar.compare_and_insert(
            self.body_hash.clone(),
            &title,
            &document.body,
            !self.entry.credentials,
        );
        self.entry.title = safe_title(&title).to_owned();
        self.entry.created_at = Some(document.metadata.created_at);
        self.entry.time_unknown = unknown;
        if *slots == 0 {
            self.issue("此 Vault 已无可用容量。请移出部分笔记后重新预览。");
        } else if !self.entry.credentials && !self.entry.duplicate {
            self.entry.selected = true;
            *slots -= 1;
        }
        Ok(())
    }
}

pub(crate) fn safe_title(value: &str) -> &str {
    if aura_secret_scanner::detect_text(value).is_some() {
        "疑似含凭据的导入文件"
    } else {
        value
    }
}

use super::*;
use std::time::{Duration, Instant};

const SCAN_SLICE: Duration = Duration::from_millis(120);

#[derive(Default)]
pub(crate) struct ImportState {
    scan: Option<Box<Scan>>,
    flight: Option<ArtifactId>,
    basis: Option<(ArtifactId, u64, u64)>,
    cache: LiteralMatches,
    #[cfg(test)]
    pub(super) metrics: Metrics,
}

#[derive(Default)]
pub(super) struct Metrics {
    #[cfg(test)]
    pub(super) enumerate: Duration,
    pub(super) synchronize: Duration,
    pub(super) read: Duration,
    pub(super) validate: Duration,
    #[cfg(test)]
    pub(super) tokenize: Duration,
    #[cfg(test)]
    pub(super) index: Duration,
    #[cfg(test)]
    pub(super) compare: Duration,
    pub(super) persist: Duration,
    #[cfg(test)]
    pub(super) reused: usize,
    #[cfg(test)]
    pub(super) cache_bytes: usize,
}

struct Scan {
    task: Task,
    rows: Option<Vec<(String, String)>>,
    cursor: usize,
    generation: u64,
    revision: u64,
    matches: LiteralMatches,
    slots: usize,
    scanned: usize,
    metrics: Metrics,
}

impl MemoryService {
    pub fn prepare_import(
        &self,
        vault: &Vault,
        request: &MemoryImportPrepare,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let start = Instant::now();
        let paths = Sources::new(&self.roots().global)?.enumerate(
            request.kind,
            request.mode,
            &request.paths,
        )?;
        if paths.is_empty() {
            return Err(MemoryError::ImportLocation);
        }
        let task = Task {
            id: ArtifactId::new(),
            owner: vault.scope(),
            mode: request.mode,
            timestamp: UtcTimestamp::now(),
            phase: MemoryImportPhase::Scanning,
            checked: 0,
            notes_created: 0,
            last_error: None,
            candidates: paths
                .into_iter()
                .enumerate()
                .map(|(index, file)| {
                    let mut item = Candidate::new(index as u32, file.path);
                    if let Some(issue) = file.issue {
                        item.issue(issue.message());
                    }
                    item
                })
                .collect(),
        };
        let elapsed = start.elapsed();
        let mut state = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        if vault.read_import()?.is_some_and(|task| {
            matches!(
                task.phase,
                MemoryImportPhase::Scanning
                    | MemoryImportPhase::Preview
                    | MemoryImportPhase::Running
            )
        }) {
            return Err(MemoryError::ImportState);
        }
        state.start(vault, task, elapsed)
    }

    pub fn switch_import_mode(
        &self,
        vault: &Vault,
        request: &MemoryImportSwitchMode,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let mut state = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        let mut task = vault.import_task(request.task_id)?;
        if !matches!(task.phase, MemoryImportPhase::Preview | MemoryImportPhase::Scanning) {
            return Err(MemoryError::ImportState);
        }
        let sources = Sources::new(&self.roots().global)?;
        task.mode = request.mode;
        task.notes_created = 0;
        task.last_error = None;
        for row in &mut task.candidates {
            let index = row.entry.index;
            let path = row.path.clone();
            let mut fresh = Candidate::new(index, path.clone());
            if let Err(issue) = sources.open(&path, request.mode) {
                fresh.issue(issue.message());
            }
            *row = fresh;
        }
        state.recheck(vault, task)
    }

    pub fn scan_import(
        &self,
        vault: &Vault,
        id: ArtifactId,
        after: u32,
    ) -> MemoryResult<MemoryImportSnapshot> {
        let mut scan = {
            vault.require_available()?;
            let mut state = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
            if state.flight.is_some() {
                return Err(MemoryError::ImportState);
            }
            let work = match state.scan.as_ref() {
                Some(scan) if scan.task.id == id => state.scan.take().expect("matching scan"),
                Some(_) => return Err(MemoryError::ImportState),
                None => {
                    let task = vault.import_task(id)?;
                    if task.phase != MemoryImportPhase::Scanning {
                        return Ok(task.view(Some(after)));
                    }
                    state.new_scan(task, Metrics::default())
                }
            };
            state.flight = Some(id);
            work
        };
        // File reads and tokenization never hold the task lock. Cancellation wins the
        // following publication race; a scan request cannot commit any notes.
        let outcome = scan.step(vault, &self.roots().global);
        let mut state = vault.import_lock.lock().unwrap_or_else(|e| e.into_inner());
        if state.flight != Some(id) {
            return vault.import_task(id).map(|task| task.view(None));
        }
        state.flight = None;
        let finished = outcome?;
        vault.require_available()?;
        if scan.generation != vault.active_project_generation().ok_or(MemoryError::ImportState)? {
            return Err(MemoryError::ImportState);
        }
        if scan.revision != vault.source_revision() {
            scan.matches.retain_vault();
            state.cache = scan.matches;
            return state.recheck(vault, scan.task);
        }
        if !finished {
            let result = scan.progress(Some(after));
            state.scan = Some(scan);
            return Ok(result);
        }
        scan.task.phase = MemoryImportPhase::Preview;
        let start = Instant::now();
        vault.save_import(&scan.task)?;
        scan.metrics.persist += start.elapsed();
        state.basis = Some((id, scan.generation, scan.revision));
        scan.matches.retain_vault();
        state.cache = scan.matches;
        #[cfg(test)]
        {
            scan.metrics.read += state.cache.reads;
            scan.metrics.validate += state.cache.validation;
            scan.metrics.tokenize = state.cache.extraction;
            scan.metrics.index = state.cache.indexing;
            scan.metrics.compare = state.cache.comparison;
            scan.metrics.reused = state.cache.reused;
            scan.metrics.cache_bytes = state.cache.cache_bytes();
            state.metrics = scan.metrics;
        }
        Ok(scan.task.view(Some(after)))
    }
}

impl ImportState {
    fn new_scan(&mut self, task: Task, metrics: Metrics) -> Box<Scan> {
        Box::new(Scan {
            task,
            rows: None,
            cursor: 0,
            generation: 0,
            revision: 0,
            matches: std::mem::take(&mut self.cache),
            slots: 0,
            scanned: 0,
            metrics,
        })
    }

    fn start(
        &mut self,
        vault: &Vault,
        task: Task,
        _elapsed: Duration,
    ) -> MemoryResult<MemoryImportSnapshot> {
        // A durable manifest is enough to restart checking; incomplete classifications
        // never become a confirmable preview, even across a process restart.
        let start = Instant::now();
        vault.save_import(&task)?;
        let metrics = Metrics {
            #[cfg(test)]
            enumerate: _elapsed,
            persist: start.elapsed(),
            ..Default::default()
        };
        self.basis = None;
        let result = task.view(None);
        self.scan = Some(self.new_scan(task, metrics));
        Ok(result)
    }

    pub(super) fn recheck(
        &mut self,
        vault: &Vault,
        mut task: Task,
    ) -> MemoryResult<MemoryImportSnapshot> {
        task.phase = MemoryImportPhase::Scanning;
        task.checked = 0;
        task.id = ArtifactId::new();
        self.start(vault, task, Duration::ZERO)
    }

    pub(super) fn matches(&self, vault: &Vault, id: ArtifactId) -> bool {
        self.basis.is_some_and(|(task, generation, revision)| {
            task == id
                && Some(generation) == vault.active_project_generation()
                && revision == vault.source_revision()
        })
    }

    pub(super) fn current(&self, after: Option<u32>) -> Option<MemoryImportSnapshot> {
        self.scan.as_ref().map(|work| work.progress(after))
    }

    pub(super) fn stop(&mut self) {
        self.basis = None;
        self.flight = None;
        if let Some(mut work) = self.scan.take() {
            work.matches.retain_vault();
            self.cache = work.matches;
        }
    }
}

impl Scan {
    fn progress(&self, after: Option<u32>) -> MemoryImportSnapshot {
        let mut result = self.task.view(after);
        if let (Some(task), Some(rows)) = (&mut result.task, &self.rows) {
            task.vault_checked = Some(self.cursor as u32);
            task.vault_total = Some(rows.len() as u32);
        }
        result
    }

    fn step(&mut self, vault: &Vault, global: &std::path::Path) -> MemoryResult<bool> {
        let start = Instant::now();
        if self.rows.is_none() {
            self.generation = vault.active_project_generation().ok_or(MemoryError::ImportState)?;
            vault.check_import_index()?;
            self.revision = vault.source_revision();
            self.slots = vault.import_capacity()?;
            self.rows = Some(vault.lock().index.files()?);
            self.metrics.synchronize += start.elapsed();
            self.matches.begin(self.generation);
        }
        let rows = self.rows.as_ref().expect("prepared index");
        let until = (self.cursor + 1024).min(rows.len());
        // Keep verified directory handles for one slice only. Every file is still opened
        // and hashed, even on a warm import or when its modification time is unchanged.
        let mut files = vault.fs.read_batch();
        while self.cursor < until {
            let (path, hash) = &rows[self.cursor];
            self.matches.verify(vault, &mut files, path, hash)?;
            self.cursor += 1;
            if self.cursor < rows.len() && start.elapsed() >= SCAN_SLICE {
                return Ok(false);
            }
        }
        drop(files);
        if self.cursor < rows.len() {
            return Ok(false);
        }
        if self.task.checked == 0 {
            self.matches.publish(rows);
        }
        let sources = Sources::new(global)?;
        let until = (self.task.checked + PAGE).min(self.task.candidates.len());
        while self.task.checked < until {
            let row = &mut self.task.candidates[self.task.checked];
            if row.entry.issue.is_none() || !row.raw_hash.is_empty() {
                let start = Instant::now();
                let contents = sources.read(&row.path, self.task.mode);
                self.metrics.read += start.elapsed();
                match contents {
                    Err(issue) => row.issue(issue.message()),
                    Ok(Contents::TooLarge) => row.issue("文件超过 1 MiB。请缩短后重新选择。"),
                    Ok(Contents::Bytes(bytes)) => {
                        self.scanned += bytes.len();
                        if self.scanned > source::MAX_BYTES {
                            return Err(MemoryError::ImportLimit);
                        }
                        let start = Instant::now();
                        let other = self.matches.extraction
                            + self.matches.indexing
                            + self.matches.comparison;
                        row.reinspect(
                            &bytes,
                            self.task.mode,
                            self.task.owner.scope(),
                            self.task.timestamp,
                            &mut self.matches,
                            &mut self.slots,
                        )?;
                        self.metrics.validate += start.elapsed().saturating_sub(
                            self.matches.extraction
                                + self.matches.indexing
                                + self.matches.comparison
                                - other,
                        );
                    }
                }
            }
            if row.entry.issue.is_some() {
                row.entry.selected = false;
            }
            self.task.checked += 1;
            if start.elapsed() >= SCAN_SLICE {
                break;
            }
        }
        if self.task.checked != self.task.candidates.len() {
            return Ok(false);
        }
        let start = Instant::now();
        vault.check_import_index()?;
        self.metrics.synchronize += start.elapsed();
        Ok(true)
    }
}

impl Candidate {
    fn reinspect(
        &mut self,
        bytes: &[u8],
        mode: MemoryImportMode,
        scope: MemoryScope,
        timestamp: UtcTimestamp,
        matches: &mut LiteralMatches,
        slots: &mut usize,
    ) -> MemoryResult<()> {
        if !self.raw_hash.is_empty() && blake3::hash(bytes).to_hex().as_str() != self.raw_hash {
            self.issue(SOURCE_CHANGED);
            return Ok(());
        }
        let mut checked = Candidate::new(self.entry.index, self.path.clone());
        checked.id = self.id;
        checked.inspect(bytes, mode, scope, timestamp, matches, slots)?;
        if self.entry.review == Some(true)
            || (!self.raw_hash.is_empty()
                && (self.entry.credentials != checked.entry.credentials
                    || self.entry.duplicate != checked.entry.duplicate
                    || self.entry.similar != checked.entry.similar))
        {
            if checked.entry.selected {
                *slots += 1;
            }
            checked.entry.review = Some(true);
            checked.entry.selected = false;
        }
        *self = checked;
        Ok(())
    }
}

impl Vault {
    pub(super) fn check_import_index(&self) -> MemoryResult<()> {
        let _sync = self.reserve_index_rebuild()?;
        self.synchronize_index(&mut self.lock(), false, false)
    }
}

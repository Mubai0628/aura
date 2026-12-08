//! Metadata-only records beside each independent derived SQLite cache, so that
//! rebuilding or deleting SQLite loses neither history nor its provenance. History
//! lives in bounded monthly segments; no body or credential is stored in them, and
//! no absent Vault is created for them. (`journal` keeps an unfinished batch's
//! prior bytes beside them only until that batch settles.)
use crate::{MemoryError, MemoryHistory, MemoryResult};
use aura_domain_common::{UtcTimestamp, WorkspacePath};
use aura_fs_tools::vault::{VaultChange, VaultFileSystem, VaultRead};
use std::{
    collections::{HashMap, HashSet},
    path::Path,
    sync::Mutex,
};

const SEGMENT_BYTES: usize = 640 * 1024;
/// A safety bound on files read at once; monthly segments stay far below it.
const MAX_FILES: usize = 10_000;

pub(crate) struct AuditLog {
    pub(crate) fs: VaultFileSystem,
    known: Mutex<Option<KnownHistory>>,
}

#[derive(Default)]
struct KnownHistory {
    hashes: HashSet<blake3::Hash>,
    latest: HashMap<String, MemoryHistory>,
}

impl KnownHistory {
    fn remember(&mut self, record: &MemoryHistory) {
        if self.latest.get(&record.path).is_none_or(|previous| previous.at <= record.at) {
            self.latest.insert(record.path.clone(), record.clone());
        }
    }
}

impl AuditLog {
    pub fn new(cache: &Path) -> MemoryResult<Self> {
        let stem =
            cache.file_stem().ok_or(MemoryError::Invalid("cache filename"))?.to_string_lossy();
        let root = cache.with_file_name(format!("{stem}.records"));
        Ok(Self {
            fs: VaultFileSystem::with_file_limit(root, crate::MAX_STORED_NOTE_BYTES as u64)?,
            known: Mutex::default(),
        })
    }

    pub fn append(&self, records: &[MemoryHistory]) -> MemoryResult<()> {
        if records.is_empty() {
            return Ok(());
        }
        let mut guard = self.known.lock().unwrap_or_else(|e| e.into_inner());
        let known = self.load_known(&mut guard)?;
        let mut added = HashSet::new();
        let mut fresh = vec![];
        for record in records {
            let bytes = encoded(record)?;
            let hash = blake3::hash(&bytes);
            if !known.hashes.contains(&hash) && added.insert(hash) {
                if bytes.len() + 2 > SEGMENT_BYTES {
                    return Err(MemoryError::Invalid(
                        "history record exceeds the 655360-byte segment limit",
                    ));
                }
                fresh.push((record, bytes));
            }
        }
        if fresh.is_empty() {
            return Ok(());
        }
        let now = UtcTimestamp::now().value();
        let month = format!("{:04}-{:02}", now.year(), u8::from(now.month()));
        let mut current = self.latest_segment(&month)?;
        let mut changes = vec![];
        for (_, bytes) in &fresh {
            if !current.fits(bytes) {
                let next = Segment::new(
                    current
                        .sequence
                        .checked_add(1)
                        .ok_or(MemoryError::Invalid("history segment sequence"))?,
                );
                if let Some(change) = current.change(&month)? {
                    changes.push(change);
                }
                current = next;
            }
            current.push(bytes);
        }
        if let Some(change) = current.change(&month)? {
            changes.push(change);
        }
        if let Err(error) = self.fs.apply(&changes) {
            // Re-read authoritative records after a compensating write may have failed.
            *guard = None;
            return Err(error.into());
        }
        known.hashes.extend(added);
        for (record, _) in fresh {
            known.remember(record);
        }
        Ok(())
    }

    pub fn latest_for(&self, paths: &[String]) -> MemoryResult<Vec<MemoryHistory>> {
        let mut guard = self.known.lock().unwrap_or_else(|e| e.into_inner());
        let known = self.load_known(&mut guard)?;
        Ok(paths.iter().filter_map(|path| known.latest.get(path).cloned()).collect())
    }

    fn load_known<'a>(
        &self,
        known: &'a mut Option<KnownHistory>,
    ) -> MemoryResult<&'a mut KnownHistory> {
        if known.is_none() {
            *known = Some(self.read_records()?.1);
        }
        Ok(known.as_mut().expect("loaded history"))
    }

    fn latest_segment(&self, month: &str) -> MemoryResult<Segment> {
        let root = self.fs.root().join("history");
        let mut sequence = 0;
        if root.try_exists()? {
            for item in std::fs::read_dir(root)? {
                let name = item?.file_name().to_string_lossy().into_owned();
                if let Some(number) = name
                    .strip_prefix(month)
                    .and_then(|rest| rest.strip_prefix('-'))
                    .and_then(|rest| rest.strip_suffix(".json"))
                    .and_then(|number| number.parse::<u32>().ok())
                {
                    sequence = sequence.max(number);
                }
            }
        }
        if sequence == 0 {
            return Ok(Segment::new(1));
        }
        Segment::existing(sequence, self.fs.read(&segment(month, sequence)?)?)
    }
    /// Every record once, oldest first. Earlier releases wrote one file per batch;
    /// those files are read the same way.
    pub fn all(&self) -> MemoryResult<Vec<MemoryHistory>> {
        let mut guard = self.known.lock().unwrap_or_else(|e| e.into_inner());
        let (records, known) = self.read_records()?;
        *guard = Some(known);
        Ok(records)
    }

    fn read_records(&self) -> MemoryResult<(Vec<MemoryHistory>, KnownHistory)> {
        let root = self.fs.root().join("history");
        if !root.try_exists()? {
            return Ok((Vec::new(), KnownHistory::default()));
        }
        let mut known = KnownHistory::default();
        let mut records = vec![];
        let mut files = 0;
        for item in std::fs::read_dir(root)? {
            let item = item?;
            if item.path().extension().is_none_or(|e| e != "json") {
                continue;
            }
            files += 1;
            if files > MAX_FILES {
                return Err(MemoryError::Invalid("history file bound exceeded"));
            }
            let path =
                WorkspacePath::parse(format!("history/{}", item.file_name().to_string_lossy()))
                    .map_err(|_| MemoryError::Invalid("history path"))?;
            for record in decode(&self.fs.read(&path)?.bytes)? {
                if known.hashes.insert(blake3::hash(&encoded(&record)?)) {
                    records.push(record);
                }
            }
        }
        records.sort_by_key(|r| r.at);
        for record in &records {
            known.remember(record);
        }
        Ok((records, known))
    }
}

struct Segment {
    sequence: u32,
    hash: Option<String>,
    bytes: Vec<u8>,
    changed: bool,
}

impl Segment {
    fn new(sequence: u32) -> Self {
        Self { sequence, hash: None, bytes: vec![b'['], changed: false }
    }

    fn existing(sequence: u32, read: VaultRead) -> MemoryResult<Self> {
        let content = read
            .bytes
            .trim_ascii()
            .strip_prefix(b"[")
            .and_then(|bytes| bytes.strip_suffix(b"]"))
            .ok_or(MemoryError::Invalid("history metadata"))?
            .trim_ascii();
        let mut segment = Self::new(sequence);
        segment.bytes.extend_from_slice(content);
        segment.hash = Some(read.hash);
        Ok(segment)
    }

    fn fits(&self, bytes: &[u8]) -> bool {
        // Leave a byte for the closing array delimiter.
        self.bytes.len() + usize::from(self.bytes.len() > 1) + bytes.len() < SEGMENT_BYTES
    }

    fn push(&mut self, bytes: &[u8]) {
        if self.bytes.len() > 1 {
            self.bytes.push(b',');
        }
        self.bytes.extend_from_slice(bytes);
        self.changed = true;
    }

    fn change(mut self, month: &str) -> MemoryResult<Option<VaultChange>> {
        if !self.changed {
            return Ok(None);
        }
        self.bytes.push(b']');
        Ok(Some(VaultChange {
            path: segment(month, self.sequence)?,
            expected_hash: self.hash,
            bytes: Some(self.bytes),
        }))
    }
}

fn segment(month: &str, sequence: u32) -> MemoryResult<WorkspacePath> {
    WorkspacePath::parse(format!("history/{month}-{sequence:04}.json"))
        .map_err(|_| MemoryError::Invalid("history path"))
}
fn encoded(record: &MemoryHistory) -> MemoryResult<Vec<u8>> {
    serde_json::to_vec(record).map_err(|_| MemoryError::Invalid("history metadata"))
}
fn decode(bytes: &[u8]) -> MemoryResult<Vec<MemoryHistory>> {
    serde_json::from_slice(bytes).map_err(|_| MemoryError::Invalid("history metadata"))
}

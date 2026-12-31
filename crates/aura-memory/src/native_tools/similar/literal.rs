use super::normalized_lines;
use crate::{MemoryResult, MemoryStatus, Vault};
use aura_domain_common::{MemoryId, WorkspacePath};
use aura_fs_tools::vault::{VaultFileError, VaultReadBatch};
use aura_memory_association_core::text::{TextConfig, TextEngine};
use std::{
    collections::{BTreeSet, HashMap, HashSet},
    sync::{Arc, OnceLock},
    time::{Duration, Instant},
};

const WORD_LIMIT: usize = 96;
const MIN_SHARED_WORDS: usize = 4;
const POSTING_LIMIT: usize = 384;
const MAX_CACHE_BYTES: usize = 48 * 1024 * 1024;
type Word = [u8; 32];
type Terms = Arc<[Word]>;

pub(crate) fn import_body_hash(body: &str) -> String {
    blake3::hash(normalized_lines(body).trim().as_bytes()).to_hex().to_string()
}

fn engine() -> &'static TextEngine {
    static ENGINE: OnceLock<TextEngine> = OnceLock::new();
    ENGINE.get_or_init(|| {
        TextEngine::bundled(TextConfig::default()).expect("bundled association dictionary")
    })
}

struct Feature {
    // The verified hash covers the id, title, body, status and all frontmatter.
    version: (MemoryId, String),
    body: String,
    words: Option<Terms>,
}

#[derive(Default)]
pub(crate) struct LiteralMatches {
    // This cache belongs to one open Vault. Only the verified prefix can enter an index.
    profile: Option<(u64, u64)>,
    cache: HashMap<String, Feature>,
    exact: HashSet<String>,
    notes: Vec<Terms>,
    postings: HashMap<Word, Vec<usize>>,
    base: usize,
    pub(crate) reads: Duration,
    pub(crate) validation: Duration,
    pub(crate) extraction: Duration,
    pub(crate) indexing: Duration,
    pub(crate) comparison: Duration,
    pub(crate) reused: usize,
}

impl LiteralMatches {
    pub(crate) fn begin(&mut self, generation: u64) {
        // The engine profile covers tokenizer rules, dictionary checksum and extraction limits.
        let profile = (engine().profile_id(), generation);
        if self.profile != Some(profile) {
            *self = Self { profile: Some(profile), ..Default::default() };
        }
        self.reads = Duration::ZERO;
        self.validation = Duration::ZERO;
        self.extraction = Duration::ZERO;
        self.indexing = Duration::ZERO;
        self.comparison = Duration::ZERO;
        self.reused = 0;
    }

    pub(crate) fn verify(
        &mut self,
        vault: &Vault,
        files: &mut VaultReadBatch<'_>,
        key: &str,
        hash: &str,
    ) -> MemoryResult<()> {
        let Ok(path) = WorkspacePath::parse(key) else {
            self.cache.remove(key);
            return Ok(());
        };
        vault.require_available()?;
        let start = Instant::now();
        let file = match files.read(&path) {
            Ok(file) => file,
            Err(VaultFileError::Io(e)) if e.kind() == std::io::ErrorKind::NotFound => {
                self.cache.remove(key);
                return Ok(());
            }
            Err(error) => return Err(error.into()),
        };
        self.reads += start.elapsed();
        vault.require_available()?;
        if file.hash != hash {
            self.cache.remove(key);
            // A preserved mtime can hide an external change from the initial stamp scan.
            vault.refresh_paths(&[path])?;
            return Ok(());
        }
        if self.cache.get(key).is_some_and(|prior| prior.version.1 == file.hash) {
            self.reused += 1;
            return Ok(());
        }
        self.cache.remove(key);
        let start = Instant::now();
        let Some(note) = std::str::from_utf8(&file.bytes)
            .ok()
            .and_then(|s| crate::parse(s).ok())
            .filter(|note| note.metadata.scope == vault.scope().scope())
        else {
            return Ok(());
        };
        let eligible =
            matches!(note.metadata.status, MemoryStatus::Active | MemoryStatus::Conflicted)
                && aura_secret_scanner::detect_text(&note.body).is_none();
        let body = import_body_hash(&note.body);
        self.validation += start.elapsed();
        let start = Instant::now();
        let words = eligible.then(|| sorted(words(&note.title(), &note.body)));
        self.extraction += start.elapsed();
        self.cache
            .insert(key.into(), Feature { version: (note.metadata.id, file.hash), body, words });
        Ok(())
    }

    pub(crate) fn publish(&mut self, rows: &[(String, String)]) {
        let start = Instant::now();
        self.cache.retain(|path, _| rows.binary_search_by(|row| row.0.cmp(path)).is_ok());
        self.exact.clear();
        let mut next = Vec::with_capacity(rows.len());
        for (path, _) in rows {
            if let Some(feature) = self.cache.get(path)
                && self.exact.insert(feature.body.clone())
                && let Some(words) = &feature.words
            {
                next.push(Arc::clone(words));
            }
        }
        // Refill affected postings in path order. This also promotes the 385th match when
        // an earlier one disappeared and handles a different first copy of an exact duplicate.
        let mut dirty = HashSet::new();
        for i in 0..self.notes.len().max(next.len()) {
            let old = self.notes.get(i);
            let new = next.get(i);
            if old.zip(new).is_some_and(|(a, b)| Arc::ptr_eq(a, b)) {
                continue;
            }
            for group in old.into_iter().chain(new) {
                dirty.extend(group.iter().copied());
            }
        }
        if !dirty.is_empty() {
            let rebuild = dirty.len() >= self.postings.len();
            if rebuild {
                self.postings.clear();
            } else {
                for word in &dirty {
                    self.postings.remove(word);
                }
            }
            for (i, terms) in next.iter().enumerate() {
                for word in terms.iter() {
                    if rebuild || dirty.contains(word) {
                        self.post(*word, i);
                    }
                }
            }
        }
        self.base = next.len();
        self.notes = next;
        self.indexing += start.elapsed();
    }

    fn post(&mut self, word: Word, index: usize) {
        let list = self.postings.entry(word).or_default();
        if list.len() < POSTING_LIMIT {
            list.push(index);
        }
    }

    pub(crate) fn compare_and_insert(
        &mut self,
        hash: String,
        title: &str,
        body: &str,
        eligible: bool,
    ) -> (bool, bool) {
        if !self.exact.insert(hash) {
            return (true, true);
        }
        let start = Instant::now();
        let terms = words(title, body);
        self.extraction += start.elapsed();
        let start = Instant::now();
        // Keep lexical order for equal posting lengths, just as in the uncached algorithm.
        let mut postings =
            terms.iter().filter_map(|word| self.postings.get(word)).collect::<Vec<_>>();
        postings.sort_by_key(|list| list.len());
        let terms = sorted(terms);
        let mut seen = HashSet::new();
        let similar = postings
            .into_iter()
            .take(8)
            .flatten()
            .take(POSTING_LIMIT)
            .any(|&i| seen.insert(i) && similar(&self.notes[i], &terms));
        self.comparison += start.elapsed();
        if eligible {
            let start = Instant::now();
            for &word in terms.iter() {
                self.post(word, self.notes.len());
            }
            self.notes.push(terms);
            self.indexing += start.elapsed();
        }
        (similar, false)
    }

    /// Drop source-derived postings before retaining the Vault's validated features.
    pub(crate) fn retain_vault(&mut self) {
        self.exact.clear();
        self.cache.retain(|_, feature| feature.words.is_some());
        while self.notes.len() > self.base {
            let row = self.notes.pop().expect("checked source index");
            for word in row.iter() {
                let Some(posting) = self.postings.get_mut(word) else { continue };
                if posting.last() == Some(&self.notes.len()) {
                    posting.pop();
                }
                if posting.is_empty() {
                    self.postings.remove(word);
                }
            }
        }
        if self.cache_bytes() > MAX_CACHE_BYTES {
            *self = Self::default();
        }
    }

    // Conservative accounting for allocated tables, hash strings, token arrays and postings.
    pub(crate) fn cache_bytes(&self) -> usize {
        self.cache.capacity() * (size_of::<Feature>() + size_of::<String>() + 8)
            + self
                .cache
                .iter()
                .map(|(path, entry)| {
                    path.capacity()
                        + entry.version.1.capacity()
                        + entry.body.capacity()
                        + entry.words.as_ref().map_or(0, |w| w.len() * size_of::<Word>() + 32)
                })
                .sum::<usize>()
            + self.postings.capacity() * (size_of::<Word>() + size_of::<Vec<usize>>() + 8)
            + self.postings.values().map(|p| p.capacity() * size_of::<usize>()).sum::<usize>()
            + self.notes.capacity() * size_of::<Terms>()
            + self.exact.capacity() * (size_of::<String>() + 72)
    }
}

fn similar(left: &[Word], right: &[Word]) -> bool {
    // overlap >= 4 and 4 * overlap >= 3 * union, with union = left + right - overlap.
    let needed = MIN_SHARED_WORDS.max((3 * (left.len() + right.len())).div_ceil(7));
    let (mut a, mut b, mut overlap) = (0, 0, 0);
    while overlap + (left.len() - a).min(right.len() - b) >= needed {
        match left[a].cmp(&right[b]) {
            std::cmp::Ordering::Less => a += 1,
            std::cmp::Ordering::Greater => b += 1,
            std::cmp::Ordering::Equal => {
                a += 1;
                b += 1;
                overlap += 1;
                if overlap == needed {
                    return true;
                }
            }
        }
    }
    false
}

fn sorted(mut words: Vec<Word>) -> Terms {
    words.sort_unstable();
    Arc::from(words)
}

fn words(title: &str, body: &str) -> Vec<Word> {
    let Ok(features) = engine().extract(title, body) else {
        return Vec::new();
    };
    let mut words = BTreeSet::new();
    for token in features.tokens {
        let word = token.canonical;
        if word.len() <= 64 && word.chars().nth(1).is_some() {
            words.insert(word);
        }
        if words.len() == WORD_LIMIT {
            break;
        }
    }
    words.into_iter().map(|word| *blake3::hash(word.as_bytes()).as_bytes()).collect()
}

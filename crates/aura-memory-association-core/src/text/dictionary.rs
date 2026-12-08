use super::{TextError, extract::Unit};
use std::collections::HashMap;
use std::hash::{BuildHasherDefault, Hasher};

const DICTIONARY: &str = include_str!("../../resources/jieba/dict.txt");

#[derive(Default)]
pub(super) struct StableHash(u64);
impl Hasher for StableHash {
    fn write(&mut self, bytes: &[u8]) {
        let mut h = if self.0 == 0 { 0xcbf29ce484222325 } else { self.0 };
        for b in bytes {
            h = (h ^ *b as u64).wrapping_mul(0x100000001b3)
        }
        self.0 = h
    }
    fn finish(&self) -> u64 {
        self.0
    }
}
pub(super) fn fingerprint(parts: &[&[u8]]) -> u64 {
    let mut h = StableHash::default();
    for p in parts {
        h.write(&(p.len() as u64).to_le_bytes());
        h.write(p)
    }
    h.finish()
}
#[derive(Clone, Copy)]
pub(super) struct DictEntry {
    log_frequency: f64,
    pub(super) frequency: u64,
    pub(super) proper: bool,
    pub(super) verb: bool,
}
pub(super) struct ChineseDictionary {
    pub(super) entries: HashMap<String, DictEntry, BuildHasherDefault<StableHash>>,
    log_total: f64,
    max_chars: usize,
}
impl ChineseDictionary {
    pub(super) fn parse() -> Result<Self, TextError> {
        let mut entries = HashMap::default();
        let mut total = 0u64;
        let mut max_chars = 1;
        for line in DICTIONARY.lines() {
            let mut p = line.split_whitespace();
            let Some(word) = p.next() else { continue };
            let Some(freq) = p.next().and_then(|x| x.parse::<u64>().ok()) else {
                return Err(TextError::InvalidDictionary);
            };
            let tag = p.next().unwrap_or("");
            if freq == 0 {
                continue;
            }
            total += freq;
            max_chars = max_chars.max(word.chars().count());
            entries.insert(
                word.to_owned(),
                DictEntry {
                    log_frequency: (freq as f64).ln(),
                    frequency: freq,
                    proper: tag.starts_with("nr") || tag == "nt" || tag == "nz",
                    verb: tag.starts_with('v'),
                },
            );
        }
        if total == 0 {
            return Err(TextError::InvalidDictionary);
        }
        Ok(Self { entries, log_total: (total as f64).ln(), max_chars })
    }
    pub(super) fn segment(&self, units: &[Unit]) -> Vec<(usize, usize)> {
        let n = units.len();
        let mut score = vec![f64::NEG_INFINITY; n + 1];
        let mut route = vec![0; n];
        score[n] = 0.0;
        for i in (0..n).rev() {
            let mut word = String::new();
            let mut best = score[i + 1] - self.log_total;
            let mut next = i + 1;
            for j in i..n.min(i + self.max_chars) {
                word.push(units[j].ch);
                if let Some(e) = self.entries.get(&word) {
                    let value = e.log_frequency - self.log_total + score[j + 1];
                    if value > best || value == best && j + 1 > next {
                        best = value;
                        next = j + 1
                    }
                }
            }
            score[i] = best;
            route[i] = next;
        }
        let (mut i, mut result) = (0, vec![]);
        while i < n {
            let end = route[i];
            result.push((i, end));
            i = end
        }
        result
    }
}

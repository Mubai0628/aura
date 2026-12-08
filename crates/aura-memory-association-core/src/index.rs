//! Bounded lexical + deterministic multi-table hyperplane LSH candidate index.
//! Approximate: exhausted budgets and omitted neighbors are explicit.
use crate::clustering::cosine;
use std::collections::{BTreeMap, BTreeSet};
#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Hash)]
pub struct Key {
    pub vault: u64,
    pub id: u64,
}
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum Scope {
    Global,
    Project(u64),
}
#[derive(Clone, Debug)]
pub struct Record {
    pub key: Key,
    pub scope: Scope,
    pub revision: u64,
    pub terms: Vec<String>,
    pub vector: Option<Vec<f32>>,
    pub space: String,
}
#[derive(Clone, Copy, Debug)]
pub struct Budget {
    pub lookups: usize,
    pub posting_visits: usize,
    pub distances: usize,
    pub keep: usize,
}
impl Default for Budget {
    fn default() -> Self {
        Self { lookups: 96, posting_visits: 384, distances: 512, keep: 64 }
    }
}
#[derive(Clone, Debug)]
pub struct Candidate {
    pub key: Key,
    pub seed_score: f64,
    pub cosine: Option<f64>,
}
#[derive(Clone, Debug)]
pub struct Candidates {
    pub candidates: Vec<Candidate>,
    pub lookups: usize,
    pub posting_visits: usize,
    pub distances: usize,
    pub truncated: bool,
    pub invalid_input: bool,
    pub hash_multiply_adds: usize,
}
pub struct CandidateIndex {
    project: Option<u64>,
    records: BTreeMap<Key, Record>,
    postings: BTreeMap<String, BTreeSet<Key>>,
    keys: BTreeMap<Key, Vec<String>>,
}
fn mix(mut v: u64) -> u64 {
    v ^= v >> 30;
    v = v.wrapping_mul(0xbf58476d1ce4e5b9);
    v ^= v >> 27;
    v = v.wrapping_mul(0x94d049bb133111eb);
    v ^ (v >> 31)
}
fn sign_hash(v: &[f32], table: u64) -> u16 {
    let mut sig = 0;
    for bit in 0..9 {
        let mut dot = 0.;
        for (i, x) in v.iter().enumerate() {
            let sign =
                if mix(0xA83D_u64 ^ table.wrapping_mul(773) ^ ((bit * 4099 + i) as u64)) & 1 == 0 {
                    1.
                } else {
                    -1.
                };
            dot += *x as f64 * sign;
        }
        if dot >= 0. {
            sig |= 1 << bit;
        }
    }
    sig
}
impl CandidateIndex {
    pub fn new(project: Option<u64>) -> Self {
        Self { project, records: BTreeMap::new(), postings: BTreeMap::new(), keys: BTreeMap::new() }
    }
    fn allowed(&self, s: Scope) -> bool {
        match s {
            Scope::Global => true,
            Scope::Project(p) => self.project == Some(p),
        }
    }
    pub fn len(&self) -> usize {
        self.records.len()
    }
    pub fn is_empty(&self) -> bool {
        self.records.is_empty()
    }
    pub fn record(&self, k: Key) -> Option<&Record> {
        self.records.get(&k)
    }
    pub fn remove(&mut self, key: Key) {
        if let Some(keys) = self.keys.remove(&key) {
            for k in keys {
                if let Some(p) = self.postings.get_mut(&k) {
                    p.remove(&key);
                    if p.is_empty() {
                        self.postings.remove(&k);
                    }
                }
            }
        }
        self.records.remove(&key);
    }
    pub fn upsert(&mut self, r: Record) -> Result<(), &'static str> {
        if !self.allowed(r.scope) {
            return Err("scope forbidden");
        }
        if r.terms.len() > 512 || r.terms.iter().any(|s| s.len() > 1024) {
            return Err("term input bound exceeded");
        }
        if let Some(v) = &r.vector
            && (v.len() > 8192 || cosine(v, v).is_none())
        {
            return Err("invalid vector");
        }
        let mut keys: BTreeSet<_> = r.terms.iter().map(|s| format!("w:{s}")).collect();
        if let Some(v) = &r.vector {
            for table in 0..3 {
                keys.insert(format!("v:{}:{}:{table}:{}", r.space, v.len(), sign_hash(v, table)));
            }
        }
        self.remove(r.key);
        for k in &keys {
            self.postings.entry(k.clone()).or_default().insert(r.key);
        }
        self.keys.insert(r.key, keys.into_iter().collect());
        self.records.insert(r.key, r);
        Ok(())
    }
    pub fn query(&self, q: &Record, b: Budget) -> Candidates {
        let mut out = Candidates {
            candidates: Vec::new(),
            lookups: 0,
            posting_visits: 0,
            distances: 0,
            truncated: false,
            invalid_input: false,
            hash_multiply_adds: 0,
        };
        if !self.allowed(q.scope) {
            return out;
        }
        if q.terms.len() > 512
            || q.terms.iter().any(|s| s.len() > 1024)
            || q.vector.as_ref().is_some_and(|v| v.len() > 8192 || cosine(v, v).is_none())
        {
            out.invalid_input = true;
            out.truncated = true;
            return out;
        }
        if b.lookups == 0 || b.posting_visits == 0 || b.keep == 0 {
            out.truncated = !self.records.is_empty();
            return out;
        }
        let mut keys: BTreeSet<String> =
            q.terms.iter().take(512).map(|s| format!("w:{s}")).collect();
        if let Some(v) = &q.vector {
            out.hash_multiply_adds = 27 * v.len();
            for table in 0..3 {
                let sig = sign_hash(v, table);
                keys.insert(format!("v:{}:{}:{table}:{sig}", q.space, v.len()));
                for bit in 0..9 {
                    keys.insert(format!("v:{}:{}:{table}:{}", q.space, v.len(), sig ^ (1 << bit)));
                }
            }
        }
        let mut lists = Vec::new();
        for k in keys {
            if out.lookups >= b.lookups {
                out.truncated = true;
                break;
            }
            out.lookups += 1;
            if let Some(p) = self.postings.get(&k) {
                lists.push((k, p));
            }
        }
        lists.sort_by(|a, b| a.1.len().cmp(&b.1.len()).then(a.0.cmp(&b.0)));
        let mut scores: BTreeMap<Key, f64> = BTreeMap::new();
        for (k, p) in lists {
            let len = p.len();
            // Logical visit count is bounded. BTreeSet::range avoids allocating/copying
            // a high-frequency posting; finding nth is O(start), so use fixed key pivot.
            let lo = p.first().expect("posting has entries").id;
            let hi = p.last().expect("posting has entries").id;
            let span = hi.saturating_sub(lo);
            let offset = if span == u64::MAX { mix(q.key.id) } else { mix(q.key.id) % (span + 1) };
            let pivot = Key { vault: q.key.vault, id: lo.saturating_add(offset) };
            let it = p.range(pivot..).chain(p.range(..pivot));
            for target in it {
                if out.posting_visits >= b.posting_visits {
                    out.truncated = true;
                    break;
                }
                out.posting_visits += 1;
                if *target == q.key {
                    continue;
                }
                let lexical = k.starts_with("w:");
                let vote = if lexical {
                    1. + ((self.records.len() + 1) as f64 / (len + 1) as f64).ln()
                } else {
                    0.35
                };
                *scores.entry(*target).or_default() += vote;
            }
            if out.posting_visits >= b.posting_visits {
                out.truncated = true;
                break;
            }
        }
        let mut prelim: Vec<_> = scores.into_iter().collect();
        prelim.sort_by(|a, b| b.1.total_cmp(&a.1).then(a.0.cmp(&b.0)));
        for (key, lex) in prelim {
            let r = &self.records[&key];
            let mut sim = None;
            if let (Some(a), Some(c)) = (&q.vector, &r.vector)
                && q.space == r.space
            {
                if out.distances >= b.distances {
                    out.truncated = true;
                } else {
                    out.distances += 1;
                    sim = cosine(a, c);
                }
            }
            let seed = lex.ln_1p() * 0.25 + sim.unwrap_or(0.).max(0.);
            out.candidates.push(Candidate { key, seed_score: seed, cosine: sim });
        }
        out.candidates
            .sort_by(|a, b| b.seed_score.total_cmp(&a.seed_score).then(a.key.cmp(&b.key)));
        if out.candidates.len() > b.keep {
            out.candidates.truncate(b.keep);
            out.truncated = true
        }
        out
    }
    pub fn logical_postings(&self) -> usize {
        self.postings.values().map(|p| p.len()).sum()
    }
}
#[cfg(test)]
mod tests {
    use super::*;
    fn rec(id: u64, s: Scope) -> Record {
        Record {
            key: Key { vault: 1, id },
            scope: s,
            revision: 1,
            terms: vec!["周岚".into()],
            vector: Some(vec![1., 0.]),
            space: "x".into(),
        }
    }
    #[test]
    fn scope_and_budgets() {
        let mut x = CandidateIndex::new(Some(1));
        assert!(x.upsert(rec(9, Scope::Project(2))).is_err());
        for i in 0..100 {
            x.upsert(rec(i, Scope::Project(1))).expect("fixture result");
        }
        let q = x.query(
            &rec(1, Scope::Project(1)),
            Budget { lookups: 3, posting_visits: 7, distances: 4, keep: 2 },
        );
        assert!(q.posting_visits <= 7 && q.distances <= 4 && q.candidates.len() <= 2);
        assert!(q.truncated);
    }
    #[test]
    fn updating_removes_old_terms() {
        let mut x = CandidateIndex::new(Some(1));
        x.upsert(rec(1, Scope::Global)).expect("fixture result");
        let mut y = rec(1, Scope::Global);
        y.terms = vec!["墨舟".into()];
        y.vector = None;
        x.upsert(y).expect("fixture result");
        let mut q = rec(2, Scope::Global);
        q.vector = None;
        assert!(x.query(&q, Budget::default()).candidates.is_empty());
    }
    #[test]
    fn query_bounds_and_zero_work_are_explicit() {
        let x = CandidateIndex::new(None);
        let mut r = rec(1, Scope::Global);
        r.vector = Some(vec![f32::NAN]);
        assert!(x.query(&r, Budget::default()).invalid_input);
        r.vector = Some(vec![1., 0.]);
        let q = x.query(&r, Budget { lookups: 0, ..Budget::default() });
        assert_eq!(q.hash_multiply_adds, 0);
    }
}

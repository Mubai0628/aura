use crate::{Note, NoteKey, Scope, VectorEvidence, evidence::Corpus, relation::cosine};
use std::collections::{BTreeMap, BTreeSet};

pub const MAX_LOOKUPS: usize = 96;
pub const MAX_POSTINGS: usize = 384;
pub const MAX_DISTANCES: usize = 512;
pub const MAX_CANDIDATES: usize = 64;
const TABLES: u8 = 3;
const BITS: u16 = 9;
const VECTOR_VOTE: f64 = 0.35;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct CandidateWork {
    pub lookups: usize,
    pub postings: usize,
    pub distances: usize,
    pub candidates: usize,
    pub truncated: bool,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
pub(crate) enum Token {
    Vector(u8, u16),
}

/// Vector buckets only; word postings are shared with the corpus statistics.
#[derive(Default)]
pub(crate) struct Candidates {
    vector_postings: BTreeMap<Token, BTreeSet<NoteKey>>,
}

fn mix(mut v: u64) -> u64 {
    v ^= v >> 30;
    v = v.wrapping_mul(0xbf58476d1ce4e5b9);
    v ^= v >> 27;
    v = v.wrapping_mul(0x94d049bb133111eb);
    v ^ (v >> 31)
}

fn sign_hash(unit: &[f32], table: u8) -> u16 {
    let mut signature = 0;
    for bit in 0..BITS {
        let mut dot = 0.0;
        for (i, x) in unit.iter().enumerate() {
            let flip = mix(0xA83D_u64
                ^ u64::from(table).wrapping_mul(773)
                ^ (u64::from(bit) * 4099 + i as u64))
                & 1;
            dot += f64::from(*x) * if flip == 0 { 1.0 } else { -1.0 };
        }
        if dot >= 0.0 {
            signature |= 1 << bit;
        }
    }
    signature
}

/// Deterministic hyperplane buckets: three tables of nine signed projections.
pub(crate) fn signature(vector: &VectorEvidence) -> impl Iterator<Item = Token> + '_ {
    let unit = match vector {
        VectorEvidence::Current { unit, .. } => Some(unit),
        _ => None,
    };
    (0..TABLES)
        .filter_map(move |table| unit.map(|unit| Token::Vector(table, sign_hash(unit, table))))
}

/// The query's own buckets, then every bucket at Hamming distance one.
fn probes(vector: &VectorEvidence) -> Vec<Token> {
    let own = signature(vector).collect::<Vec<_>>();
    let mut keys = own.clone();
    for Token::Vector(table, hash) in own {
        keys.extend((0..BITS).map(|bit| Token::Vector(table, hash ^ (1 << bit))));
    }
    keys
}

enum Posting<'a> {
    Word(&'a BTreeSet<NoteKey>),
    Vector(&'a BTreeSet<NoteKey>),
}

impl<'a> Posting<'a> {
    fn keys(&self) -> &'a BTreeSet<NoteKey> {
        match *self {
            Self::Word(keys) | Self::Vector(keys) => keys,
        }
    }
}

impl Candidates {
    pub fn insert(&mut self, note: &Note) {
        if !note.active {
            return;
        }
        for token in signature(&note.vector) {
            self.vector_postings.entry(token).or_default().insert(note.key.clone());
        }
    }

    pub fn remove(&mut self, note: &Note) {
        for token in signature(&note.vector) {
            if let Some(keys) = self.vector_postings.get_mut(&token) {
                keys.remove(&note.key);
                if keys.is_empty() {
                    self.vector_postings.remove(&token);
                }
            }
        }
    }

    pub fn vector_neighbors(&self, token: &Token) -> Option<&BTreeSet<NoteKey>> {
        self.vector_postings.get(token)
    }

    /// Bounded candidate search: word and vector postings vote, the shortest posting first,
    /// then exact distances rank the leading candidates.
    pub fn query(
        &self,
        projection: &Scope,
        note: &Note,
        notes: &BTreeMap<NoteKey, Note>,
        corpus: &Corpus,
        space: Option<&str>,
        distance_limit: usize,
    ) -> (Vec<NoteKey>, CandidateWork) {
        let mut work = CandidateWork::default();
        let mut lists = Vec::new();
        let common = aura_memory_association_core::text::common_df_threshold(
            corpus.count(&note.key.vault).max(1),
        );
        let vectors = if space.is_some() { probes(&note.vector) } else { Vec::new() };
        let words = note.terms.iter().map(|term| (term, corpus.affected(term)));
        let vector_lists = vectors.iter().map(|token| (token, self.vector_postings.get(token)));
        for (order, posting) in vector_lists
            .map(|(token, keys)| (format!("{token:?}"), keys.map(Posting::Vector)))
            .chain(words.map(|(term, keys)| (term.clone(), keys.map(Posting::Word))))
            .enumerate()
        {
            if work.lookups == MAX_LOOKUPS {
                work.truncated = true;
                break;
            }
            work.lookups += 1;
            if let (key, Some(posting)) = posting {
                // A too-common word anchors nothing (A3); voting on it would make most of the
                // Vault a candidate and multiply scoring and dependent work.
                if matches!(posting, Posting::Word(_)) && posting.keys().len() >= common {
                    continue;
                }
                lists.push((posting.keys().len(), order, key, posting));
            }
        }
        lists.sort_by(|a, b| (a.0, &a.2, a.1).cmp(&(b.0, &b.2, b.1)));
        let records = notes.len();
        let mut votes = BTreeMap::<&NoteKey, f64>::new();
        'lists: for (length, _, _, posting) in lists {
            let vote = match posting {
                Posting::Word(_) => 1.0 + ((records + 1) as f64 / (length + 1) as f64).ln(),
                Posting::Vector(_) => VECTOR_VOTE,
            };
            let keys = posting.keys();
            for target in keys.range(&note.key..).chain(keys.range(..&note.key)) {
                if work.postings == MAX_POSTINGS {
                    work.truncated = true;
                    break 'lists;
                }
                work.postings += 1;
                if target == &note.key || !projection.permits(&note.key.scope, &target.scope) {
                    continue;
                }
                *votes.entry(target).or_default() += vote;
            }
        }
        let mut ranked = votes.into_iter().collect::<Vec<_>>();
        ranked.sort_by(|(ka, a), (kb, b)| b.total_cmp(a).then_with(|| ka.cmp(kb)));
        let distance_limit = MAX_DISTANCES.min(distance_limit);
        let mut seeded = Vec::with_capacity(ranked.len());
        for (key, lexical) in ranked {
            let Some(target) = notes.get(key).filter(|target| target.active) else { continue };
            let similarity = match space {
                Some(space)
                    if matches!(note.vector, VectorEvidence::Current { .. })
                        && matches!(target.vector, VectorEvidence::Current { .. }) =>
                {
                    if work.distances == distance_limit {
                        work.truncated = true;
                        None
                    } else {
                        work.distances += 1;
                        cosine(note, target, space)
                    }
                }
                _ => None,
            };
            let seed = lexical.ln_1p() * 0.25 + f64::from(similarity.unwrap_or(0.0).max(0.0));
            seeded.push((seed, key.clone()));
        }
        seeded.sort_by(|(a, ka), (b, kb)| b.total_cmp(a).then_with(|| ka.cmp(kb)));
        work.truncated |= seeded.len() > MAX_CANDIDATES;
        seeded.truncate(MAX_CANDIDATES);
        work.candidates = seeded.len();
        (seeded.into_iter().map(|(_, key)| key).collect(), work)
    }
}

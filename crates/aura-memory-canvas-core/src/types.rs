use crate::evidence::LexicalEvidence;
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    sync::Arc,
};

#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Scope {
    #[default]
    Global,
    Project(String),
}

impl Scope {
    pub fn permits(&self, a: &Scope, b: &Scope) -> bool {
        match self {
            Self::Global => a == self && b == self,
            Self::Project(_) => {
                (a == self && (b == self || *b == Self::Global))
                    || (*a == Self::Global && b == self)
            }
        }
    }

    pub fn contains(&self, scope: &Self) -> bool {
        *scope == Self::Global || self == scope
    }
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Ord, PartialOrd, Hash, Serialize, Deserialize)]
pub struct NoteKey {
    pub scope: Scope,
    pub vault: String,
    pub id: String,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub struct Note {
    pub key: NoteKey,
    pub content_hash: String,
    pub active: bool,
    pub engineering: BTreeSet<String>,
    pub terms: BTreeSet<String>,
    pub tags: BTreeSet<String>,
    pub sources: BTreeSet<String>,
    pub day: Option<i64>,
    pub modified_day: Option<i64>,
    pub vector: VectorEvidence,
    pub text: Option<Arc<LexicalEvidence>>,
    pub(crate) version: u64,
    pub explicit: Vec<Explicit>,
}

impl Note {
    pub fn new(key: NoteKey, content_hash: String, active: bool) -> Self {
        Self { key, content_hash, active, ..Self::default() }
    }

    pub fn extract(&mut self, title: &str, body: &str) {
        if let Some(text) = LexicalEvidence::extract(title, body) {
            (self.engineering, self.terms) = text.candidate_keys();
            self.text = Some(Arc::new(text));
        }
    }
}

#[derive(Clone, Debug, PartialEq)]
pub struct Segment {
    pub input_hash: String,
    pub start: usize,
    pub end: usize,
    pub vector: Vec<f32>,
}

#[derive(Clone, Debug, Default, PartialEq)]
pub enum VectorEvidence {
    #[default]
    Disabled,
    Uncalibrated,
    Missing,
    Pending,
    Failed,
    Stale,
    Incompatible,
    Current {
        space: String,
        unit: Vec<f32>,
        segments: Arc<[Segment]>,
        revision: String,
    },
}

impl VectorEvidence {
    pub fn revision(&self) -> &str {
        match self {
            Self::Disabled => "disabled",
            Self::Uncalibrated => "uncalibrated",
            Self::Missing => "missing",
            Self::Pending => "pending",
            Self::Failed => "failed",
            Self::Stale => "stale",
            Self::Incompatible => "incompatible",
            Self::Current { revision, .. } => revision,
        }
    }
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum Relation {
    Association,
}

#[derive(Clone, Copy, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum ExplicitKind {
    Related,
    Supersedes,
    Conflicts,
    Wikilink,
    ChangedStatement,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Explicit {
    pub kind: ExplicitKind,
    pub target: NoteKey,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct EvidenceSpan {
    pub title: bool,
    pub start: u32,
    pub end: u32,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SharedWord {
    pub term: String,
    pub left: Vec<EvidenceSpan>,
    pub right: Vec<EvidenceSpan>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct SegmentPair {
    pub left: EvidenceSpan,
    pub right: EvidenceSpan,
    pub cosine: f64,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Facet {
    pub core: f32,
    pub weighted: f32,
    pub strength: f32,
    pub context: [f32; 4],
    pub terms: Vec<SharedWord>,
    pub shared_strength: f64,
    pub similarity: Option<f64>,
    pub coverage: Option<[f64; 2]>,
    pub best_segments: Option<SegmentPair>,
    pub sampled: bool,
    pub health: String,
    pub word_only: bool,
    pub enter: f64,
    pub exit: f64,
    pub retained: bool,
    pub inferred_change: Option<(bool, f64)>,
}

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd, Serialize, Deserialize)]
pub struct Pair(pub NoteKey, pub NoteKey);

impl Pair {
    pub fn new(a: &NoteKey, b: &NoteKey) -> Self {
        if a <= b { Self(a.clone(), b.clone()) } else { Self(b.clone(), a.clone()) }
    }

    pub fn other<'a>(&'a self, key: &NoteKey) -> &'a NoteKey {
        if &self.0 == key { &self.1 } else { &self.0 }
    }
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Edge {
    pub pair: Pair,
    pub left_hash: String,
    pub right_hash: String,
    pub vector_stamps: [String; 2],
    pub fingerprint: String,
    pub auto: BTreeMap<Relation, Facet>,
    pub explicit: BTreeSet<(ExplicitKind, bool)>,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct TopicPolicy {
    pub space: String,
    pub calibration: aura_memory_association_core::Calibration,
}

#[derive(Clone, Debug, PartialEq, Serialize, Deserialize)]
pub struct Policy {
    pub topic: Option<TopicPolicy>,
    pub ordinary_rare_words: bool,
}

impl Default for Policy {
    fn default() -> Self {
        Self { topic: None, ordinary_rare_words: true }
    }
}

#[derive(Clone, Debug, Default, PartialEq, Serialize, Deserialize)]
pub struct CompactOwner {
    #[serde(rename = "s", default, skip_serializing_if = "Vec::is_empty")]
    pub seen: Vec<u32>,
    #[serde(rename = "p", default, skip_serializing_if = "Vec::is_empty")]
    pub proposed: Vec<u32>,
    #[serde(rename = "i", default, skip_serializing_if = "Vec::is_empty")]
    pub inferred: Vec<(u32, bool, f64)>,
}

pub fn radius(degree: usize) -> f64 {
    let fraction = ((degree as f64 + 1.0).ln() / 65.0_f64.ln()).min(1.0);
    (36.0 + (576.0 - 36.0) * fraction).sqrt()
}

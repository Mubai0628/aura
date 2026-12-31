use super::{
    labels::CachedLabels,
    source::{Record, Source},
};
use crate::MemoryResult;
use aura_memory_canvas_core::{CompactOwner, Edge, VectorEvidence};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

pub(super) const DERIVED_VERSION: u16 = 4;

#[derive(Serialize, Deserialize)]
pub(super) struct Cached {
    pub version: u16,
    pub fingerprint: String,
    pub edges: Vec<Edge>,
    #[serde(default)]
    pub vault_digest: Option<String>,
    #[serde(default)]
    pub corpus_hash: Option<String>,
    #[serde(default)]
    pub owners: Option<Vec<CompactOwner>>,
    #[serde(default)]
    pub labels: Option<CachedLabels>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub left_title_overrides: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "BTreeMap::is_empty")]
    pub right_title_overrides: BTreeMap<String, String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub left_incompatible_vectors: Vec<String>,
    #[serde(default, skip_serializing_if = "Vec::is_empty")]
    pub right_incompatible_vectors: Vec<String>,
}

pub(super) fn vault_state_digest(
    fingerprint: &str,
    auto_tags: bool,
    left: &Source,
    right: Option<&Source>,
) -> MemoryResult<String> {
    let mut hasher = blake3::Hasher::new();
    let mut feed = |bytes: &[u8]| {
        hasher.update(bytes);
    };
    feed(&DERIVED_VERSION.to_le_bytes());
    feed(&(fingerprint.len() as u64).to_le_bytes());
    feed(fingerprint.as_bytes());
    feed(&[u8::from(auto_tags)]);
    feed(&aura_memory_association_core::FrozenConfig::embedded().version.to_le_bytes());
    left.vault_digest(&mut feed)?;
    match right {
        None => feed(&[0]),
        Some(right) => {
            feed(&[1]);
            right.vault_digest(&mut feed)?;
        }
    }
    Ok(hasher.finalize().to_hex().to_string())
}

pub(super) fn collect_title_overrides(
    records: &BTreeMap<String, Record>,
) -> BTreeMap<String, String> {
    records
        .iter()
        .filter(|(_, record)| record.title != record.canonical_title)
        .map(|(path, record)| (path.clone(), record.title.clone()))
        .collect()
}

pub(super) fn collect_incompatible_vectors(
    source: &Source,
    records: &BTreeMap<String, Record>,
) -> Vec<String> {
    records
        .iter()
        .filter(|(path, record)| {
            source.vectors.has_current_row(path, &record.note.content_hash)
                && matches!(record.note.vector, VectorEvidence::Incompatible)
        })
        .map(|(path, _)| path.clone())
        .collect()
}

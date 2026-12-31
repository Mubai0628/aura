use super::source::Record;
use crate::{GraphTag, GraphTagSource};
use aura_domain_common::ArtifactId;
use aura_memory_association_core::{
    FrozenConfig,
    clustering::{ClusterConfig, Clusterer, TopicChunk, topic_vector},
};
use aura_memory_canvas_core::{NoteKey, TopicPolicy, VectorEvidence};
use serde::{Deserialize, Serialize};
use std::collections::{BTreeMap, BTreeSet, VecDeque};

const STAGE: usize = 32;

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub(super) struct CachedLabels {
    pub auto_tags: bool,
    pub space: Option<String>,
    pub corpus_hash: String,
    pub epoch: Option<String>,
    pub current: Vec<(NoteKey, GraphTag)>,
}

pub(super) fn label_corpus_hash(
    auto_tags: bool,
    policy: Option<&TopicPolicy>,
    records: &BTreeMap<String, Record>,
) -> String {
    let mut hasher = blake3::Hasher::new();
    let feed_str = |h: &mut blake3::Hasher, s: &str| {
        let b = s.as_bytes();
        h.update(&(b.len() as u64).to_le_bytes());
        h.update(b);
    };
    let active_policy = policy.filter(|_| auto_tags);
    hasher.update(&[u8::from(auto_tags)]);
    let config = FrozenConfig::embedded();
    hasher.update(&config.version.to_le_bytes());
    hasher.update(&(config.cluster_min_members as u64).to_le_bytes());
    hasher.update(&(config.topic_max_chunks as u64).to_le_bytes());
    let Some(policy) = active_policy else {
        hasher.update(&[0]);
        return hasher.finalize().to_hex().to_string();
    };
    hasher.update(&[1]);
    feed_str(&mut hasher, &policy.space);
    hasher.update(&policy.calibration.cluster_join.to_le_bytes());
    let mut entries: Vec<&Record> = records
        .values()
        .filter(|record| {
            record.note.active
                && matches!(
                    &record.note.vector,
                    VectorEvidence::Current { space, .. } if space == &policy.space
                )
        })
        .collect();
    entries.sort_by(|a, b| a.note.key.cmp(&b.note.key));
    hasher.update(&(entries.len() as u64).to_le_bytes());
    for record in entries {
        let VectorEvidence::Current { segments, unit, .. } = &record.note.vector else {
            continue;
        };
        match &record.note.key.scope {
            aura_memory_canvas_core::Scope::Global => {
                hasher.update(&[0]);
            }
            aura_memory_canvas_core::Scope::Project(id) => {
                hasher.update(&[1]);
                feed_str(&mut hasher, id);
            }
        }
        feed_str(&mut hasher, &record.note.key.vault);
        feed_str(&mut hasher, &record.note.key.id);
        feed_str(&mut hasher, &record.note.content_hash);
        feed_str(&mut hasher, record.note.vector.revision());
        hasher.update(&(unit.len() as u64).to_le_bytes());
        hasher.update(&(segments.len() as u64).to_le_bytes());
        for segment in segments.iter() {
            feed_str(&mut hasher, &segment.input_hash);
        }
        if let Some(text) = &record.note.text {
            let terms = text.label_terms();
            hasher.update(&(terms.len() as u64).to_le_bytes());
            for term in terms {
                feed_str(&mut hasher, &term);
            }
        } else {
            hasher.update(&0u64.to_le_bytes());
        }
    }
    hasher.finalize().to_hex().to_string()
}

#[derive(Default)]
pub(super) struct Labels {
    source: Option<(u64, u64)>,
    epoch: Option<String>,
    registry: Option<Clusterer>,
    current: BTreeMap<NoteKey, GraphTag>,
    ids: BTreeMap<NoteKey, u64>,
    signatures: BTreeMap<NoteKey, String>,
    document_frequency: BTreeMap<String, usize>,
    work: VecDeque<(NoteKey, String)>,
}

impl Labels {
    pub fn get(&self, key: &NoteKey) -> Option<&GraphTag> {
        self.current.get(key)
    }

    pub fn pending(&self) -> bool {
        !self.work.is_empty()
    }

    pub fn rebind_source(&mut self, source: (u64, u64)) {
        if self.source.is_some() {
            self.source = Some(source);
        }
    }

    pub fn rehash_key(&mut self, key: &NoteKey, new_hash: &str) {
        if let Some(sig) = self.signatures.get_mut(key) {
            *sig = new_hash.to_owned();
        }
    }

    pub fn snapshot_settled(
        &self,
        auto_tags: bool,
        policy: Option<&TopicPolicy>,
        records: &BTreeMap<String, Record>,
    ) -> CachedLabels {
        CachedLabels {
            auto_tags,
            space: policy.filter(|_| auto_tags).map(|p| p.space.clone()),
            corpus_hash: label_corpus_hash(auto_tags, policy, records),
            epoch: self.epoch.clone(),
            current: self.current.iter().map(|(k, v)| (k.clone(), v.clone())).collect(),
        }
    }

    pub fn restore_settled_trusted(
        &mut self,
        auto_tags: bool,
        policy: Option<&TopicPolicy>,
        source: (u64, u64),
        cached: CachedLabels,
    ) -> bool {
        let expected_space = policy.filter(|_| auto_tags).map(|p| p.space.as_str());
        if cached.auto_tags != auto_tags || cached.space.as_deref() != expected_space {
            return false;
        }
        self.source = Some(source);
        self.epoch = cached.epoch;
        self.current = cached.current.into_iter().collect();
        self.work.clear();
        self.registry = None;
        self.ids.clear();
        self.signatures.clear();
        self.document_frequency.clear();
        true
    }

    pub fn restore_settled(
        &mut self,
        auto_tags: bool,
        policy: Option<&TopicPolicy>,
        source: (u64, u64),
        records: &BTreeMap<String, Record>,
        cached: CachedLabels,
    ) -> bool {
        let expected_space = policy.filter(|_| auto_tags).map(|p| p.space.as_str());
        if cached.auto_tags != auto_tags || cached.space.as_deref() != expected_space {
            return false;
        }
        if cached.corpus_hash != label_corpus_hash(auto_tags, policy, records) {
            return false;
        }
        self.source = Some(source);
        self.epoch = cached.epoch;
        self.current = cached.current.into_iter().collect();
        self.work.clear();
        self.registry = None;
        self.ids.clear();
        self.signatures.clear();
        self.document_frequency.clear();
        true
    }

    pub fn advance(
        &mut self,
        enabled: bool,
        policy: Option<&TopicPolicy>,
        source: (u64, u64),
        records: &BTreeMap<String, Record>,
    ) -> bool {
        let Some(policy) = policy.filter(|_| enabled) else {
            let changed = self.source.is_some();
            *self = Self::default();
            return changed;
        };
        if self.source != Some(source) {
            let mut work = VecDeque::new();
            let mut df = BTreeMap::new();
            let mut dim = None;
            for (path, record) in records {
                let VectorEvidence::Current { space, segments, unit, .. } = &record.note.vector
                else {
                    continue;
                };
                if !record.note.active || space != &policy.space {
                    continue;
                }
                dim.get_or_insert(unit.len());
                for key in segments.iter().map(|s| &s.input_hash).collect::<BTreeSet<_>>() {
                    *df.entry(key.clone()).or_default() += 1;
                }
                work.push_back((record.note.key.clone(), path.clone()));
            }
            let changed = !self.current.is_empty() || !work.is_empty();
            // A4's IDF representation is tied to its corpus snapshot, even for unchanged notes.
            // Publish a new epoch when the chunk DF changes, with bounded centroid work per tick.
            if self.document_frequency != df
                || !work
                    .iter()
                    .map(|(key, _)| key)
                    .collect::<BTreeSet<_>>()
                    .eq(&self.ids.keys().collect())
                || self.registry.is_none()
            {
                self.epoch = Some(ArtifactId::new().to_string());
                self.current.clear();
                self.signatures.clear();
                self.ids =
                    work.iter().enumerate().map(|(i, (key, _))| (key.clone(), i as u64)).collect();
                self.document_frequency = df;
                self.registry = dim.and_then(|dim| {
                    Clusterer::new(
                        0,
                        &policy.space,
                        dim,
                        ClusterConfig {
                            join_cosine: policy.calibration.cluster_join,
                            min_members: FrozenConfig::embedded().cluster_min_members,
                            max_clusters: 256,
                            max_centroid_comparisons: 256,
                        },
                    )
                    .ok()
                });
                if let Some(registry) = self.registry.as_mut() {
                    registry.defer_initial_names();
                }
            } else if self.work.is_empty() {
                work.retain(|(key, path)| {
                    self.signatures.get(key) != records.get(path).map(|r| &r.note.content_hash)
                });
            }
            self.work = work;
            self.source = Some(source);
            if self.work.is_empty() {
                return changed;
            }
        }
        if self.work.is_empty() {
            return false;
        }
        let (Some(registry), Some(epoch)) = (&mut self.registry, &self.epoch) else {
            self.work.clear();
            return false;
        };
        for _ in 0..STAGE {
            let Some((key, path)) = self.work.pop_front() else {
                break;
            };
            let Some(record) = records.get(&path) else { continue };
            let Some(&id) = self.ids.get(&key) else { continue };
            let VectorEvidence::Current { segments, .. } = &record.note.vector else { continue };
            let chunks = segments
                .iter()
                .map(|segment| TopicChunk {
                    vector: &segment.vector,
                    document_frequency: self.document_frequency[&segment.input_hash],
                })
                .collect::<Vec<_>>();
            let representation =
                topic_vector(&chunks, self.ids.len(), FrozenConfig::embedded().topic_max_chunks)
                    .ok();
            let terms = record.note.text.as_ref().map_or_else(Vec::new, |text| text.label_terms());
            let _ = registry.upsert(
                id,
                &policy.space,
                representation.as_ref().map(|v| v.vector.as_slice()),
                &terms,
            );
            self.signatures.insert(key, record.note.content_hash.clone());
        }
        if !self.work.is_empty() {
            return true;
        }
        registry.publish_ready_names();
        let tags = registry
            .tags()
            .into_iter()
            .filter(|tag| {
                !tag.naming_pending && aura_secret_scanner::detect_text(&tag.name).is_none()
            })
            .flat_map(|tag| {
                tag.members.into_iter().map(move |(id, _)| (id, (tag.id, tag.name.clone())))
            })
            .collect::<BTreeMap<_, _>>();
        self.current = self
            .ids
            .iter()
            .filter_map(|(key, id)| {
                let (cluster, name) = tags.get(id)?;
                Some((
                    key.clone(),
                    GraphTag {
                        id: format!("automatic:{epoch}:{cluster}"),
                        label: name.clone(),
                        source: GraphTagSource::Automatic,
                        epoch: Some(epoch.clone()),
                    },
                ))
            })
            .collect();
        true
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_memory_canvas_core::{Note, Scope, Segment};

    #[test]
    fn automatic_labels_follow_the_switch_and_restart_with_a_new_epoch() {
        let rows = (0..2)
            .map(|i| {
                let key =
                    NoteKey { scope: Scope::Global, vault: "synthetic".into(), id: i.to_string() };
                let mut note = Note::new(key, i.to_string(), true);
                note.extract("Snowport gateway", "Snowport gateway routing.");
                note.vector = VectorEvidence::Current {
                    space: "fixture".into(),
                    unit: vec![1.0, 0.0],
                    segments: vec![Segment {
                        input_hash: "same segment".into(),
                        start: 0,
                        end: 25,
                        vector: vec![1.0, 0.0],
                    }]
                    .into(),
                    revision: i.to_string(),
                };
                (
                    format!("{i}.md"),
                    Record {
                        note,
                        title: format!("Fixture {i}"),
                        canonical_title: format!("Fixture {i}"),
                        path: format!("{i}.md"),
                        category: "experience".into(),
                        status: crate::MemoryStatus::Active,
                        standing: false,
                        updated_at: None,
                        search: String::new(),
                        wiki_targets: BTreeSet::new(),
                        tags: vec![],
                    },
                )
            })
            .collect::<BTreeMap<_, _>>();
        let first = &rows["0.md"].note.key;
        let policy = TopicPolicy {
            space: "fixture".into(),
            calibration: aura_memory_association_core::Calibration {
                association_on: 0.7,
                association_off: 0.65,
                update_on: 0.75,
                cluster_join: 0.65,
            },
        };
        let mut labels = Labels::default();
        assert!(!labels.advance(false, Some(&policy), (1, 1), &rows));
        assert!(labels.get(first).is_none());
        assert!(labels.advance(true, Some(&policy), (1, 1), &rows));
        let previous = labels.get(first).expect("two related notes form one named cluster").clone();
        assert_eq!(previous.source, GraphTagSource::Automatic);
        assert!(labels.advance(false, Some(&policy), (1, 1), &rows));
        assert!(labels.get(first).is_none());
        assert!(labels.advance(true, Some(&policy), (1, 1), &rows));
        assert_ne!(labels.get(first).expect("new cluster").epoch, previous.epoch);
    }
}

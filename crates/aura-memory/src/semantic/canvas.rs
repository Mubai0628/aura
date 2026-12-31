use super::matrix::VectorMatrix;
use crate::Vault;
use aura_domain_common::ContentHash;
use aura_memory_association_core::{
    Calibration,
    text::{Utf8Span, strip_managed_wikilink_lines},
};
use aura_memory_canvas_core::{Segment, TopicPolicy, VectorEvidence};
use aura_memory_embedding::{EmbeddingError, split};
use std::{
    collections::BTreeMap,
    sync::{Arc, OnceLock},
};

#[derive(Default)]
pub(crate) struct CanvasVectorSnapshot {
    pub topic: Option<TopicPolicy>,
    pub revision: u64,
    matrix: Option<Arc<VectorMatrix>>,
    degraded: VectorEvidence,
    input_bytes: usize,
    complete: bool,
}

fn released_calibration(space: &str) -> Option<Calibration> {
    static PROFILES: OnceLock<BTreeMap<String, Calibration>> = OnceLock::new();
    PROFILES
        .get_or_init(|| {
            serde_json::from_str(include_str!(
                "../../../../resources/models/memory-association-calibrations.v1.json"
            ))
            .expect("bundled association calibrations")
        })
        .get(space)
        .copied()
        .filter(|profile| profile.valid())
}

pub(crate) fn canvas_vectors(vault: &Vault) -> CanvasVectorSnapshot {
    let Some(vectors) = vault.semantic.get() else { return CanvasVectorSnapshot::default() };
    let (source, _) = match vectors.engine.selected() {
        Ok(Some(selection)) => selection,
        Ok(None) => return CanvasVectorSnapshot::default(),
        Err(error) => {
            return CanvasVectorSnapshot {
                degraded: match error {
                    EmbeddingError::Uncalibrated => VectorEvidence::Uncalibrated,
                    EmbeddingError::NotInstalled => VectorEvidence::Missing,
                    EmbeddingError::Pending | EmbeddingError::SelectionChanged => {
                        VectorEvidence::Pending
                    }
                    _ => VectorEvidence::Failed,
                },
                ..Default::default()
            };
        }
    };
    let space = source.space().id();
    #[cfg(not(test))]
    let calibration = released_calibration(&space.to_string());
    #[cfg(test)]
    let calibration = released_calibration(&space.to_string()).or_else(|| {
        (source.space().spec().source == "fixture:calibrated-canvas").then_some(Calibration {
            association_on: 0.7,
            association_off: 0.65,
            update_on: 0.75,
            cluster_join: 0.65,
        })
    });
    let Some(calibration) = calibration else {
        return CanvasVectorSnapshot {
            degraded: VectorEvidence::Uncalibrated,
            ..Default::default()
        };
    };
    let topic = Some(TopicPolicy { space: space.to_string(), calibration });
    let (revision, matrix) = vectors.matrix(space).map_or((0, None), |(rev, m)| (rev, Some(m)));
    let complete = vectors.ready(vault, space).is_ok();
    CanvasVectorSnapshot {
        topic,
        revision,
        matrix,
        input_bytes: source.space().spec().max_input_bytes,
        degraded: VectorEvidence::Pending,
        complete,
    }
}

pub(super) fn raw_offset(excluded: &[Utf8Span], offset: usize, upper: bool) -> usize {
    let mut raw = offset;
    for span in excluded {
        if raw > span.start || (!upper && raw == span.start) {
            raw += span.end - span.start;
        }
    }
    raw
}

impl CanvasVectorSnapshot {
    pub fn has_vectors(&self) -> bool {
        self.matrix.is_some()
    }

    pub fn is_waiting(&self) -> bool {
        self.topic.is_some() && !self.complete
    }

    pub fn has_current_row(&self, path: &str, content_hash: &str) -> bool {
        self.matrix
            .as_ref()
            .and_then(|matrix| matrix.canvas_row(path))
            .is_some_and(|row| row.revision == content_hash)
    }

    pub fn expected_state_matches(
        &self,
        path: &str,
        content_hash: &str,
        current: &VectorEvidence,
    ) -> bool {
        let Some(topic) = &self.topic else {
            return *current == self.degraded;
        };
        let Some(matrix) = &self.matrix else {
            return matches!(current, VectorEvidence::Pending);
        };
        let Some(row) = matrix.canvas_row(path) else {
            return if self.complete {
                matches!(current, VectorEvidence::Missing)
            } else {
                matches!(current, VectorEvidence::Pending)
            };
        };
        if row.revision != content_hash {
            return matches!(current, VectorEvidence::Stale);
        }
        if matches!(current, VectorEvidence::Incompatible) {
            return true;
        }
        let expected_rev =
            ContentHash::blake3(format!("{}:{content_hash}", topic.space).as_bytes()).to_string();
        matches!(
            current,
            VectorEvidence::Current { space, revision, .. }
                if space == &topic.space && revision == &expected_rev
        )
    }

    pub fn lightweight_evidence(
        &self,
        path: &str,
        content_hash: &str,
        incompatible: bool,
    ) -> VectorEvidence {
        let Some(topic) = &self.topic else { return self.degraded.clone() };
        if incompatible {
            return VectorEvidence::Incompatible;
        }
        if self.has_current_row(path, content_hash) {
            let revision =
                ContentHash::blake3(format!("{}:{content_hash}", topic.space).as_bytes())
                    .to_string();
            VectorEvidence::Current {
                space: topic.space.clone(),
                unit: Vec::new(),
                segments: Vec::new().into(),
                revision,
            }
        } else if self.complete {
            VectorEvidence::Missing
        } else {
            VectorEvidence::Pending
        }
    }

    pub fn feed_digest(&self, write: &mut impl FnMut(&[u8])) {
        write(&[u8::from(self.complete)]);
        write(&(self.input_bytes as u64).to_le_bytes());
        match &self.topic {
            None => write(&[0]),
            Some(topic) => {
                write(&[1]);
                write(&(topic.space.len() as u64).to_le_bytes());
                write(topic.space.as_bytes());
                write(&topic.calibration.association_on.to_le_bytes());
                write(&topic.calibration.association_off.to_le_bytes());
                write(&topic.calibration.update_on.to_le_bytes());
                write(&topic.calibration.cluster_join.to_le_bytes());
            }
        }
        let degraded = match self.degraded {
            VectorEvidence::Missing => 0u8,
            VectorEvidence::Pending => 1,
            VectorEvidence::Stale => 2,
            VectorEvidence::Uncalibrated => 3,
            VectorEvidence::Incompatible => 4,
            VectorEvidence::Failed => 5,
            VectorEvidence::Current { .. } => 6,
            VectorEvidence::Disabled => 7,
        };
        write(&[degraded]);
        match &self.matrix {
            None => write(&[0]),
            Some(matrix) => {
                write(&[1]);
                matrix.feed_digest(write);
            }
        }
    }

    pub fn update_candidates(&self, unit: &[f32]) -> Result<Vec<String>, EmbeddingError> {
        use aura_memory_embedding::{HybridProfile, SegmentAggregation};
        let Some(matrix) = &self.matrix else { return Ok(Vec::new()) };
        Ok(matrix
            .rank(
                unit,
                HybridProfile {
                    minimum_cosine: 0.0,
                    rrf_k: 40,
                    aggregation: SegmentAggregation::MeanVector,
                },
            )?
            .into_iter()
            .take(32)
            .map(|row| row.path)
            .collect())
    }

    pub fn evidence(&self, path: &str, content_hash: &str, body: &str) -> VectorEvidence {
        let Some(topic) = &self.topic else { return self.degraded.clone() };
        let Some(matrix) = &self.matrix else { return VectorEvidence::Pending };
        let Some(row) = matrix.canvas_row(path) else {
            return if self.complete { VectorEvidence::Missing } else { VectorEvidence::Pending };
        };
        if row.revision != content_hash {
            return VectorEvidence::Stale;
        }
        let (clean, excluded) = strip_managed_wikilink_lines(body);
        let actual = split(&clean, self.input_bytes).collect::<Vec<_>>();
        if actual.len() != row.segments.len() || actual.is_empty() {
            return VectorEvidence::Incompatible;
        }
        let mut offset = 0;
        let segments = actual
            .into_iter()
            .zip(row.segments)
            .map(|(text, vector)| {
                let start = raw_offset(&excluded, offset, false);
                offset += text.len();
                Segment {
                    start,
                    end: raw_offset(&excluded, offset, true),
                    input_hash: ContentHash::blake3(text.as_bytes()).to_string(),
                    vector: vector.to_vec(),
                }
            })
            .collect::<Vec<_>>();
        let revision =
            ContentHash::blake3(format!("{}:{content_hash}", topic.space).as_bytes()).to_string();
        VectorEvidence::Current {
            space: topic.space.clone(),
            unit: row.mean.to_vec(),
            segments: segments.into(),
            revision,
        }
    }
}

#[cfg(test)]
mod calibration_tests {
    use super::*;
    use std::{fs, path::Path};

    #[test]
    fn calibrated_spaces_use_their_frozen_association_thresholds() {
        let dir = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../../fixtures/memory/native-association/frozen");
        let mut count = 0;
        for entry in fs::read_dir(dir).expect("development freezes") {
            let file = entry.expect("frozen calibration").path();
            let frozen: serde_json::Value =
                serde_json::from_slice(&fs::read(file).expect("read freeze")).expect("frozen JSON");
            let space = frozen["space_id"].as_str().expect("complete embedding space");
            let published =
                released_calibration(space).expect("measured association space is registered");
            assert_eq!(
                serde_json::to_value(published).expect("serialize the registered thresholds"),
                frozen["profile"]
            );
            count += 1;
        }
        assert!(count > 0);
        assert!(released_calibration("unmeasured-space").is_none());
    }
}

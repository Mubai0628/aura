use super::store::StoreResult;
use aura_memory_embedding::{EmbeddingError, HybridProfile, SegmentAggregation};
use std::{collections::BTreeMap, sync::Arc};

#[derive(Clone, Default)]
pub(super) struct VectorMatrix {
    rows: BTreeMap<String, Arc<Row>>,
}

pub(super) struct Row {
    pub revision: String,
    vectors: Vec<f32>,
    mean: Option<Vec<f32>>,
}

pub(super) struct RowBuilder {
    dimensions: usize,
    vectors: Vec<f32>,
}

impl RowBuilder {
    pub fn new(dimensions: usize) -> Self {
        Self { dimensions, vectors: Vec::new() }
    }

    pub fn push(&mut self, payload: &[u8]) -> StoreResult<()> {
        if payload.len() != self.dimensions * 4 {
            return Err(EmbeddingError::Cache);
        }
        self.vectors.extend(
            payload
                .chunks_exact(4)
                .map(|word| f32::from_le_bytes(word.try_into().expect("four byte vector cell"))),
        );
        Ok(())
    }

    pub fn finish(mut self, revision: String) -> StoreResult<Row> {
        let mean = if self.vectors.len() > self.dimensions {
            let mut sum = vec![0.0_f64; self.dimensions];
            for segment in self.vectors.chunks_exact(self.dimensions) {
                for (sum, &value) in sum.iter_mut().zip(segment) {
                    *sum += f64::from(value);
                }
            }
            let raw = sum
                .iter()
                .map(|&x| (x / (self.vectors.len() / self.dimensions) as f64) as f32)
                .collect::<Vec<_>>();
            unit_vector(&raw)
        } else {
            None
        };
        for segment in self.vectors.chunks_exact_mut(self.dimensions) {
            normalize(segment).ok_or(EmbeddingError::Cache)?;
        }
        if self.vectors.is_empty() {
            return Err(EmbeddingError::Cache);
        }
        Ok(Row { revision, vectors: self.vectors, mean })
    }
}

pub(super) struct CanvasRow<'a> {
    pub revision: &'a str,
    pub mean: &'a [f32],
    pub segments: std::slice::ChunksExact<'a, f32>,
}

impl VectorMatrix {
    pub fn remove(&mut self, path: &str) {
        self.rows.remove(path);
    }

    pub fn insert(&mut self, path: String, row: Row) {
        self.rows.insert(path, Arc::new(row));
    }

    pub(super) fn canvas_row(&self, path: &str) -> Option<CanvasRow<'_>> {
        let row = self.rows.get(path)?;
        let mean = row.mean.as_deref().unwrap_or(&row.vectors);
        Some(CanvasRow {
            revision: &row.revision,
            mean,
            segments: row.vectors.chunks_exact(mean.len()),
        })
    }

    pub fn rank(&self, query: &[f32], profile: HybridProfile) -> StoreResult<Vec<ScoredNote>> {
        let query = unit_vector(query).ok_or(EmbeddingError::InvalidResponse)?;
        let hits = self
            .rows
            .iter()
            .filter_map(|(path, row)| {
                let cosine = match (profile.aggregation, row.mean.as_deref()) {
                    (SegmentAggregation::MeanVector, Some(mean)) => dot(&query, mean),
                    (SegmentAggregation::MeanVector, None) if row.vectors.len() > query.len() => {
                        return None;
                    }
                    _ => row
                        .vectors
                        .chunks_exact(query.len())
                        .map(|part| dot(&query, part))
                        .reduce(f32::max)?,
                }
                .clamp(-1.0, 1.0);
                (cosine >= profile.minimum_cosine).then(|| ScoredNote {
                    path: path.clone(),
                    revision: row.revision.clone(),
                    cosine,
                })
            })
            .collect();
        Ok(hits)
    }

    #[cfg(feature = "test-fixtures")]
    pub fn resident_bytes(&self) -> usize {
        self.rows
            .iter()
            .map(|(path, row)| {
                let values = row.vectors.capacity() + row.mean.as_ref().map_or(0, Vec::capacity);
                std::mem::size_of::<(String, Arc<Row>)>()
                    + std::mem::size_of::<Row>()
                    + path.capacity()
                    + row.revision.capacity()
                    + values * std::mem::size_of::<f32>()
            })
            .sum()
    }
}

pub(super) struct ScoredNote {
    pub path: String,
    pub revision: String,
    pub cosine: f32,
}

fn unit_vector(data: &[f32]) -> Option<Vec<f32>> {
    let mut unit = data.to_vec();
    normalize(&mut unit)?;
    Some(unit)
}

fn normalize(values: &mut [f32]) -> Option<()> {
    let norm = values.iter().map(|&value| f64::from(value).powi(2)).sum::<f64>().sqrt();
    if norm.is_finite() && norm > 0.0 {
        for value in values {
            *value = (f64::from(*value) / norm) as f32;
        }
        Some(())
    } else {
        None
    }
}

fn dot(lhs: &[f32], rhs: &[f32]) -> f32 {
    let (left, left_tail) = lhs.as_chunks::<8>();
    let (right, right_tail) = rhs.as_chunks::<8>();
    let mut sum = 0.0;
    // Amortize loop overhead even in the unoptimized workstation test build.
    for (a, b) in left.iter().zip(right) {
        sum += a[0] * b[0]
            + a[1] * b[1]
            + a[2] * b[2]
            + a[3] * b[3]
            + a[4] * b[4]
            + a[5] * b[5]
            + a[6] * b[6]
            + a[7] * b[7];
    }
    sum + left_tail.iter().zip(right_tail).map(|(a, b)| a * b).sum::<f32>()
}

use super::*;
use std::collections::BTreeSet;

#[derive(Debug, Clone, Copy, PartialEq, Eq, PartialOrd, Ord)]
pub enum TextField {
    Title,
    Body,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct Utf8Span {
    pub field: TextField,
    pub start: usize,
    pub end: usize,
}

impl Utf8Span {
    pub(super) fn overlaps(&self, other: &Self) -> bool {
        self.field == other.field && self.start < other.end && other.start < self.end
    }
    pub(super) fn valid(&self) -> bool {
        self.start < self.end
    }
}

/// Revisions are immutable adapter-owned input fingerprints. The adapter must
/// derive them from the actual encoder input, excluding manual wikilink lines.
/// A revision may be mapped from a strong digest; these u64 handles are not a
/// replacement for production cryptographic hashes.
#[derive(Debug, Clone)]
pub struct ChunkEmbedding {
    pub chunk_id: u64,
    pub input_revision: u64,
    pub embedding_input_revision: u64,
    pub vector: Vec<f32>,
    pub token_count: usize,
    pub span: Option<Utf8Span>,
}

#[derive(Debug, Clone)]
pub struct ChunkSet {
    pub space_id: String,
    pub note_input_revision: u64,
    pub chunks: Vec<ChunkEmbedding>,
}

#[derive(Debug, Clone)]
pub struct MultiChunkConfig {
    /// Uniform endpoint-inclusive representatives. Above this count, results
    /// are sampled/provisional, not a claim to have inspected the whole note.
    pub max_chunks_per_side: usize,
    pub max_dimensions: usize,
    /// Token weighting is capped so a single large chunk cannot own coverage.
    pub chunk_mass_cap: usize,
    /// q = top_two_weight * disjoint_top2 + (1-w) * harmonic_coverage.
    pub top_two_weight: f64,
}

impl Default for MultiChunkConfig {
    fn default() -> Self {
        Self {
            max_chunks_per_side: 8,
            max_dimensions: MAX_DIMENSIONS,
            chunk_mass_cap: 128,
            top_two_weight: 0.5,
        }
    }
}

impl MultiChunkConfig {
    pub fn fingerprint(&self) -> u64 {
        let mut h = Hash64::new();
        h.u64(ALGORITHM_VERSION as u64);
        h.bytes(b"chunk-balanced-disjoint-top2-v1");
        h.usize(self.max_chunks_per_side);
        h.usize(self.max_dimensions);
        h.usize(self.chunk_mass_cap);
        h.f64(self.top_two_weight);
        h.finish()
    }
    fn validate(&self) -> Result<(), ScoreError> {
        if !(1..=MAX_CHUNKS_PER_SIDE).contains(&self.max_chunks_per_side)
            || !(1..=MAX_DIMENSIONS).contains(&self.max_dimensions)
            || self.chunk_mass_cap == 0
            || !unit(self.top_two_weight)
        {
            return Err(ScoreError::InvalidConfig);
        }
        Ok(())
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ScoreError {
    InvalidConfig,
    EmptyEmbedding,
    SpaceMismatch,
    StaleInput,
    StaleChunk,
    InvalidVector,
    DimensionMismatch,
    InvalidWordEvidence,
    InvalidWeight,
    InvalidContext,
    ProfileMismatch,
    Budget { required: usize, available: usize },
}

#[derive(Debug, Clone)]
pub struct BestChunkPair {
    pub left_chunk_id: u64,
    pub right_chunk_id: u64,
    pub left_index: usize,
    pub right_index: usize,
    pub left_span: Option<Utf8Span>,
    pub right_span: Option<Utf8Span>,
    pub cosine: f64,
}

#[derive(Debug, Clone)]
pub struct MultiChunkScore {
    pub space_id: String,
    pub aggregation_fingerprint: u64,
    pub left_input_revision: u64,
    pub right_input_revision: u64,
    /// Nonnegative balanced affinity, not the cosine of a note-level vector.
    pub affinity: f64,
    pub disjoint_top_two: f64,
    pub left_coverage: f64,
    pub right_coverage: f64,
    pub harmonic_coverage: f64,
    /// Exact best among evaluated representatives. `sampled == true` means it
    /// must be labelled "best evaluated pair", not "best pair in both notes".
    pub best_pair: BestChunkPair,
    pub selected_left: usize,
    pub total_left: usize,
    pub selected_right: usize,
    pub total_right: usize,
    pub sampled: bool,
    pub distance_evaluations: usize,
    pub reused_distances: usize,
    pub top_two_comparisons: usize,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
struct ChunkSignature {
    id: u64,
    revision: u64,
    dimensions: usize,
}

/// Immutable result cache. A changed chunk invalidates just its row/column
/// when representative selection is unchanged. Insertion/removal may change
/// representatives and therefore additional bounded rows/columns.
#[derive(Debug, Clone)]
pub struct ChunkPairCache {
    space_id: String,
    fingerprint: u64,
    left: Vec<ChunkSignature>,
    right: Vec<ChunkSignature>,
    left_norms: Vec<f64>,
    right_norms: Vec<f64>,
    matrix: Vec<f64>,
}

pub fn representative_indices(total: usize, cap: usize) -> Vec<usize> {
    if total == 0 || cap == 0 {
        return Vec::new();
    }
    if total <= cap {
        return (0..total).collect();
    }
    if cap == 1 {
        return vec![0];
    }
    // u128 prevents overflow for unusually large metadata counts.
    (0..cap).map(|k| ((k as u128 * (total - 1) as u128) / (cap - 1) as u128) as usize).collect()
}

pub fn score_chunks(
    left: &ChunkSet,
    right: &ChunkSet,
    expected_left: u64,
    expected_right: u64,
    config: &MultiChunkConfig,
    distance_budget: usize,
) -> Result<MultiChunkScore, ScoreError> {
    score_chunks_cached(left, right, expected_left, expected_right, config, distance_budget, None)
        .map(|(score, _)| score)
}

pub fn score_chunks_cached(
    left: &ChunkSet,
    right: &ChunkSet,
    expected_left: u64,
    expected_right: u64,
    config: &MultiChunkConfig,
    distance_budget: usize,
    cache: Option<&ChunkPairCache>,
) -> Result<(MultiChunkScore, ChunkPairCache), ScoreError> {
    config.validate()?;
    if left.space_id.is_empty() || left.space_id != right.space_id {
        return Err(ScoreError::SpaceMismatch);
    }
    if left.note_input_revision != expected_left || right.note_input_revision != expected_right {
        return Err(ScoreError::StaleInput);
    }
    if left.chunks.is_empty() || right.chunks.is_empty() {
        return Err(ScoreError::EmptyEmbedding);
    }
    let li = representative_indices(left.chunks.len(), config.max_chunks_per_side);
    let ri = representative_indices(right.chunks.len(), config.max_chunks_per_side);
    let signatures =
        |set: &ChunkSet, indices: &[usize]| -> Result<Vec<ChunkSignature>, ScoreError> {
            let mut ids = BTreeSet::new();
            indices
                .iter()
                .map(|&i| {
                    let c = &set.chunks[i];
                    if c.input_revision != c.embedding_input_revision {
                        return Err(ScoreError::StaleChunk);
                    }
                    if c.vector.is_empty()
                        || c.vector.len() > config.max_dimensions
                        || !ids.insert(c.chunk_id)
                    {
                        return Err(ScoreError::InvalidVector);
                    }
                    Ok(ChunkSignature {
                        id: c.chunk_id,
                        revision: c.input_revision,
                        dimensions: c.vector.len(),
                    })
                })
                .collect()
        };
    let ls = signatures(left, &li)?;
    let rs = signatures(right, &ri)?;
    let dim = ls[0].dimensions;
    if ls.iter().chain(rs.iter()).any(|s| s.dimensions != dim) {
        return Err(ScoreError::DimensionMismatch);
    }
    let fp = config.fingerprint();
    let old = cache.filter(|c| c.space_id == left.space_id && c.fingerprint == fp);
    let left_old: Vec<Option<usize>> =
        ls.iter().map(|s| old.and_then(|c| c.left.iter().position(|v| v == s))).collect();
    let right_old: Vec<Option<usize>> =
        rs.iter().map(|s| old.and_then(|c| c.right.iter().position(|v| v == s))).collect();
    let required = left_old
        .iter()
        .map(|a| right_old.iter().filter(|b| a.is_none() || b.is_none()).count())
        .sum();
    if required > distance_budget {
        return Err(ScoreError::Budget { required, available: distance_budget });
    }
    // Norms of unchanged immutable vectors can be reused. No input is scanned
    // beyond the representative and dimension limits.
    let mut ln = Vec::with_capacity(li.len());
    let mut rn = Vec::with_capacity(ri.len());
    for (p, &i) in li.iter().enumerate() {
        ln.push(match (old, left_old[p]) {
            (Some(c), Some(j)) => c.left_norms[j],
            _ => vector_norm(&left.chunks[i].vector)?,
        });
    }
    for (p, &i) in ri.iter().enumerate() {
        rn.push(match (old, right_old[p]) {
            (Some(c), Some(j)) => c.right_norms[j],
            _ => vector_norm(&right.chunks[i].vector)?,
        });
    }
    let mut matrix = Vec::with_capacity(li.len() * ri.len());
    let mut best = (0usize, 0usize, -2.0f64);
    for (a, &i) in li.iter().enumerate() {
        for (b, &j) in ri.iter().enumerate() {
            let cosine = match (old, left_old[a], right_old[b]) {
                (Some(c), Some(x), Some(y)) => c.matrix[x * c.right.len() + y],
                _ => cosine_known_norms(
                    &left.chunks[i].vector,
                    &right.chunks[j].vector,
                    ln[a],
                    rn[b],
                ),
            };
            if cosine > best.2 {
                best = (a, b, cosine);
            }
            matrix.push(cosine);
        }
    }
    let mass = |c: &ChunkEmbedding| c.token_count.max(1).min(config.chunk_mass_cap) as f64;
    let mut lsum = 0.0;
    let mut lm = 0.0;
    let mut rsum = 0.0;
    let mut rm = 0.0;
    for (a, &i) in li.iter().enumerate() {
        let value = (0..ri.len()).map(|b| matrix[a * ri.len() + b].max(0.0)).fold(0.0, f64::max);
        let m = mass(&left.chunks[i]);
        lsum += m * value;
        lm += m;
    }
    for (b, &j) in ri.iter().enumerate() {
        let value = (0..li.len()).map(|a| matrix[a * ri.len() + b].max(0.0)).fold(0.0, f64::max);
        let m = mass(&right.chunks[j]);
        rsum += m * value;
        rm += m;
    }
    let lc = lsum / lm;
    let rc = rsum / rm;
    let hc = if lc + rc > 0.0 { 2.0 * lc * rc / (lc + rc) } else { 0.0 };
    // Exact maximum-weight matching of size two, at most 256^2/2 cheap
    // comparisons; no additional vector distances. Distinct row AND column
    // avoids calling a single coincidental paragraph two independent matches.
    let mut comparisons = 0usize;
    let top_two = if li.len().min(ri.len()) < 2 {
        best.2.max(0.0)
    } else {
        let mut sum = 0.0f64;
        for x in 0..matrix.len() {
            for y in (x + 1)..matrix.len() {
                if x / ri.len() != y / ri.len() && x % ri.len() != y % ri.len() {
                    comparisons += 1;
                    sum = sum.max(matrix[x].max(0.0) + matrix[y].max(0.0));
                }
            }
        }
        sum / 2.0
    };
    let affinity = config.top_two_weight * top_two + (1.0 - config.top_two_weight) * hc;
    let bi = li[best.0];
    let bj = ri[best.1];
    let score = MultiChunkScore {
        space_id: left.space_id.clone(),
        aggregation_fingerprint: fp,
        left_input_revision: expected_left,
        right_input_revision: expected_right,
        affinity,
        disjoint_top_two: top_two,
        left_coverage: lc,
        right_coverage: rc,
        harmonic_coverage: hc,
        best_pair: BestChunkPair {
            left_chunk_id: left.chunks[bi].chunk_id,
            right_chunk_id: right.chunks[bj].chunk_id,
            left_index: bi,
            right_index: bj,
            left_span: left.chunks[bi].span,
            right_span: right.chunks[bj].span,
            cosine: best.2,
        },
        selected_left: li.len(),
        total_left: left.chunks.len(),
        selected_right: ri.len(),
        total_right: right.chunks.len(),
        sampled: li.len() < left.chunks.len() || ri.len() < right.chunks.len(),
        distance_evaluations: required,
        reused_distances: matrix.len() - required,
        top_two_comparisons: comparisons,
    };
    Ok((
        score,
        ChunkPairCache {
            space_id: left.space_id.clone(),
            fingerprint: fp,
            left: ls,
            right: rs,
            left_norms: ln,
            right_norms: rn,
            matrix,
        },
    ))
}

fn vector_norm(v: &[f32]) -> Result<f64, ScoreError> {
    let mut sum = 0.0;
    for &x in v {
        if !x.is_finite() {
            return Err(ScoreError::InvalidVector);
        }
        sum += (x as f64) * (x as f64);
    }
    if !sum.is_finite() || sum <= 0.0 {
        return Err(ScoreError::InvalidVector);
    }
    Ok(sum.sqrt())
}

fn cosine_known_norms(a: &[f32], b: &[f32], na: f64, nb: f64) -> f64 {
    let dot: f64 = a.iter().zip(b).map(|(&x, &y)| x as f64 * y as f64).sum();
    (dot / (na * nb)).clamp(-1.0, 1.0)
}

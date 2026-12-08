//! A4 deterministic incremental spherical microclusters. No automatic tags are
//! fed back into A3. IDs/names freeze on publication; this alone is not evidence
//! of semantic cluster quality. Full semantic re-clustering is a new epoch.
use std::collections::{BTreeMap, BTreeSet};

/// A4-only paragraph representative. This is a new representation profile;
/// it must not silently replace A3/A5, retrieval, or candidate-index vectors.
pub const TOPIC_VECTOR_ALGORITHM_VERSION: u32 = 1;
pub struct TopicChunk<'a> {
    pub vector: &'a [f32],
    pub document_frequency: usize,
}
#[derive(Clone, Debug)]
pub struct TopicChunkWeight {
    pub index: usize,
    pub document_frequency: usize,
    pub idf: f64,
    pub normalized_weight: f64,
}
#[derive(Clone, Debug)]
pub struct TopicVector {
    pub vector: Vec<f32>,
    pub used: usize,
    pub total: usize,
    pub partial: bool,
    pub weights: Vec<TopicChunkWeight>,
}
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum TopicVectorError {
    InvalidBound,
    MissingChunks,
    InvalidDocumentFrequency,
    InvalidVector,
    DimensionMismatch,
    DegenerateCentroid,
}
impl std::fmt::Display for TopicVectorError {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        write!(f, "{self:?}")
    }
}
impl std::error::Error for TopicVectorError {}

/// Normalize each actual encoder chunk, weight by smoothed IDF squared, then
/// normalize the sum. IDF = 1 + ln((documents+1)/(df+1)). `df` counts NOTES,
/// once per identical actual body-span text in the same Vault/view and epoch.
/// Source span parsing/validation, namespace isolation and embedding space
/// validation belong to the adapter. Neither annotations nor hand-authored
/// fixture segments are accepted as paragraph boundaries here.
///
/// Cost: at most 64 selected vectors, each at most 8192 dimensions. Unselected
/// chunks are not scanned/validated; `partial` makes that boundary explicit.
/// A change to corpus DF changes this representation and requires a new A4
/// profile/epoch with staged replacement, not silent centroid drift.
pub fn topic_vector(
    chunks: &[TopicChunk<'_>],
    documents: usize,
    max_chunks: usize,
) -> Result<TopicVector, TopicVectorError> {
    if max_chunks == 0 || max_chunks > 64 {
        return Err(TopicVectorError::InvalidBound);
    }
    if chunks.is_empty() {
        return Err(TopicVectorError::MissingChunks);
    }
    if documents == 0 {
        return Err(TopicVectorError::InvalidDocumentFrequency);
    }
    let selected = crate::association::representative_indices(chunks.len(), max_chunks);
    let dimensions = chunks[selected[0]].vector.len();
    if dimensions == 0 || dimensions > 8192 {
        return Err(TopicVectorError::InvalidVector);
    }
    let mut sum = vec![0.0_f64; dimensions];
    let mut weights = Vec::with_capacity(selected.len());
    let mut mass = 0.0;
    for &index in &selected {
        let chunk = &chunks[index];
        let df = chunk.document_frequency;
        if df == 0 || df > documents {
            return Err(TopicVectorError::InvalidDocumentFrequency);
        }
        if chunk.vector.len() != dimensions {
            return Err(TopicVectorError::DimensionMismatch);
        }
        let unit = normalized(chunk.vector).ok_or(TopicVectorError::InvalidVector)?;
        let idf = 1.0 + ((documents as f64 + 1.0) / (df as f64 + 1.0)).ln();
        let weight = idf * idf;
        for (s, x) in sum.iter_mut().zip(unit) {
            *s += weight * x as f64;
        }
        mass += weight;
        weights.push(TopicChunkWeight {
            index,
            document_frequency: df,
            idf,
            normalized_weight: weight,
        });
    }
    let norm = sum.iter().map(|v| v * v).sum::<f64>().sqrt();
    if !norm.is_finite() || norm <= 1e-12 {
        return Err(TopicVectorError::DegenerateCentroid);
    }
    for w in &mut weights {
        w.normalized_weight /= mass;
    }
    let vector = sum.into_iter().map(|x| (x / norm) as f32).collect();
    Ok(TopicVector {
        vector,
        used: selected.len(),
        total: chunks.len(),
        partial: selected.len() < chunks.len(),
        weights,
    })
}

pub fn normalized(v: &[f32]) -> Option<Vec<f32>> {
    let ss: f64 = v.iter().map(|x| (*x as f64) * (*x as f64)).sum();
    if !ss.is_finite() || ss <= 1e-20 {
        return None;
    }
    let norm = ss.sqrt();
    Some(v.iter().map(|x| (*x as f64 / norm) as f32).collect())
}
pub fn cosine(a: &[f32], b: &[f32]) -> Option<f64> {
    if a.len() != b.len() || a.is_empty() {
        return None;
    }
    let mut aa = 0.;
    let mut bb = 0.;
    let mut ab = 0.;
    for (&x, &y) in a.iter().zip(b) {
        let (x, y) = (x as f64, y as f64);
        aa += x * x;
        bb += y * y;
        ab += x * y;
    }
    if !aa.is_finite() || !bb.is_finite() || !ab.is_finite() || aa <= 1e-20 || bb <= 1e-20 {
        return None;
    }
    Some((ab / (aa * bb).sqrt()).clamp(-1., 1.))
}

#[derive(Clone, Debug)]
struct Member {
    vector: Vec<f32>,
    terms: BTreeSet<String>,
    cluster: u64,
}
#[derive(Clone, Debug)]
struct Cluster {
    sum: Vec<f64>,
    centroid: Vec<f32>,
    members: BTreeSet<u64>,
    term_df: BTreeMap<String, usize>,
    name: Option<String>,
}
#[derive(Clone, Copy, Debug)]
pub struct ClusterConfig {
    pub join_cosine: f64,
    pub min_members: usize,
    pub max_clusters: usize,
    pub max_centroid_comparisons: usize,
}
impl Default for ClusterConfig {
    fn default() -> Self {
        Self { join_cosine: 0.70, min_members: 3, max_clusters: 256, max_centroid_comparisons: 256 }
    }
}
#[derive(Clone, Debug)]
pub struct Tag {
    pub id: u64,
    pub name: String,
    pub members: Vec<(u64, f64)>,
    pub naming_pending: bool,
}
#[derive(Clone, Debug)]
pub struct ClusterUpdate {
    pub cluster_id: Option<u64>,
    pub distance_evaluations: usize,
    pub truncated: bool,
    pub missing_embedding: bool,
    pub affected_clusters: Vec<u64>,
}
pub struct Clusterer {
    vault: u64,
    space: String,
    dim: usize,
    cfg: ClusterConfig,
    next_id: u64,
    defer_names: bool,
    members: BTreeMap<u64, Member>,
    clusters: BTreeMap<u64, Cluster>,
    term_df: BTreeMap<String, usize>,
}
impl Clusterer {
    pub fn new(
        vault: u64,
        space: &str,
        dim: usize,
        cfg: ClusterConfig,
    ) -> Result<Self, &'static str> {
        if dim == 0
            || !cfg.join_cosine.is_finite()
            || !(-1.0..=1.0).contains(&cfg.join_cosine)
            || cfg.min_members < 2
            || cfg.max_clusters == 0
            || cfg.max_centroid_comparisons == 0
        {
            return Err("invalid clustering config");
        }
        Ok(Self {
            vault,
            space: space.into(),
            dim,
            cfg,
            next_id: 1,
            defer_names: false,
            members: BTreeMap::new(),
            clusters: BTreeMap::new(),
            term_df: BTreeMap::new(),
        })
    }
    pub fn vault(&self) -> u64 {
        self.vault
    }
    pub fn space(&self) -> &str {
        &self.space
    }
    /// During a cold rebuild, name clusters only after the initial corpus has
    /// been observed, not from the first three notes in insertion order.
    pub fn defer_initial_names(&mut self) {
        self.defer_names = true;
    }
    pub fn publish_ready_names(&mut self) {
        self.defer_names = false;
        let ids: Vec<_> = self.clusters.keys().copied().collect();
        for id in ids {
            self.name_if_ready(id);
        }
    }
    fn refresh(c: &mut Cluster) {
        let n = (c.sum.iter().map(|v| v * v).sum::<f64>()).sqrt();
        c.centroid = if n > 1e-12 {
            c.sum.iter().map(|x| (x / n) as f32).collect()
        } else {
            vec![0.; c.sum.len()]
        };
    }
    pub fn remove(&mut self, id: u64) -> Option<u64> {
        let m = self.members.remove(&id)?;
        for t in &m.terms {
            if let Some(v) = self.term_df.get_mut(t) {
                *v -= 1;
                if *v == 0 {
                    self.term_df.remove(t);
                }
            }
        }
        if let Some(c) = self.clusters.get_mut(&m.cluster) {
            c.members.remove(&id);
            for (s, x) in c.sum.iter_mut().zip(&m.vector) {
                *s -= *x as f64;
            }
            for t in &m.terms {
                if let Some(v) = c.term_df.get_mut(t) {
                    *v -= 1;
                    if *v == 0 {
                        c.term_df.remove(t);
                    }
                }
            }
            Self::refresh(c);
        }
        // Retired IDs are never reused. Empty clusters must not consume the
        // active-cluster budget indefinitely after a long sequence of edits.
        if self.clusters.get(&m.cluster).is_some_and(|c| c.members.is_empty()) {
            self.clusters.remove(&m.cluster);
        }
        Some(m.cluster)
    }
    pub fn upsert(
        &mut self,
        id: u64,
        space: &str,
        vector: Option<&[f32]>,
        terms: &[String],
    ) -> Result<ClusterUpdate, &'static str> {
        if space != self.space {
            return Err("embedding space mismatch");
        }
        if terms.len() > 512 || terms.iter().any(|s| s.len() > 1024) {
            return Err("term input bound exceeded");
        }
        // Validate before changing existing membership: errors are atomic.
        let prepared = match vector {
            None => None,
            Some(v) => {
                if v.len() != self.dim {
                    return Err("dimension mismatch");
                }
                Some(normalized(v).ok_or("invalid embedding")?)
            }
        };
        if self.next_id == u64::MAX {
            return Err("cluster id overflow");
        }
        let mut affected = Vec::new();
        if let Some(c) = self.remove(id) {
            affected.push(c);
        }
        let Some(vector) = prepared else {
            return Ok(ClusterUpdate {
                cluster_id: None,
                distance_evaluations: 0,
                truncated: false,
                missing_embedding: true,
                affected_clusters: affected,
            });
        };
        let mut best = None;
        let mut visits = 0;
        let mut truncated = false;
        for (&cid, c) in &self.clusters {
            if c.members.is_empty() {
                continue;
            }
            if visits >= self.cfg.max_centroid_comparisons {
                truncated = true;
                break;
            }
            visits += 1;
            let sim = cosine(&vector, &c.centroid).unwrap_or(-1.);
            if sim >= self.cfg.join_cosine && best.is_none_or(|(_, b)| sim > b) {
                best = Some((cid, sim));
            }
        }
        let cid = if let Some((cid, _)) = best {
            cid
        } else {
            if self.clusters.len() >= self.cfg.max_clusters {
                return Ok(ClusterUpdate {
                    cluster_id: None,
                    distance_evaluations: visits,
                    truncated: true,
                    missing_embedding: false,
                    affected_clusters: affected,
                });
            }
            let cid = self.next_id;
            self.next_id = self.next_id.checked_add(1).ok_or("cluster id overflow")?;
            self.clusters.insert(
                cid,
                Cluster {
                    sum: vec![0.; self.dim],
                    centroid: vec![0.; self.dim],
                    members: BTreeSet::new(),
                    term_df: BTreeMap::new(),
                    name: None,
                },
            );
            cid
        };
        let terms: BTreeSet<String> =
            terms.iter().filter(|s| !s.trim().is_empty()).cloned().collect();
        for t in &terms {
            *self.term_df.entry(t.clone()).or_default() += 1;
        }
        let c = self.clusters.get_mut(&cid).expect("registered cluster");
        c.members.insert(id);
        for (s, x) in c.sum.iter_mut().zip(&vector) {
            *s += *x as f64;
        }
        for t in &terms {
            *c.term_df.entry(t.clone()).or_default() += 1;
        }
        Self::refresh(c);
        self.members.insert(id, Member { vector, terms, cluster: cid });
        affected.push(cid);
        affected.sort_unstable();
        affected.dedup();
        if !self.defer_names {
            self.name_if_ready(cid);
        }
        Ok(ClusterUpdate {
            cluster_id: Some(cid),
            distance_evaluations: visits,
            truncated,
            missing_embedding: false,
            affected_clusters: affected,
        })
    }
    fn name_if_ready(&mut self, cid: u64) {
        let c = &self.clusters[&cid];
        if c.name.is_some() || c.members.len() < self.cfg.min_members {
            return;
        }
        let n = c.members.len() as f64;
        let total = self.members.len() as f64;
        let mut scored: Vec<_> = c
            .term_df
            .iter()
            .filter_map(|(t, df)| {
                let chars = t.chars().count();
                if !(2..=24).contains(&chars) || is_generic(t) || *df < 2 {
                    return None;
                }
                let pin = (*df as f64 + 1.) / (n + 2.);
                let outside = self.term_df.get(t).copied().unwrap_or(0).saturating_sub(*df) as f64;
                let pout = (outside + 1.) / ((total - n).max(0.) + 2.);
                Some((t.clone(), pin * (1. + pin / pout).ln(), *df))
            })
            .collect();
        scored.sort_by(|a, b| b.1.total_cmp(&a.1).then(b.2.cmp(&a.2)).then(a.0.cmp(&b.0)));
        if let Some((t, _, _)) = scored.first() {
            let mut name = t.clone();
            if let Some((second, _, _)) = scored
                .iter()
                .skip(1)
                .find(|(s, _, _)| !t.contains(s.as_str()) && !s.contains(t.as_str()))
                && name.chars().count() + second.chars().count() <= 28
            {
                name.push('·');
                name.push_str(second);
            }
            self.clusters.get_mut(&cid).expect("registered cluster").name = Some(name);
        }
    }
    pub fn tags(&self) -> Vec<Tag> {
        self.clusters
            .iter()
            .filter(|(_, c)| c.members.len() >= self.cfg.min_members)
            .map(|(&id, c)| {
                let members = c
                    .members
                    .iter()
                    .map(|id| {
                        (*id, cosine(&self.members[id].vector, &c.centroid).unwrap_or(0.).max(0.))
                    })
                    .collect();
                Tag {
                    id,
                    name: c.name.clone().unwrap_or_else(|| format!("话题-{id}")),
                    members,
                    naming_pending: c.name.is_none(),
                }
            })
            .collect()
    }
    pub fn assignment(&self, id: u64) -> Option<u64> {
        self.members.get(&id).map(|m| m.cluster)
    }
    pub fn cluster_count(&self) -> usize {
        self.clusters.len()
    }
}
fn is_generic(s: &str) -> bool {
    matches!(
        s,
        "用户"
            | "服务器"
            | "问题"
            | "配置"
            | "系统"
            | "服务"
            | "笔记"
            | "记录"
            | "工作"
            | "进行"
            | "一个"
            | "这个"
            | "使用"
            | "需要"
            | "保护"
            | "抽查"
            | "处理"
            | "选择"
            | "修改"
            | "更新"
            | "检查"
            | "整理"
            | "要求"
            | "决定"
            | "说明"
            | "安排"
            | "执行"
            | "确保"
            | "保持"
            | "user"
            | "server"
            | "problem"
            | "configuration"
            | "system"
            | "service"
            | "note"
            | "notes"
            | "the"
            | "with"
            | "this"
    )
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn stable_id_and_name_after_incremental_addition() {
        let mut c = Clusterer::new(1, "x", 2, ClusterConfig::default()).expect("fixture result");
        for i in 0..3 {
            c.upsert(i, "x", Some(&[1., 0.]), &["数据库".into()]).expect("fixture result");
        }
        let a = c.tags();
        c.upsert(3, "x", Some(&[0.99, 0.01]), &["数据库".into(), "日志".into()])
            .expect("fixture result");
        let b = c.tags();
        assert_eq!(a[0].id, b[0].id);
        assert_eq!(a[0].name, b[0].name);
    }
    #[test]
    fn unrelated_and_missing_do_not_force_membership() {
        let mut c = Clusterer::new(1, "x", 2, ClusterConfig::default()).expect("fixture result");
        c.upsert(1, "x", Some(&[1., 0.]), &[]).expect("fixture result");
        c.upsert(2, "x", Some(&[0., 1.]), &[]).expect("fixture result");
        assert_ne!(c.assignment(1), c.assignment(2));
        assert!(c.upsert(3, "x", None, &[]).expect("fixture result").missing_embedding);
        assert!(c.tags().is_empty());
    }
    #[test]
    fn no_cross_space_and_bounded_centroid_work() {
        let mut c = Clusterer::new(
            1,
            "x",
            2,
            ClusterConfig {
                join_cosine: 0.99,
                min_members: 2,
                max_clusters: 10,
                max_centroid_comparisons: 1,
            },
        )
        .expect("fixture result");
        c.upsert(1, "x", Some(&[1., 0.]), &[]).expect("fixture result");
        c.upsert(2, "x", Some(&[0., 1.]), &[]).expect("fixture result");
        let u = c.upsert(3, "x", Some(&[-1., 0.]), &[]).expect("fixture result");
        assert_eq!(u.distance_evaluations, 1);
        assert!(u.truncated);
        assert!(c.upsert(4, "y", Some(&[1., 0.]), &[]).is_err());
    }
    #[test]
    fn failed_update_is_atomic_and_empty_clusters_do_not_exhaust_budget() {
        let mut c = Clusterer::new(
            1,
            "x",
            2,
            ClusterConfig { max_clusters: 1, ..ClusterConfig::default() },
        )
        .expect("fixture result");
        c.upsert(1, "x", Some(&[1., 0.]), &[]).expect("fixture result");
        let old = c.assignment(1);
        assert!(c.upsert(1, "x", Some(&[1.]), &[]).is_err());
        assert_eq!(c.assignment(1), old);
        for id in 2..100 {
            c.remove(id - 1);
            assert!(
                c.upsert(id, "x", Some(&[1., 0.]), &[])
                    .expect("fixture result")
                    .cluster_id
                    .is_some()
            );
        }
        assert_eq!(c.cluster_count(), 1);
    }
    #[test]
    fn topic_vector_downweights_corpus_repeated_paragraphs_without_deleting_them() {
        let specific = [1.0, 0.0];
        let repeated = [0.0, 1.0];
        let mut chunks = vec![TopicChunk { vector: &specific, document_frequency: 1 }];
        for _ in 0..16 {
            chunks.push(TopicChunk { vector: &repeated, document_frequency: 1000 });
        }
        let result = topic_vector(&chunks, 1000, 64).expect("fixture result");
        assert_eq!(result.used, 17);
        assert!(!result.partial);
        assert!(result.vector[0] > 0.95);
        assert!(result.vector[1] > 0.0);
        assert!(
            (result.weights.iter().map(|w| w.normalized_weight).sum::<f64>() - 1.0).abs() < 1e-12
        );
        assert!(result.weights[0].normalized_weight > result.weights[1].normalized_weight);
    }
    #[test]
    fn topic_vector_equal_df_reduces_to_unit_vector_mean() {
        let a = [1.0, 0.0];
        let b = [0.0, 1.0];
        let result = topic_vector(
            &[
                TopicChunk { vector: &a, document_frequency: 1 },
                TopicChunk { vector: &b, document_frequency: 1 },
            ],
            1,
            64,
        )
        .expect("fixture result");
        assert!((result.vector[0] - std::f32::consts::FRAC_1_SQRT_2).abs() < 1e-6);
        assert_eq!(result.vector[0], result.vector[1]);
    }
    #[test]
    fn topic_vector_sampling_and_input_errors_are_explicit() {
        let a = [1.0, 0.0];
        let chunks: Vec<_> =
            (0..200).map(|_| TopicChunk { vector: &a, document_frequency: 1 }).collect();
        let result = topic_vector(&chunks, 1000, 64).expect("fixture result");
        assert!(result.partial);
        assert_eq!(result.used, 64);
        assert_eq!(result.total, 200);
        assert_eq!(result.weights.last().expect("fixture result").index, 199);
        assert_eq!(
            topic_vector(&chunks, 1000, 65).expect_err("invalid fixture input"),
            TopicVectorError::InvalidBound
        );
        assert_eq!(
            topic_vector(&chunks, 0, 64).expect_err("invalid fixture input"),
            TopicVectorError::InvalidDocumentFrequency
        );
        let invalid = [TopicChunk { vector: &a, document_frequency: 2 }];
        assert_eq!(
            topic_vector(&invalid, 1, 64).expect_err("invalid fixture input"),
            TopicVectorError::InvalidDocumentFrequency
        );
        let neg = [-1.0, 0.0];
        let opposite = [
            TopicChunk { vector: &a, document_frequency: 1 },
            TopicChunk { vector: &neg, document_frequency: 1 },
        ];
        assert_eq!(
            topic_vector(&opposite, 1, 64).expect_err("invalid fixture input"),
            TopicVectorError::DegenerateCentroid
        );
    }
}

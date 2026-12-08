use crate::{Note, Pair, Segment, VectorEvidence};
use aura_memory_association_core::{
    FrozenConfig,
    association::{
        self, ChunkEmbedding, ChunkPairCache, ChunkSet, MultiChunkScore, ScoreError, Utf8Span,
    },
};
use std::collections::{BTreeMap, VecDeque};

const MAX_PAIRS: usize = 8192;
const MAX_REVISIONS: usize = 131_072;

#[derive(Default)]
pub(crate) struct SegmentCache {
    revisions: BTreeMap<String, u64>,
    pairs: BTreeMap<Pair, ChunkPairCache>,
    order: VecDeque<Pair>,
}

impl SegmentCache {
    pub fn score(
        &mut self,
        left: &Note,
        right: &Note,
        space: &str,
    ) -> Option<Result<MultiChunkScore, ScoreError>> {
        let config = FrozenConfig::embedded().chunks();
        if self.revisions.len() + 2 * config.max_chunks_per_side > MAX_REVISIONS {
            *self = Self::default();
        }
        let a = self.chunks(left, space, config.max_chunks_per_side)?;
        let b = self.chunks(right, space, config.max_chunks_per_side)?;
        let key = Pair::new(&left.key, &right.key);
        let result = association::score_chunks_cached(
            &a,
            &b,
            left.version,
            right.version,
            &config,
            config.max_chunks_per_side * config.max_chunks_per_side,
            self.pairs.get(&key),
        );
        Some(result.map(|(score, cache)| {
            if self.pairs.insert(key.clone(), cache).is_none() {
                self.order.push_back(key);
                if self.order.len() > MAX_PAIRS
                    && let Some(removed) = self.order.pop_front()
                {
                    self.pairs.remove(&removed);
                }
            }
            score
        }))
    }

    fn chunks(&mut self, note: &Note, expected: &str, cap: usize) -> Option<ChunkSet> {
        let VectorEvidence::Current { space, segments, .. } = &note.vector else { return None };
        if space != expected || segments.is_empty() {
            return None;
        }
        // Preserve original ordinals for explanation and representative sampling.
        // The scorer only accesses these selected embeddings; other slots carry no vector.
        let selected = association::representative_indices(segments.len(), cap);
        let chunks = segments
            .iter()
            .enumerate()
            .map(|(index, segment)| {
                if selected.binary_search(&index).is_ok() {
                    let next = self.revisions.len() as u64 + 1;
                    let version = *self.revisions.entry(segment.input_hash.clone()).or_insert(next);
                    chunk(index, version, segment)
                } else {
                    ChunkEmbedding {
                        chunk_id: index as u64,
                        input_revision: 0,
                        embedding_input_revision: 0,
                        vector: Vec::new(),
                        token_count: 0,
                        span: None,
                    }
                }
            })
            .collect();
        Some(ChunkSet { space_id: space.clone(), note_input_revision: note.version, chunks })
    }
}

fn chunk(index: usize, revision: u64, segment: &Segment) -> ChunkEmbedding {
    ChunkEmbedding {
        chunk_id: index as u64,
        input_revision: revision,
        embedding_input_revision: revision,
        vector: segment.vector.clone(),
        token_count: segment.end.saturating_sub(segment.start).clamp(1, 128),
        span: Some(Utf8Span {
            field: association::TextField::Body,
            start: segment.start,
            end: segment.end,
        }),
    }
}

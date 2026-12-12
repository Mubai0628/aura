use super::{HybridProfile, background::SelectedEmbedding};
use crate::Vault;
use aura_domain_common::ContentHash;
use aura_memory_embedding::{EmbeddingError, EmbeddingInput, EmbeddingKind, Priority};
use std::{
    sync::atomic::Ordering,
    time::{Duration, Instant},
};

#[derive(Clone, Debug, PartialEq)]
pub enum VectorCacheRevision {
    Literal,
    Hybrid { space: ContentHash, profile: HybridProfile, revisions: Vec<u64> },
}

pub fn vector_cache_revision(vaults: &[&Vault]) -> Option<VectorCacheRevision> {
    let Some(vectors) = vaults.iter().find_map(|vault| vault.semantic.get()) else {
        return Some(VectorCacheRevision::Literal);
    };
    let Some((source, profile)) = vectors.engine.selected().ok()? else {
        return Some(VectorCacheRevision::Literal);
    };
    if !source.ready_for_cache() {
        return None;
    }
    let space = source.space().id();
    let revisions = vaults
        .iter()
        .map(|vault| vault.semantic.get()?.complete_matrix_revision(vault, space))
        .collect::<Option<_>>()?;
    Some(VectorCacheRevision::Hybrid { space: space.clone(), profile, revisions })
}

pub(crate) struct SemanticHit {
    pub slot: usize,
    pub path: String,
    pub revision: String,
    pub cosine: f32,
}

#[derive(Default)]
pub(crate) struct SemanticRecall {
    pub profile: Option<HybridProfile>,
    pub hits: Vec<SemanticHit>,
    pub failures: Vec<(usize, EmbeddingError)>,
    pub cosine_time: Duration,
}

// Only the semantic hint is shortened. Keep literal search intact and share
// the byte allowance across the latest request, task and recent context.
fn query_hint(query: &str, bytes: usize) -> std::borrow::Cow<'_, str> {
    if query.len() <= bytes {
        return query.into();
    }
    let lines = query
        .lines()
        .map(str::trim)
        .filter(|line| !line.is_empty())
        .take((bytes / 16).clamp(1, 12))
        .collect::<Vec<_>>();
    let mut hint = String::with_capacity(bytes);
    for (i, line) in lines.iter().enumerate() {
        let left = lines.len() - i;
        let share = (bytes - hint.len() - (left - 1) - usize::from(i != 0)) / left;
        if i != 0 {
            hint.push('\n');
        }
        hint.push_str(&line[..line.floor_char_boundary(share.min(line.len()))]);
    }
    hint.into()
}

pub(crate) fn semantic_recall(vaults: &[&Vault], query: &str) -> Option<SemanticRecall> {
    let vectors = vaults.iter().find_map(|vault| vault.semantic.get())?;
    if aura_persistence_v2::retrieval::QueryTerms::new(query).is_empty() {
        return None;
    }
    let engine = &vectors.engine;
    let epoch = engine.epoch.load(Ordering::Acquire);
    let mut result = SemanticRecall::default();
    let prepare = |selected: Option<SelectedEmbedding>| {
        selected
            .map(|(source, profile)| {
                source.prepare()?;
                Ok::<_, EmbeddingError>((source, profile))
            })
            .transpose()
    };
    let (source, profile) = match engine.selected().and_then(prepare) {
        Ok(None) => return None,
        Ok(Some(selected)) => selected,
        Err(error) => {
            engine.start();
            result.failures.extend((0..vaults.len()).map(|slot| (slot, error)));
            return Some(result);
        }
    };
    result.profile = Some(profile);
    engine.start();
    let space = source.space().id();
    // The CURRENT notes of a Vault with pending coverage can still contribute. Markdown
    // verification later rejects updated or inactive revisions even when a matrix is retained.
    let mut ready = Vec::new();
    for (slot, vault) in vaults.iter().enumerate() {
        let Some(vectors) = vault.semantic.get() else {
            result.failures.push((slot, EmbeddingError::Pending));
            continue;
        };
        let partial = match vectors.ready(vault, space) {
            Ok(0) => continue,
            Ok(_) => false,
            Err(EmbeddingError::Pending) => {
                result.failures.push((slot, EmbeddingError::Pending));
                true
            }
            Err(error) => {
                result.failures.push((slot, error));
                continue;
            }
        };
        match vectors.matrix(space) {
            Some((version, matrix)) => ready.push((slot, version, matrix, partial)),
            None if partial => {}
            None => result.failures.push((slot, EmbeddingError::Pending)),
        }
    }
    if ready.is_empty() {
        return Some(result);
    }

    let encode = |text: &str| {
        let input = EmbeddingInput { kind: EmbeddingKind::Query, text };
        engine.scheduler.encode(source.as_ref(), &[input], Priority::Query)
    };
    let hint = query_hint(query, source.space().spec().max_input_bytes);
    // Token limits can be tighter than the source's byte limit. Retry once
    // using verified coverage. Never accept a partial vector as complete.
    let encoded = encode(&hint).and_then(|batch| {
        let first = &batch.inputs[0];
        if first.truncated {
            let covered = first.encoded_coverage.end_byte;
            let shorter = query_hint(query, covered - covered / 8);
            if !shorter.trim().is_empty() && shorter.len() < hint.len() {
                return encode(&shorter);
            }
        }
        Ok(batch)
    });
    let vector = match encoded {
        Ok(batch) if !batch.inputs[0].truncated => {
            batch.inputs.into_iter().next().expect("validated batch").vector
        }
        attempt => {
            let error = attempt.err().unwrap_or(EmbeddingError::InputLimit);
            result.failures.extend(ready.into_iter().map(|(slot, _, _, _)| (slot, error)));
            return Some(result);
        }
    };
    let start = Instant::now();
    for (slot, version, matrix, partial) in ready {
        let Some(vectors) = vaults[slot].semantic.get() else { continue };
        let scored = matrix.rank(&vector, profile).and_then(|hits| {
            if engine.epoch.load(Ordering::Acquire) != epoch {
                return Err(EmbeddingError::SelectionChanged);
            }
            let current = vectors.matrix_revision(space).ok_or(EmbeddingError::Pending)?;
            let complete = match vectors.ready(vaults[slot], space) {
                Ok(_) => true,
                Err(EmbeddingError::Pending) => false,
                Err(error) => return Err(error),
            };
            if !partial && (current != version || !complete) {
                result.failures.push((slot, EmbeddingError::Pending));
            }
            Ok(hits)
        });
        match scored {
            Ok(notes) => {
                result.hits.extend(notes.into_iter().map(|note| SemanticHit {
                    slot,
                    path: note.path,
                    revision: note.revision,
                    cosine: note.cosine,
                }));
                vectors.record_success();
            }
            Err(EmbeddingError::Pending) if partial => {}
            Err(error) => result.failures.push((slot, error)),
        }
    }
    result.hits.sort_by(|a, b| {
        b.cosine.total_cmp(&a.cosine).then(a.slot.cmp(&b.slot)).then(a.path.cmp(&b.path))
    });
    result.cosine_time = start.elapsed();
    Some(result)
}

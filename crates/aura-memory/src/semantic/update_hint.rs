use super::{CanvasVectorSnapshot, canvas::raw_offset, canvas_vectors};
use crate::Vault;
use aura_memory_association_core::{clustering::normalized, text::strip_managed_wikilink_lines};
use aura_memory_canvas_core::{Segment, VectorEvidence};
use aura_memory_embedding::{EmbeddingError, EmbeddingInput, EmbeddingKind, Priority, split};
use std::sync::atomic::Ordering;

type UpdateCandidates = (CanvasVectorSnapshot, VectorEvidence, Vec<String>);

pub(crate) fn encode_for_update(
    vault: &Vault,
    body: &str,
) -> Result<Option<UpdateCandidates>, EmbeddingError> {
    let snapshot = canvas_vectors(vault);
    let Some(profile) = snapshot.topic.as_ref().filter(|_| snapshot.has_vectors()) else {
        return Ok(None);
    };
    let Some(engine) = vault.semantic.get() else { return Ok(None) };
    let Some((source, _)) = engine.engine.selected()? else { return Ok(None) };
    if profile.space != source.space().id().to_string() {
        return Ok(None);
    }
    let (text, excluded) = strip_managed_wikilink_lines(body);
    let parts = split(&text, source.space().spec().max_input_bytes).take(9).collect::<Vec<_>>();
    if parts.is_empty() || parts.len() > 8 {
        return Ok(None);
    }
    source.prepare()?;
    let epoch = engine.engine.epoch.load(Ordering::Acquire);
    let generation = vault.active_project_generation();
    let mut segments = Vec::new();
    let mut mean = vec![0.0; source.space().spec().dimensions];
    let mut start = 0;
    for part in parts {
        let input = EmbeddingInput { kind: EmbeddingKind::Note, text: part };
        let batch = engine.engine.scheduler.encode_checked(
            source.as_ref(),
            &[input],
            Priority::Query,
            || {
                vault.active_project_generation() == generation
                    && generation.is_some()
                    && engine.engine.epoch.load(Ordering::Acquire) == epoch
            },
        )?;
        let item = batch.inputs.into_iter().next().expect("verified single input");
        let Some(unit) = normalized(&item.vector).filter(|_| !item.truncated) else {
            return Ok(None);
        };
        for (sum, v) in mean.iter_mut().zip(unit) {
            *sum += v;
        }
        segments.push(Segment {
            input_hash: blake3::hash(part.as_bytes()).to_hex().to_string(),
            start: raw_offset(&excluded, start, false),
            end: raw_offset(&excluded, start + part.len(), true),
            vector: item.vector,
        });
        start += part.len();
    }
    let Some(unit) = normalized(&mean) else { return Ok(None) };
    let paths = snapshot.update_candidates(&unit)?;
    let vector = VectorEvidence::Current {
        space: profile.space.clone(),
        revision: blake3::hash(text.as_bytes()).to_hex().to_string(),
        unit,
        segments: segments.into(),
    };
    Ok(Some((snapshot, vector, paths)))
}

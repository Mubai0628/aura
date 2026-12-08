use crate::{
    MemoryTestAssociationChunk, MemoryTestAssociationNote, MemoryTestAssociationRecording,
    MemoryTestAssociationRequest, TEST_ASSOCIATION_MAX_NOTES,
};
use aura_memory_association_core::text::strip_managed_wikilink_lines;
use aura_memory_embedding::{
    EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, split, validate_batch,
};

pub fn record_association(
    source: &dyn EmbeddingSource,
    request: MemoryTestAssociationRequest,
    still_selected: impl Fn() -> bool,
) -> Result<MemoryTestAssociationRecording, EmbeddingError> {
    if !(1..=TEST_ASSOCIATION_MAX_NOTES).contains(&request.notes.len())
        || request.notes.iter().map(String::len).sum::<usize>() > 64 * 1024
    {
        return Err(EmbeddingError::InputLimit);
    }
    if request.notes.iter().any(|body| aura_secret_scanner::detect_text(body).is_some()) {
        return Err(EmbeddingError::Credentials);
    }
    source.prepare()?;
    let notes = if let Some(notes) = short_remote_batch(source, &request.notes, &still_selected)? {
        notes
    } else {
        record_separately(source, request.notes, &still_selected)?
    };
    if !still_selected() {
        return Err(EmbeddingError::SelectionChanged);
    }
    Ok(MemoryTestAssociationRecording {
        space_id: source.space().id().clone(),
        dimensions: source.space().spec().dimensions,
        notes,
    })
}

/// Single-segment documents can share a provider request. Longer documents and managed links
/// need their original span mapping and the per-note input-limit result.
fn short_remote_batch(
    source: &dyn EmbeddingSource,
    bodies: &[String],
    still_selected: &impl Fn() -> bool,
) -> Result<Option<Vec<MemoryTestAssociationNote>>, EmbeddingError> {
    let spec = source.space().spec();
    if !source.remote()
        || !(2..=spec.batch).contains(&bodies.len())
        || bodies.iter().any(|body| {
            body.trim().is_empty()
                || body.len() > spec.max_input_bytes
                || !strip_managed_wikilink_lines(body).1.is_empty()
        })
    {
        return Ok(None);
    }
    let inputs: Vec<_> = bodies
        .iter()
        .map(|body| EmbeddingInput { kind: EmbeddingKind::Note, text: body })
        .collect();
    if inputs
        .iter()
        .any(|input| aura_secret_scanner::detect_text(&source.space().text(*input)).is_some())
    {
        return Err(EmbeddingError::Credentials);
    }
    if !still_selected() {
        return Err(EmbeddingError::SelectionChanged);
    }
    let batch = match source.encode(&inputs) {
        // A provider can apply a smaller limit than its published limit to a particular input.
        Err(EmbeddingError::InputLimit) => return Ok(None),
        result => result?,
    };
    validate_batch(source.space(), &inputs, &batch)?;
    Ok(Some(
        bodies
            .iter()
            .zip(batch.inputs)
            .map(|(text, item)| {
                let chunks = if item.truncated {
                    Vec::new()
                } else {
                    vec![MemoryTestAssociationChunk {
                        text: text.clone(),
                        span_start: 0,
                        span_end: text.len(),
                        token_count: text.len().clamp(1, 128),
                        vector: item.vector,
                    }]
                };
                MemoryTestAssociationNote { over_limit: item.truncated, chunks }
            })
            .collect(),
    ))
}

fn record_separately(
    source: &dyn EmbeddingSource,
    bodies: Vec<String>,
    still_selected: &impl Fn() -> bool,
) -> Result<Vec<MemoryTestAssociationNote>, EmbeddingError> {
    let mut notes = Vec::with_capacity(bodies.len());
    let spec = source.space().spec();
    for body in bodies {
        let (text, excluded) = strip_managed_wikilink_lines(&body);
        let mut offset = 0;
        let mut chunks = Vec::new();
        let mut over_limit = false;
        let translate = |mut offset: usize, upper: bool| {
            for span in &excluded {
                if offset > span.start || (!upper && offset == span.start) {
                    offset += span.end - span.start;
                }
            }
            offset
        };
        for part in split(&text, spec.max_input_bytes) {
            if !still_selected() {
                return Err(EmbeddingError::SelectionChanged);
            }
            let input = EmbeddingInput { kind: EmbeddingKind::Note, text: part };
            if aura_secret_scanner::detect_text(&source.space().text(input)).is_some() {
                return Err(EmbeddingError::Credentials);
            }
            let result = match source.encode(&[input]) {
                Err(EmbeddingError::InputLimit) => {
                    over_limit = true;
                    break;
                }
                result => result?,
            };
            validate_batch(source.space(), &[input], &result)?;
            let encoded = result.inputs.into_iter().next().expect("verified recording");
            if encoded.truncated {
                over_limit = true;
                break;
            }
            chunks.push(MemoryTestAssociationChunk {
                text: part.to_owned(),
                span_start: translate(offset, false),
                span_end: translate(offset + part.len(), true),
                token_count: part.len().clamp(1, 128),
                vector: encoded.vector,
            });
            offset += part.len();
        }
        if over_limit {
            chunks.clear();
        }
        notes.push(MemoryTestAssociationNote { chunks, over_limit });
    }
    Ok(notes)
}

#[cfg(test)]
mod tests {
    use super::*;
    use aura_memory_embedding::{EmbeddingSpace, OnlineSource, fixture::DeterministicSource};
    use std::sync::{Arc, Mutex};

    #[test]
    fn short_notes_share_one_remote_batch_and_preserve_each_note_and_span() {
        let fixture = DeterministicSource::new("batch", 2, 128, |_input: EmbeddingInput<'_>| {
            Ok(vec![1.0, 0.0])
        })
        .expect("deterministic two-dimensional space");
        let mut spec = fixture.space().spec().clone();
        spec.batch = 8;
        let calls = Arc::new(Mutex::new(Vec::new()));
        let seen = Arc::clone(&calls);
        let source = OnlineSource::batched(
            EmbeddingSpace::new(spec).expect("valid batch space"),
            4096,
            move |_, texts| {
                let vectors = texts.iter().map(|text| vec![text.len() as f32, 1.0]).collect();
                seen.lock().expect("record fixture requests").push(texts);
                Ok(vectors)
            },
        );
        let texts = ["Lark note", "Quartz", "青舟"];
        let input = MemoryTestAssociationRequest {
            expected_revision: 1,
            notes: texts.map(String::from).into(),
        };
        let output = record_association(&source, input, || true).expect("record all three notes");
        assert_eq!(
            *calls.lock().expect("read fixture requests"),
            [texts.map(String::from).to_vec()]
        );
        for (text, note) in texts.iter().zip(output.notes) {
            let [chunk] = note.chunks.as_slice() else { panic!("one real segment per note") };
            assert!(!note.over_limit);
            assert_eq!(chunk.text, *text);
            assert_eq!((chunk.span_start, chunk.span_end), (0, text.len()));
            assert_eq!(chunk.vector, [text.len() as f32, 1.0]);
        }
    }
}

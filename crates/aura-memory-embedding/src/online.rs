use crate::{
    EmbeddingBatch, EmbeddingError, EmbeddingGuard, EmbeddingInput, EmbeddingKind, EmbeddingSource,
    EmbeddingSpace, EncodedInput, validate_batch,
};
use aura_model_domain::{
    EmbeddingInputKindPolicy, EmbeddingModelLocation, EmbeddingProtocol, EmbeddingResponseLayout,
    MAX_EMBEDDING_DIMENSIONS, OnlineEmbeddingCapability,
};
use aura_network_control::SecretScanner;
use base64::{Engine as _, engine::general_purpose::STANDARD};
use serde::Deserialize;
use serde_json::json;

type SendEmbeddings = dyn Fn(EmbeddingKind, Vec<String>, EmbeddingGuard) -> Result<Vec<Vec<f32>>, EmbeddingError>
    + Send
    + Sync;

// Allow for JSON escaping, the model name, and protocol fields in the gateway's 64 KiB grant.
const MAX_INPUT_JSON_BYTES: usize = 60 * 1024;

pub struct OnlineSource {
    space: EmbeddingSpace,
    max_batch_bytes: usize,
    send: Box<SendEmbeddings>,
}

impl OnlineSource {
    pub fn new(
        space: EmbeddingSpace,
        send: impl Fn(String) -> Result<Vec<f32>, EmbeddingError> + Send + Sync + 'static,
    ) -> Self {
        Self::batched(space, 64 * 1024, move |_, input| input.into_iter().map(&send).collect())
    }

    pub fn batched(
        space: EmbeddingSpace,
        max_batch_bytes: usize,
        send: impl Fn(EmbeddingKind, Vec<String>) -> Result<Vec<Vec<f32>>, EmbeddingError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self::guarded(space, max_batch_bytes, move |kind, texts, _guard| send(kind, texts))
    }

    pub fn guarded(
        space: EmbeddingSpace,
        max_batch_bytes: usize,
        send: impl Fn(
            EmbeddingKind,
            Vec<String>,
            EmbeddingGuard,
        ) -> Result<Vec<Vec<f32>>, EmbeddingError>
        + Send
        + Sync
        + 'static,
    ) -> Self {
        Self { space, max_batch_bytes, send: Box::new(send) }
    }
}

impl EmbeddingSource for OnlineSource {
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn remote(&self) -> bool {
        true
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        self.encode_guarded(inputs, EmbeddingGuard::default())
    }

    fn encode_guarded(
        &self,
        inputs: &[EmbeddingInput<'_>],
        guard: EmbeddingGuard,
    ) -> Result<EmbeddingBatch, EmbeddingError> {
        let mut rendered = Vec::with_capacity(inputs.len());
        for input in inputs {
            if input.text.trim().is_empty() || input.text.len() > self.space.spec().max_input_bytes
            {
                return Err(EmbeddingError::InputLimit);
            }
            let text = self.space.text(*input);
            SecretScanner
                .scan_text("memory.embedding.input", &text)
                .map_err(|_| EmbeddingError::Credentials)?;
            let bytes =
                serde_json::to_vec(&text).map_err(|_| EmbeddingError::InputLimit)?.len() + 1;
            if bytes > MAX_INPUT_JSON_BYTES || text.len() > self.max_batch_bytes {
                return Err(EmbeddingError::InputLimit);
            }
            rendered.push((text, bytes));
        }
        let mut start = 0;
        let mut encoded = Vec::with_capacity(inputs.len());
        while start < inputs.len() {
            let kind = inputs[start].kind;
            let (mut text_bytes, mut json_bytes) = (0, 0);
            let mut end = start;
            while end < inputs.len()
                && end - start
                    < if kind == EmbeddingKind::Query { 1 } else { self.space.spec().batch }
                && inputs[end].kind == kind
            {
                text_bytes += rendered[end].0.len();
                json_bytes += rendered[end].1;
                if text_bytes > self.max_batch_bytes || json_bytes > MAX_INPUT_JSON_BYTES {
                    break;
                }
                end += 1;
            }
            let texts = rendered[start..end].iter().map(|(text, _)| text.clone()).collect();
            guard.check()?;
            let vectors = (self.send)(kind, texts, guard.clone())?;
            if vectors.len() != end - start {
                return Err(EmbeddingError::InvalidResponse);
            }
            encoded.extend(
                inputs[start..end]
                    .iter()
                    .zip(vectors)
                    .map(|(input, vector)| EncodedInput::whole(*input, vector)),
            );
            start = end;
        }
        let batch = EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded };
        validate_batch(&self.space, inputs, &batch)?;
        Ok(batch)
    }
}

pub fn embedding_request(
    cap: &OnlineEmbeddingCapability,
    model: &str,
    dimensions: Option<u16>,
    kind: EmbeddingKind,
    input: &[String],
) -> Result<Vec<u8>, EmbeddingError> {
    if cap.protocol != EmbeddingProtocol::OpenaiEmbeddings
        || cap.model_location != EmbeddingModelLocation::Body
    {
        return Err(EmbeddingError::Manifest);
    }
    if input.is_empty()
        || input.len() > usize::from(cap.max_batch_items)
        || input.iter().any(|text| text.len() > cap.max_input_tokens as usize)
        || input.iter().map(String::len).sum::<usize>() > cap.max_batch_tokens as usize
        || dimensions.is_some_and(|count| !cap.dimensions.permits(count))
    {
        return Err(EmbeddingError::InputLimit);
    }

    let mut body = json!({"model":model,"input":input,"encoding_format":"float"});
    if let (Some(count), Some(parameter)) = (dimensions, &cap.dimensions.parameter)
        && Some(count) != cap.dimensions.default
    {
        body[parameter] = json!(count);
    }
    if let EmbeddingInputKindPolicy::Field { name, query, document } = &cap.input_kind {
        body[name] = json!(if kind == EmbeddingKind::Query { query } else { document });
    }
    if let Some(truncation) = &cap.truncation {
        body[&truncation.field] = truncation.value.clone();
    }
    serde_json::to_vec(&body).map_err(|_| EmbeddingError::InvalidResponse)
}

#[derive(Deserialize)]
struct WireResponse {
    model: Option<String>,
    data: Vec<WireEmbedding>,
}

#[derive(Deserialize)]
struct WireEmbedding {
    index: Option<usize>,
    embedding: WireVector,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum WireVector {
    Float(Vec<f32>),
    Base64(String),
}

pub struct OnlineEmbeddingResponse {
    pub model: Option<String>,
    pub dimensions: u16,
    pub vectors: Vec<Vec<f32>>,
}

pub fn embedding_response(
    bytes: &[u8],
    cap: &OnlineEmbeddingCapability,
    model: &str,
    count: usize,
    dimensions: Option<u16>,
) -> Result<OnlineEmbeddingResponse, EmbeddingError> {
    let response: WireResponse =
        serde_json::from_slice(bytes).map_err(|_| EmbeddingError::InvalidResponse)?;
    if count == 0
        || response.data.len() != count
        || response
            .model
            .as_ref()
            .is_some_and(|returned| returned != model && !cap.response_aliases.contains(returned))
    {
        return Err(EmbeddingError::InvalidResponse);
    }
    let mut ordered = vec![None; count];
    let mut dimensions = dimensions;
    for (position, item) in response.data.into_iter().enumerate() {
        let index = match cap.response {
            EmbeddingResponseLayout::IndexedData => {
                item.index.ok_or(EmbeddingError::InvalidResponse)?
            }
            EmbeddingResponseLayout::OrderedData => position,
            _ => return Err(EmbeddingError::Manifest),
        };
        let slot = ordered
            .get_mut(index)
            .filter(|slot| slot.is_none())
            .ok_or(EmbeddingError::InvalidResponse)?;
        let mut vector = decode_vector(item.embedding)?;
        let actual = u16::try_from(vector.len()).map_err(|_| EmbeddingError::InvalidResponse)?;
        if !(1..=MAX_EMBEDDING_DIMENSIONS).contains(&actual)
            || *dimensions.get_or_insert(actual) != actual
            || vector.iter().any(|value| !value.is_finite())
            || vector.iter().all(|&value| value == 0.0)
        {
            return Err(EmbeddingError::InvalidResponse);
        }
        if cap.normalize {
            let norm = vector.iter().map(|&value| f64::from(value).powi(2)).sum::<f64>().sqrt();
            for value in &mut vector {
                *value = (f64::from(*value) / norm) as f32;
            }
        }
        *slot = Some(vector);
    }
    Ok(OnlineEmbeddingResponse {
        model: response.model,
        dimensions: dimensions.ok_or(EmbeddingError::InvalidResponse)?,
        vectors: ordered
            .into_iter()
            .collect::<Option<Vec<_>>>()
            .ok_or(EmbeddingError::InvalidResponse)?,
    })
}

fn decode_vector(wire: WireVector) -> Result<Vec<f32>, EmbeddingError> {
    match wire {
        WireVector::Float(values) => Ok(values),
        WireVector::Base64(encoded) => {
            let decoded = STANDARD.decode(encoded).map_err(|_| EmbeddingError::InvalidResponse)?;
            if decoded.len() % 4 != 0 || decoded.len() > usize::from(MAX_EMBEDDING_DIMENSIONS) * 4 {
                return Err(EmbeddingError::InvalidResponse);
            }
            Ok(decoded
                .chunks_exact(4)
                .map(|chunk| f32::from_le_bytes([chunk[0], chunk[1], chunk[2], chunk[3]]))
                .collect())
        }
    }
}

#[must_use]
pub fn reported_embedding_model(bytes: &[u8]) -> Option<String> {
    #[derive(Deserialize)]
    struct ReportedModel {
        model: Option<String>,
    }
    serde_json::from_slice::<ReportedModel>(bytes).ok()?.model.filter(|model| {
        (1..=256).contains(&model.len())
            && !model.chars().any(char::is_control)
            && SecretScanner.scan_text("memory.embedding.response_model", model).is_ok()
    })
}
pub fn parse_online_vector(bytes: &[u8], expected_model: &str) -> Result<Vec<f32>, EmbeddingError> {
    embedding_response(bytes, &OnlineEmbeddingCapability::default(), expected_model, 1, None)
        .map(|mut response| response.vectors.remove(0))
}

#[cfg(test)]
mod contracts;

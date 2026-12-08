use aura_memory_domain::embedding_worker::{Response, WorkerConfig};
use ort::{
    session::Session,
    value::{DynTensor, Tensor},
};
use std::io;
use tokenizers::{Tokenizer, TruncationParams};

type Result<T> = std::result::Result<T, Box<dyn std::error::Error + Send + Sync>>;

const EXACT_X64_INTEGER_PRODUCTS: &str = "session.x64quantprecision";

pub(crate) struct Model {
    config: WorkerConfig,
    tokenizer: Tokenizer,
    session: Session,
}

impl Model {
    pub(crate) fn load(config: WorkerConfig) -> Result<Self> {
        tokenizers::utils::parallelism::set_parallelism(false);
        let mut tokenizer = Tokenizer::from_file(&config.tokenizer)?;
        tokenizer.with_padding(None);
        tokenizer.with_truncation(Some(TruncationParams {
            max_length: config.max_tokens,
            ..TruncationParams::default()
        }))?;
        // x86 CPUs without VNNI multiply unsigned activations by signed weights through 16-bit
        // saturating sums, so an INT8 model's vectors would depend on the CPU. This option makes
        // ONNX Runtime convert those weights to unsigned on such CPUs, where the integer products
        // are exact; CPUs with VNNI and Arm already compute them exactly and are unaffected.
        let session = Session::builder()?
            .with_parallel_execution(false)
            .map_err(ort::Error::<()>::from)?
            .with_intra_threads(1)
            .map_err(ort::Error::<()>::from)?
            .with_config_entry(EXACT_X64_INTEGER_PRODUCTS, "1")
            .map_err(ort::Error::<()>::from)?
            .commit_from_file(&config.model)?;
        if session
            .inputs()
            .iter()
            .any(|input| !matches!(input.name(), "input_ids" | "attention_mask" | "token_type_ids"))
            || !session.inputs().iter().any(|input| input.name() == "input_ids")
            || !session.outputs().iter().any(|output| output.name() == "last_hidden_state")
        {
            return Err(io::Error::other("unexpected embedding model signature").into());
        }
        Ok(Self { config, tokenizer, session })
    }

    pub(crate) fn respond(&mut self, text: &str, prefix: &str) -> Response {
        if text.len() > self.config.input_bytes
            || (prefix != self.config.query_prefix && prefix != self.config.note_prefix)
        {
            return Response { input_limit: true, ..Default::default() };
        }
        self.encode(text, prefix)
            .unwrap_or_else(|_| Response { failed: true, ..Default::default() })
    }

    fn encode(&mut self, text: &str, prefix: &str) -> Result<Response> {
        let encoding = self.tokenizer.encode(format!("{prefix}{text}"), true)?;
        let length = encoding.len();
        if length == 0 {
            return Ok(Response { input_limit: true, ..Default::default() });
        }
        let end_byte = if encoding.get_overflowing().is_empty() {
            text.len()
        } else {
            let mut end = encoding
                .get_offsets()
                .iter()
                .map(|&(_, end)| end)
                .max()
                .unwrap_or(0)
                .saturating_sub(prefix.len())
                .min(text.len());
            while !text.is_char_boundary(end) {
                end -= 1;
            }
            end
        };
        let tensor = |values: &[u32]| -> ort::Result<DynTensor> {
            Ok(Tensor::from_array((
                [1_usize, length],
                values.iter().copied().map(i64::from).collect::<Vec<_>>(),
            ))?
            .upcast())
        };
        let inputs = self
            .session
            .inputs()
            .iter()
            .map(|input| {
                let values = match input.name() {
                    "input_ids" => encoding.get_ids(),
                    "attention_mask" => encoding.get_attention_mask(),
                    "token_type_ids" => encoding.get_type_ids(),
                    _ => unreachable!("model inputs checked during load"),
                };
                Ok((input.name().to_owned(), tensor(values)?))
            })
            .collect::<ort::Result<Vec<_>>>()?;
        let output = self.session.run(inputs)?;
        let (shape, data) = output["last_hidden_state"].try_extract_tensor::<f32>()?;
        let dimensions = self.config.dimensions;
        if shape.as_ref() != [1, length as i64, dimensions as i64] {
            return Err(io::Error::other("unexpected embedding tensor shape").into());
        }
        let vector = pool(data, encoding.get_attention_mask(), dimensions, &self.config)?;
        Ok(Response { vector, end_byte, ..Default::default() })
    }
}

fn pool(data: &[f32], mask: &[u32], dimensions: usize, config: &WorkerConfig) -> Result<Vec<f32>> {
    let mut values = data[..dimensions].to_vec();
    if config.pooling == "mean" {
        values.fill(0.0);
        let mut count = 0_f32;
        for (row, &visible) in data.chunks_exact(dimensions).zip(mask) {
            if visible != 0 {
                count += 1.0;
                for (sum, &value) in values.iter_mut().zip(row) {
                    *sum += value;
                }
            }
        }
        if count == 0.0 {
            return Err(io::Error::other("empty attention mask").into());
        }
        values.iter_mut().for_each(|value| *value /= count);
    }
    let norm = values.iter().map(|&value| f64::from(value).powi(2)).sum::<f64>().sqrt();
    if !norm.is_finite() || norm == 0.0 {
        return Err(io::Error::other("invalid embedding").into());
    }
    if config.normalization == "l2" {
        values.iter_mut().for_each(|value| *value = (f64::from(*value) / norm) as f32);
    }
    Ok(values)
}

//! Private messages on the bound embedding worker's standard input and output.
use serde::{Deserialize, Serialize};
use std::path::PathBuf;

pub const WORKER_PROTOCOL_VERSION: u32 = 2;
pub const CRT_LIBRARIES: [&str; 4] =
    ["vcruntime140.dll", "vcruntime140_1.dll", "msvcp140.dll", "msvcp140_1.dll"];

/// Everything in the worker that can change a vector for the same model package: its own
/// tokenization, truncation, pooling and normalization code, and the bindings that run them.
/// It, not the release version, enters the embedding space, so stored vectors survive updates.
/// The worker's tests fail when the inference code or a named binding changes, so every such
/// change states whether the revision is bumped.
pub const WORKER_NUMERICS: &str = "aura-worker-numerics-2;ort=2.0.0-rc.12;tokenizers=0.22.2";
pub const CONFIG_LINE_BYTES: usize = 64 * 1024;
pub const REQUEST_LINE_BYTES: usize = 400 * 1024;
pub const RESPONSE_LINE_BYTES: usize = 160 * 1024;

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct WorkerConfig {
    pub protocol: u32,
    pub runtime: PathBuf,
    pub model: PathBuf,
    pub tokenizer: PathBuf,
    pub max_tokens: usize,
    pub input_bytes: usize,
    pub dimensions: usize,
    pub pooling: String,
    pub normalization: String,
    pub query_prefix: String,
    pub note_prefix: String,
    pub crt_hashes: [String; 4],
}

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq, Serialize)]
#[serde(rename_all = "snake_case")]
pub enum StartupFailureKind {
    UnsupportedCpu,
    CrtMissing,
    CrtUnverified,
    CrtLoad,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct StartupFailure {
    pub failed: StartupFailureKind,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Ready {
    pub ready: u32,
}

#[derive(Debug, Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
pub struct Request<T> {
    pub text: T,
    pub prefix: T,
}

#[derive(Debug, Default, Deserialize, Serialize)]
#[serde(default, deny_unknown_fields)]
pub struct Response {
    pub vector: Vec<f32>,
    pub end_byte: usize,
    pub input_limit: bool,
    pub failed: bool,
}

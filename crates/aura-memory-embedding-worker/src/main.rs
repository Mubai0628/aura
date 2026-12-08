mod crt;
mod inference;
mod loader;
#[cfg(test)]
mod numerics;

use aura_memory_domain::embedding_worker::{
    CONFIG_LINE_BYTES, REQUEST_LINE_BYTES, Ready, Request, StartupFailure, StartupFailureKind,
    WORKER_PROTOCOL_VERSION, WorkerConfig,
};
use std::{
    io::{self, BufRead, Read, Write},
    path::Path,
};

fn main() -> std::process::ExitCode {
    match run(&mut io::stdin().lock(), &mut io::stdout().lock()) {
        Ok(()) => std::process::ExitCode::SUCCESS,
        Err(_) => std::process::ExitCode::FAILURE,
    }
}

fn run(
    input: &mut impl BufRead,
    output: &mut impl Write,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let executable = std::env::current_exe()?;
    let root = executable.parent().ok_or_else(|| io::Error::from(io::ErrorKind::InvalidInput))?;
    #[cfg(any(target_arch = "x86", target_arch = "x86_64"))]
    let avx2 = std::is_x86_feature_detected!("avx2");
    #[cfg(not(any(target_arch = "x86", target_arch = "x86_64")))]
    let avx2 = false;
    run_bound(input, output, root, avx2)
}

fn run_bound(
    input: &mut impl BufRead,
    output: &mut impl Write,
    executable_root: &Path,
    avx2: bool,
) -> Result<(), Box<dyn std::error::Error + Send + Sync>> {
    let mut line = Vec::new();
    if !frame(input, &mut line, CONFIG_LINE_BYTES)? {
        return Err(io::Error::from(io::ErrorKind::UnexpectedEof).into());
    }
    let config: WorkerConfig = serde_json::from_slice(&line)?;
    if config.protocol != WORKER_PROTOCOL_VERSION
        || ![&config.runtime, &config.model, &config.tokenizer].iter().all(|p| p.is_absolute())
        || !(8..=8192).contains(&config.max_tokens)
        || !(1..=4096).contains(&config.dimensions)
        || !(4..=65536).contains(&config.input_bytes)
        || !matches!(config.pooling.as_str(), "mean" | "cls")
        || !matches!(config.normalization.as_str(), "l2" | "none")
    {
        return Err(io::Error::from(io::ErrorKind::InvalidInput).into());
    }

    let pinned_crt = if avx2 {
        loader::preload(executable_root, &config.crt_hashes)
    } else {
        Err(StartupFailureKind::UnsupportedCpu)
    };
    let _pinned_crt = match pinned_crt {
        Ok(pinned) => pinned,
        Err(failed) => {
            write_frame(output, &StartupFailure { failed })?;
            return Err(io::Error::other("worker startup refused").into());
        }
    };
    loader::initialize(&config.runtime)?;
    let mut model = inference::Model::load(config)?;
    write_frame(output, &Ready { ready: WORKER_PROTOCOL_VERSION })?;
    while frame(input, &mut line, REQUEST_LINE_BYTES)? {
        let request: Request<String> = serde_json::from_slice(&line)?;
        write_frame(output, &model.respond(&request.text, &request.prefix))?;
    }
    Ok(())
}

fn frame(input: &mut impl BufRead, bytes: &mut Vec<u8>, maximum: usize) -> io::Result<bool> {
    bytes.clear();
    let size = input.take(maximum as u64).read_until(b'\n', bytes)?;
    if size != 0 && bytes.last() != Some(&b'\n') {
        return Err(io::ErrorKind::InvalidData.into());
    }
    Ok(size != 0)
}

fn write_frame(output: &mut impl Write, message: &impl serde::Serialize) -> io::Result<()> {
    serde_json::to_writer(&mut *output, message)?;
    output.write_all(b"\n")?;
    output.flush()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bounded_frames_do_not_read_ahead_or_accept_incomplete_input() {
        let mut input = &b"one\ntwo\nthree"[..];
        let mut bytes = Vec::new();
        assert!(frame(&mut input, &mut bytes, 4).expect("next complete frame"));
        assert_eq!(bytes, b"one\n");
        assert!(frame(&mut input, &mut bytes, 4).expect("next complete frame"));
        assert_eq!(bytes, b"two\n");
        assert_eq!(
            frame(&mut input, &mut bytes, 5).expect_err("incomplete frame is refused").kind(),
            io::ErrorKind::InvalidData
        );
    }

    #[test]
    fn relative_runtime_is_refused_before_any_library_can_be_loaded() {
        let mut config = worker_config(Path::new("relative"));
        config.runtime = "onnxruntime.dll".into();
        let data = format!("{}\n", serde_json::to_string(&config).expect("worker config"));
        let mut data = data.as_bytes();
        let mut output = Vec::new();
        assert!(run(&mut data, &mut output).is_err());
        assert!(output.is_empty());
    }

    #[cfg(windows)]
    #[test]
    fn refuses_to_load_when_release_crt_files_are_missing() {
        let temp = tempfile::tempdir().expect("isolated worker root");
        assert_eq!(refused(temp.path(), true), StartupFailureKind::CrtMissing);
    }

    #[cfg(windows)]
    #[test]
    fn refuses_to_load_if_any_release_crt_file_has_a_different_hash() {
        let temp = tempfile::tempdir().expect("isolated worker root");
        for file in aura_memory_domain::embedding_worker::CRT_LIBRARIES {
            std::fs::write(temp.path().join(file), b"synthetic changed DLL").expect("payload");
        }
        assert_eq!(refused(temp.path(), true), StartupFailureKind::CrtUnverified);
    }

    #[test]
    fn an_x86_cpu_without_avx2_gets_a_typed_failure_before_loading() {
        let temp = tempfile::tempdir().expect("isolated worker root");
        assert_eq!(refused(temp.path(), false), StartupFailureKind::UnsupportedCpu);
    }

    fn refused(root: &Path, avx2: bool) -> StartupFailureKind {
        let root = root.canonicalize().expect("absolute worker root");
        let config = worker_config(&root);
        let input = format!("{}\n", serde_json::to_string(&config).expect("worker config"));
        let mut output = Vec::new();
        assert!(run_bound(&mut input.as_bytes(), &mut output, &root, avx2).is_err());
        serde_json::from_slice::<StartupFailure>(&output).expect("startup failure").failed
    }

    fn worker_config(root: &Path) -> WorkerConfig {
        WorkerConfig {
            protocol: WORKER_PROTOCOL_VERSION,
            runtime: root.join("onnxruntime.dll"),
            model: root.join("model.onnx"),
            tokenizer: root.join("tokenizer.json"),
            max_tokens: 128,
            input_bytes: 512,
            dimensions: 2,
            pooling: "mean".into(),
            normalization: "l2".into(),
            query_prefix: String::new(),
            note_prefix: String::new(),
            crt_hashes: std::array::from_fn(|_| "b".repeat(64)),
        }
    }
}

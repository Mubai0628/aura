use super::{
    files::{checked_directory, verified_files},
    manifest::ModelPackage,
    release_worker::ReleaseWorker,
};
use crate::{
    EmbeddingBatch, EmbeddingError, EmbeddingInput, EmbeddingKind, EmbeddingSource, EmbeddingSpace,
    EncodedCoverage, EncodedInput, io_runtime, validate_batch, wait_for_io,
};
use aura_memory_domain::embedding_worker::{
    RESPONSE_LINE_BYTES, Ready, Request, Response, StartupFailure, StartupFailureKind,
    WORKER_NUMERICS, WORKER_PROTOCOL_VERSION, WorkerConfig,
};
use std::{
    fs::File,
    path::PathBuf,
    process::Stdio,
    sync::{Arc, Mutex, MutexGuard},
    time::{Duration, Instant},
};
use tokio::{
    io::{AsyncBufReadExt, AsyncReadExt, AsyncWriteExt, BufReader},
    process::{Child, ChildStdin, ChildStdout, Command},
    sync::{Mutex as AsyncMutex, Notify},
};

// Cold validation and loading have their own deadline, apart from interactive inference.
const WARMUP_LIMIT: Duration = Duration::from_secs(60);
const INFERENCE_LIMIT: Duration = Duration::from_secs(5);
const IDLE_LIMIT: Duration = Duration::from_secs(600);
const IDLE_POLL: Duration = Duration::from_secs(5);
// Every warm-up hashes the whole package, and a failed one is usually deterministic, so
// repeated recall and background requests wait between attempts.
const RETRY_FIRST: Duration = Duration::from_secs(5);
const RETRY_LONGEST: Duration = Duration::from_secs(300);

#[cfg(test)]
#[test]
fn unloads_the_idle_worker_after_ten_minutes() {
    assert_eq!(IDLE_LIMIT, Duration::from_secs(600));
}

#[derive(Clone)]
struct Execution {
    root: PathBuf,
    package: ModelPackage,
    launch: Launch,
}

#[derive(Clone)]
enum Launch {
    Release(Result<ReleaseWorker, EmbeddingError>),
    #[cfg(feature = "test-fixtures")]
    Fixture {
        program: PathBuf,
        args: Vec<String>,
        timeout: Duration,
    },
}

struct Runtime {
    process: AsyncMutex<Option<Process>>,
    warm: Mutex<Warm>,
    retired: Notify,
}

#[derive(Clone, Copy)]
enum Warm {
    Cold,
    Pending,
    Ready,
    Failed { error: EmbeddingError, attempts: u32, retry_at: Instant },
    Retired,
}

fn retry_delay(attempts: u32) -> Duration {
    RETRY_FIRST.saturating_mul(1_u32 << attempts.saturating_sub(1).min(16)).min(RETRY_LONGEST)
}

impl Runtime {
    fn warm(&self) -> MutexGuard<'_, Warm> {
        self.warm.lock().unwrap_or_else(|error| error.into_inner())
    }

    fn set(&self, next: Warm) {
        let mut warm = self.warm();
        if !matches!(*warm, Warm::Retired) {
            *warm = next;
        }
    }
}

pub(super) struct WorkerSource {
    execution: Execution,
    space: EmbeddingSpace,
    state: Arc<Runtime>,
}

impl WorkerSource {
    pub(super) fn new(
        root: PathBuf,
        package: ModelPackage,
        worker: Result<ReleaseWorker, EmbeddingError>,
    ) -> Result<Arc<Self>, EmbeddingError> {
        Self::open(Execution { root, package, launch: Launch::Release(worker) })
    }

    fn open(execution: Execution) -> Result<Arc<Self>, EmbeddingError> {
        let version = match &execution.launch {
            Launch::Release(_) => WORKER_NUMERICS,
            #[cfg(feature = "test-fixtures")]
            Launch::Fixture { .. } => "test-worker",
        };
        let space = execution.package.space(version)?;
        let state = Arc::new(Runtime {
            process: AsyncMutex::new(None),
            warm: Mutex::new(Warm::Cold),
            retired: Notify::new(),
        });
        let idle = Arc::downgrade(&state);
        io_runtime()?.spawn(async move {
            let mut interval = tokio::time::interval(IDLE_POLL);
            loop {
                interval.tick().await;
                let Some(runtime) = idle.upgrade() else { break };
                let mut active = runtime.process.lock().await;
                if active.as_ref().is_some_and(|process| process.last_used.elapsed() >= IDLE_LIMIT)
                {
                    runtime.set(Warm::Cold);
                    terminate(&mut active).await;
                }
            }
        });
        Ok(Arc::new(Self { execution, space, state }))
    }

    pub(super) fn installation_state(
        &self,
    ) -> (aura_memory_domain::MemoryLocalEmbeddingState, Option<EmbeddingError>) {
        use aura_memory_domain::MemoryLocalEmbeddingState as State;
        match *self.state.warm() {
            Warm::Cold | Warm::Retired => (State::Installed, None),
            Warm::Pending => (State::Loading, None),
            Warm::Ready => (State::Ready, None),
            Warm::Failed { error: EmbeddingError::Modified, .. } => {
                (State::NeedsReinstall, Some(EmbeddingError::Modified))
            }
            Warm::Failed { error, .. } => (State::Failed, Some(error)),
        }
    }

    pub(super) fn issue(&self) -> Option<EmbeddingError> {
        match *self.state.warm() {
            Warm::Failed { error, .. } => Some(error),
            _ => None,
        }
    }

    pub(super) fn retire(&self) -> Result<(), EmbeddingError> {
        *self.state.warm() = Warm::Retired;
        self.state.retired.notify_one();
        let state = Arc::clone(&self.state);
        wait_for_io(async move {
            terminate(&mut *state.process.lock().await).await;
            Ok(())
        })
    }

    fn preheat(&self) -> Result<(), EmbeddingError> {
        let mut warm = self.state.warm();
        let (reported, attempts) = match *warm {
            Warm::Ready => return Ok(()),
            Warm::Pending => return Err(EmbeddingError::Pending),
            Warm::Retired => return Err(EmbeddingError::NotInstalled),
            Warm::Failed { error: EmbeddingError::Modified, .. } => {
                return Err(EmbeddingError::Modified);
            }
            Warm::Failed { error, retry_at, .. } if Instant::now() < retry_at => return Err(error),
            Warm::Failed { error, attempts, .. } => (error, attempts),
            Warm::Cold => (EmbeddingError::Pending, 0),
        };
        let runtime = io_runtime()?;
        let execution = self.execution.clone();
        let state = self.state.clone();
        *warm = Warm::Pending;
        runtime.spawn(async move {
            let mut active = state.process.lock().await;
            if matches!(*state.warm(), Warm::Retired) {
                return;
            }
            let result = tokio::select! {
                biased;
                _ = state.retired.notified() => Err(EmbeddingError::NotInstalled),
                ready = tokio::time::timeout(WARMUP_LIMIT, Process::preheat(execution)) => {
                    ready.unwrap_or(Err(EmbeddingError::WarmupTimeout))
                }
            };
            match result {
                Ok(process) => {
                    *active = Some(process);
                    state.set(Warm::Ready);
                }
                Err(error) => {
                    let attempts = attempts.saturating_add(1);
                    let retry_at = Instant::now() + retry_delay(attempts);
                    state.set(Warm::Failed { error, attempts, retry_at });
                }
            }
        });
        Err(reported)
    }

    fn run(&self, request: Vec<u8>) -> Result<Response, EmbeddingError> {
        self.preheat()?;
        let state = Arc::clone(&self.state);
        let timeout = match &self.execution.launch {
            Launch::Release(_) => INFERENCE_LIMIT,
            #[cfg(feature = "test-fixtures")]
            Launch::Fixture { timeout, .. } => *timeout,
        };
        wait_for_io(async move {
            let mut active = state.process.lock().await;
            if matches!(*state.warm(), Warm::Retired) {
                return Err(EmbeddingError::NotInstalled);
            }
            let Some(process) = active.as_mut() else { return Err(EmbeddingError::Pending) };
            let result = tokio::time::timeout(timeout, process.exchange(&request))
                .await
                .unwrap_or(Err(EmbeddingError::Timeout));
            if result.is_err() {
                state.set(Warm::Cold);
                terminate(&mut active).await;
            }
            result
        })
    }
}

impl EmbeddingSource for WorkerSource {
    fn space(&self) -> &EmbeddingSpace {
        &self.space
    }

    fn ready_for_cache(&self) -> bool {
        matches!(*self.state.warm(), Warm::Ready)
    }

    fn prepare(&self) -> Result<(), EmbeddingError> {
        self.preheat()
    }

    fn clear_backoff(&self) {
        let mut warm = self.state.warm();
        if matches!(*warm, Warm::Failed { error, .. } if error != EmbeddingError::Modified) {
            *warm = Warm::Cold;
        }
    }

    fn encode(&self, inputs: &[EmbeddingInput<'_>]) -> Result<EmbeddingBatch, EmbeddingError> {
        let mut encoded = Vec::with_capacity(inputs.len());
        for input in inputs {
            if input.text.len() > self.space.spec().max_input_bytes {
                return Err(EmbeddingError::InputLimit);
            }
            let prefix = match input.kind {
                EmbeddingKind::Query => self.space.spec().query_prefix.as_str(),
                EmbeddingKind::Note => self.space.spec().note_prefix.as_str(),
            };
            let mut request = serde_json::to_vec(&Request { text: input.text, prefix })
                .map_err(|_| EmbeddingError::InvalidResponse)?;
            request.push(b'\n');
            let Response { vector, end_byte, input_limit, .. } = self.run(request)?;
            if input_limit {
                return Err(EmbeddingError::InputLimit);
            }
            encoded.push(EncodedInput {
                vector,
                input_revision: input.revision(),
                encoded_coverage: EncodedCoverage { start_byte: 0, end_byte },
                truncated: end_byte < input.text.len(),
            });
        }
        let batch = EmbeddingBatch { space_id: self.space.id().clone(), inputs: encoded };
        validate_batch(&self.space, inputs, &batch)?;
        Ok(batch)
    }
}

struct Process {
    child: Child,
    input: ChildStdin,
    output: BufReader<ChildStdout>,
    last_used: Instant,
    _files: Vec<File>,
}

impl Process {
    async fn preheat(execution: Execution) -> Result<Self, EmbeddingError> {
        let (root, program, files) = tokio::task::spawn_blocking({
            let execution = execution.clone();
            move || {
                let root = checked_directory(&execution.root)?;
                let mut files = verified_files(&root, &execution.package)?;
                let program = match &execution.launch {
                    Launch::Release(bound) => {
                        let (path, pinned) = bound.as_ref().map_err(|error| *error)?.verify()?;
                        files.push(pinned);
                        path
                    }
                    #[cfg(feature = "test-fixtures")]
                    Launch::Fixture { program, .. } => program.clone(),
                };
                Ok::<_, EmbeddingError>((root, program, files))
            }
        })
        .await
        .map_err(|_| EmbeddingError::Load)??;
        let mut command = Command::new(program);
        #[cfg(feature = "test-fixtures")]
        if let Launch::Fixture { args, .. } = &execution.launch {
            command.args(args);
        }
        command
            .env_clear()
            .current_dir(&root)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null())
            .kill_on_drop(true);
        #[cfg(windows)]
        {
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            command.creation_flags(CREATE_NO_WINDOW);
            if let Some(system_root) = std::env::var_os("SystemRoot") {
                command.env("SystemRoot", system_root);
            }
        }
        #[cfg(feature = "test-fixtures")]
        if matches!(execution.launch, Launch::Fixture { .. }) {
            command.env("AURA_MEMORY_EMBEDDING_TEST_WORKER", "1");
        }
        let mut child = command.spawn().map_err(|_| EmbeddingError::Load)?;
        let input = child.stdin.take().ok_or(EmbeddingError::Load)?;
        let output = BufReader::new(child.stdout.take().ok_or(EmbeddingError::Load)?);
        let mut process = Self { child, input, output, last_used: Instant::now(), _files: files };
        let crt_hashes = match &execution.launch {
            Launch::Release(bound) => bound.as_ref().map_err(|error| *error)?.crt_hashes.clone(),
            #[cfg(feature = "test-fixtures")]
            Launch::Fixture { .. } => std::array::from_fn(|_| String::new()),
        };
        let package = execution.package;
        process
            .send_config(WorkerConfig {
                protocol: WORKER_PROTOCOL_VERSION,
                runtime: root.join(package.runtime.as_str()),
                model: root.join(package.model.as_str()),
                tokenizer: root.join(package.tokenizer.as_str()),
                max_tokens: package.max_tokens,
                input_bytes: package.input_bytes,
                dimensions: package.dimensions,
                pooling: package.pooling,
                normalization: package.normalization,
                query_prefix: package.query_prefix,
                note_prefix: package.note_prefix,
                crt_hashes,
            })
            .await?;
        let lines = match execution.launch {
            Launch::Release(_) => 1,
            #[cfg(feature = "test-fixtures")]
            Launch::Fixture { .. } => 8,
        };
        for _ in 0..lines {
            let reply = process.receive().await?;
            if serde_json::from_slice::<Ready>(&reply)
                .is_ok_and(|ready| ready.ready == WORKER_PROTOCOL_VERSION)
            {
                process.last_used = Instant::now();
                return Ok(process);
            }
            if let Ok(startup) = serde_json::from_slice::<StartupFailure>(&reply) {
                return Err(match startup.failed {
                    StartupFailureKind::UnsupportedCpu => EmbeddingError::UnsupportedCpu,
                    StartupFailureKind::CrtMissing => EmbeddingError::CrtMissing,
                    StartupFailureKind::CrtUnverified => EmbeddingError::CrtUnverified,
                    StartupFailureKind::CrtLoad => EmbeddingError::CrtLoad,
                });
            }
        }
        Err(EmbeddingError::InvalidResponse)
    }

    async fn send_config(&mut self, config: WorkerConfig) -> Result<(), EmbeddingError> {
        let mut bytes = serde_json::to_vec(&config).map_err(|_| EmbeddingError::Load)?;
        bytes.push(b'\n');
        self.send(&bytes).await
    }

    async fn send(&mut self, request: &[u8]) -> Result<(), EmbeddingError> {
        self.input.write_all(request).await.map_err(|_| EmbeddingError::Load)?;
        self.input.flush().await.map_err(|_| EmbeddingError::Load)
    }

    async fn receive(&mut self) -> Result<Vec<u8>, EmbeddingError> {
        let mut reply = Vec::new();
        (&mut self.output)
            .take(RESPONSE_LINE_BYTES as u64)
            .read_until(b'\n', &mut reply)
            .await
            .map_err(|_| EmbeddingError::Load)?;
        if reply.is_empty() {
            return Err(EmbeddingError::Load);
        }
        if reply.last() != Some(&b'\n') {
            return Err(EmbeddingError::InvalidResponse);
        }
        Ok(reply)
    }

    async fn exchange(&mut self, request: &[u8]) -> Result<Response, EmbeddingError> {
        self.send(request).await?;
        let response: Response = serde_json::from_slice(&self.receive().await?)
            .map_err(|_| EmbeddingError::InvalidResponse)?;
        if response.failed {
            return Err(EmbeddingError::Load);
        }
        self.last_used = Instant::now();
        Ok(response)
    }
}

async fn terminate(active: &mut Option<Process>) {
    if let Some(mut process) = active.take() {
        let _ = process.child.start_kill();
        let _ = tokio::time::timeout(Duration::from_secs(1), process.child.wait()).await;
    }
}

#[cfg(feature = "test-fixtures")]
pub fn fixture_worker(
    root: PathBuf,
    package: ModelPackage,
    program: PathBuf,
    args: Vec<String>,
    timeout: Duration,
) -> Result<Arc<dyn EmbeddingSource>, EmbeddingError> {
    Ok(WorkerSource::open(Execution {
        root,
        package,
        launch: Launch::Fixture { program, args, timeout },
    })?)
}

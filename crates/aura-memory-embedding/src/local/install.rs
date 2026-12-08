use super::{
    download::InstallFailure,
    files::{checked_directory, remove_owned},
    manifest::{LocalCatalog, ModelPackage},
    release_worker::ReleaseWorker,
    worker::WorkerSource,
};
use crate::{EmbeddingError, EmbeddingSource, HybridProfile, io_runtime};
use aura_domain_common::ArtifactId;
use aura_memory_domain::{
    MemoryLocalEmbeddingChoice, MemoryLocalEmbeddingFile, MemoryLocalEmbeddingState as Status,
    MemoryLocalEmbeddingStatus,
};
use aura_network_control::CoreHttpClientGateway;
use aura_tool_contract::ToolNetworkProxyV1;
use std::{
    fs,
    path::{Path, PathBuf},
    sync::{Arc, Mutex},
};
use tokio::sync::watch;

type Audit = dyn Fn(&str, u8, u16) + Send + Sync;

pub struct LocalModels {
    root: PathBuf,
    pub(super) catalog: LocalCatalog,
    pub(super) gateway: Arc<CoreHttpClientGateway>,
    pub(super) proxy: Box<dyn Fn() -> Option<ToolNetworkProxyV1> + Send + Sync>,
    worker: Result<ReleaseWorker, EmbeddingError>,
    pub(super) audit: Box<Audit>,
    state: Mutex<State>,
}

#[derive(Default)]
struct State {
    status: MemoryLocalEmbeddingStatus,
    cancel: Option<watch::Sender<bool>>,
    source: Option<(Arc<WorkerSource>, HybridProfile)>,
}

impl LocalModels {
    pub fn new(
        root: PathBuf,
        catalog: LocalCatalog,
        gateway: Arc<CoreHttpClientGateway>,
        worker: Result<ReleaseWorker, EmbeddingError>,
        proxy: impl Fn() -> Option<ToolNetworkProxyV1> + Send + Sync + 'static,
        audit: impl Fn(&str, u8, u16) + Send + Sync + 'static,
    ) -> Arc<Self> {
        Arc::new(Self {
            root,
            catalog,
            gateway,
            worker,
            proxy: Box::new(proxy),
            audit: Box::new(audit),
            state: Mutex::default(),
        })
    }

    pub(super) fn track_received(&self, bytes: u64) {
        let mut state = self.state.lock().unwrap_or_else(|error| error.into_inner());
        state.status.received_bytes += bytes;
        if state.status.received_bytes == state.status.total_bytes {
            state.status.state = Status::Verifying;
        }
    }

    pub fn choices(&self) -> Vec<MemoryLocalEmbeddingChoice> {
        self.catalog
            .packages
            .values()
            .map(|package| MemoryLocalEmbeddingChoice {
                id: package.id.clone(),
                title: package.title.clone(),
                bytes: package.bytes(),
                installed_bytes: package.installed_bytes(),
                memory: package.memory,
                files: package
                    .files
                    .iter()
                    .map(|file| MemoryLocalEmbeddingFile {
                        name: file.path.as_str().into(),
                        license: file.license.clone(),
                    })
                    .collect(),
            })
            .collect()
    }

    pub fn status(&self) -> MemoryLocalEmbeddingStatus {
        let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let installed = self.installed_path().exists();
        if state.status.state != Status::NotInstalled {
            let mut status = state.status.clone();
            status.has_installation = installed;
            if status.state == Status::Installed
                && let Some((source, _)) = &state.source
            {
                let (runtime, issue) = source.installation_state();
                status.state = runtime;
                status.issue = issue.map(|error| error.code().into());
            }
            return status;
        }
        if !installed {
            return MemoryLocalEmbeddingStatus::default();
        }
        match self.read_package() {
            Ok(package) => MemoryLocalEmbeddingStatus {
                model_id: Some(package.id.clone()),
                state: Status::Installed,
                has_installation: true,
                total_bytes: package.bytes(),
                received_bytes: package.bytes(),
                issue: None,
                issue_file: None,
            },
            Err(error) => MemoryLocalEmbeddingStatus {
                state: Status::NeedsReinstall,
                has_installation: true,
                issue: Some(error.code().into()),
                ..Default::default()
            },
        }
    }

    pub fn start(
        self: &Arc<Self>,
        model_id: &str,
    ) -> Result<MemoryLocalEmbeddingStatus, EmbeddingError> {
        let runtime = io_runtime()?;
        let package =
            self.catalog.packages.get(model_id).cloned().ok_or(EmbeddingError::Manifest)?;
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.cancel.is_some() {
            return Err(EmbeddingError::Busy);
        }
        let (cancel, cancel_rx) = watch::channel(false);
        state.cancel = Some(cancel);
        state.status = MemoryLocalEmbeddingStatus {
            model_id: Some(model_id.into()),
            state: Status::Downloading,
            has_installation: self.installed_path().exists(),
            total_bytes: package.bytes(),
            received_bytes: 0,
            issue: None,
            issue_file: None,
        };
        let owner = Arc::clone(self);
        runtime.spawn(async move {
            owner.install(package, cancel_rx).await;
        });
        Ok(state.status.clone())
    }

    pub fn cancel(&self) -> MemoryLocalEmbeddingStatus {
        {
            let state = self.state.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(cancel) = &state.cancel {
                cancel.send_replace(true);
            }
        }
        self.status()
    }

    pub fn uninstall(&self) -> Result<MemoryLocalEmbeddingStatus, EmbeddingError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.cancel.is_some() {
            return Err(EmbeddingError::Busy);
        }
        if let Some((source, _)) = state.source.take() {
            source.retire()?;
        }
        remove_owned(&self.root, &self.installed_path())?;
        state.status = MemoryLocalEmbeddingStatus::default();
        Ok(state.status.clone())
    }

    pub fn source(&self) -> Result<(Arc<dyn EmbeddingSource>, HybridProfile), EmbeddingError> {
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if state.cancel.is_some() {
            return Err(EmbeddingError::NotInstalled);
        }
        if let Some((source, profile)) = &state.source {
            if source.issue() == Some(EmbeddingError::Modified) {
                return Err(EmbeddingError::Modified);
            }
            return Ok((Arc::clone(source) as Arc<dyn EmbeddingSource>, *profile));
        }
        let package = self.read_package()?;
        let source =
            WorkerSource::new(self.installed_path(), package.clone(), self.worker.clone())?;
        state.status = MemoryLocalEmbeddingStatus {
            model_id: Some(package.id.clone()),
            state: Status::Installed,
            has_installation: true,
            total_bytes: package.bytes(),
            received_bytes: package.bytes(),
            issue: None,
            issue_file: None,
        };
        state.source = Some((Arc::clone(&source), package.retrieval));
        Ok((source, package.retrieval))
    }

    fn installed_path(&self) -> PathBuf {
        self.root.join("installed")
    }

    fn read_package(&self) -> Result<&ModelPackage, EmbeddingError> {
        let installed = self.installed_path();
        if !installed.exists() {
            return Err(EmbeddingError::NotInstalled);
        }
        checked_directory(&self.root)?;
        checked_directory(&installed)?;
        let marker = installed.join("installation.json");
        let meta = fs::symlink_metadata(&marker).map_err(|_| EmbeddingError::Modified)?;
        if meta.len() > 1024 || !meta.is_file() || meta.is_symlink() {
            return Err(EmbeddingError::Modified);
        }
        let selection = fs::read(&marker).map_err(|_| EmbeddingError::Modified)?;
        let (id, version): (String, String) =
            serde_json::from_slice(&selection).map_err(|_| EmbeddingError::Modified)?;
        self.catalog
            .packages
            .get(&id)
            .filter(|package| package.version == version)
            .ok_or(EmbeddingError::Modified)
    }

    async fn install(&self, package: ModelPackage, mut cancel: watch::Receiver<bool>) {
        let stage_name = format!(".download-{}", ArtifactId::new());
        let stage = self.root.join(&stage_name);
        let result = async {
            if !self.root.exists() {
                fs::create_dir_all(&self.root).map_err(|_| EmbeddingError::Download)?;
            }
            checked_directory(&self.root)?;
            fs::create_dir(&stage).map_err(|_| EmbeddingError::Download)?;
            self.download(&package, &stage, &mut cancel).await?;
            let marker = serde_json::to_vec(&(&package.id, &package.version))
                .map_err(|_| EmbeddingError::Manifest)?;
            tokio::fs::write(stage.join("installation.json"), marker)
                .await
                .map_err(|_| EmbeddingError::Download)?;
            tokio::task::spawn_blocking({
                let stage = stage.clone();
                let package = package.clone();
                move || {
                    super::files::verify(&stage, &package).map_err(|_| EmbeddingError::Integrity)
                }
            })
            .await
            .map_err(|_| EmbeddingError::Download)??;
            tokio::task::block_in_place(|| -> Result<(), InstallFailure> {
                let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
                if *cancel.borrow() {
                    return Err(EmbeddingError::Cancelled.into());
                }
                if let Some((source, _)) = state.source.take() {
                    source.retire()?;
                }
                publish(&self.root, &stage, &self.installed_path(), &stage_name)
                    .map_err(InstallFailure::from)
            })
        }
        .await;
        let cleanup = remove_owned(&self.root, &stage);
        let outcome = result.and(cleanup.map_err(InstallFailure::from));
        let mut state = self.state.lock().unwrap_or_else(|e| e.into_inner());
        state.cancel = None;
        match outcome {
            Ok(()) => state.status.state = Status::Installed,
            Err(failure) => {
                state.status.state = if failure.error == EmbeddingError::Cancelled {
                    Status::Cancelled
                } else {
                    Status::Failed
                };
                state.status.issue = Some(failure.error.code().into());
                state.status.issue_file = failure.file;
            }
        }
    }
}

fn publish(
    root: &Path,
    stage: &Path,
    installed: &Path,
    stage_name: &str,
) -> Result<(), EmbeddingError> {
    checked_directory(stage)?;
    let previous = root.join(format!("{stage_name}.old"));
    if installed.try_exists().map_err(|_| EmbeddingError::Modified)? {
        checked_directory(installed)?;
        fs::rename(installed, &previous).map_err(|_| EmbeddingError::Download)?;
    }
    if fs::rename(stage, installed).is_err() {
        if previous.exists() {
            fs::rename(&previous, installed).map_err(|_| EmbeddingError::Modified)?;
        }
        return Err(EmbeddingError::Download);
    }
    remove_owned(root, &previous)
}

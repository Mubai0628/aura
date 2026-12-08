use super::{
    LocalModels, archive,
    manifest::{ModelFile, ModelPackage},
};
use crate::EmbeddingError;
use aura_network_control::{GatewayStreamResponse, NetworkControlError};
use sha2::{Digest, Sha256};
use std::{io::SeekFrom, path::Path, time::Duration};
use tokio::{
    fs::File,
    io::{AsyncSeekExt, AsyncWriteExt},
    sync::watch,
};

const ATTEMPTS: usize = 3;
const RETRY_DELAY: Duration = Duration::from_millis(500);

pub(super) struct InstallFailure {
    pub(super) error: EmbeddingError,
    pub(super) file: Option<String>,
}

impl From<EmbeddingError> for InstallFailure {
    fn from(error: EmbeddingError) -> Self {
        Self { error, file: None }
    }
}

struct PartialAsset {
    file: File,
    offset: u64,
    exposed: u64,
    digest: Sha256,
}

enum AttemptError {
    Retry,
    Stop(EmbeddingError),
}

impl LocalModels {
    pub(super) async fn download(
        &self,
        package: &ModelPackage,
        stage: &Path,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), InstallFailure> {
        for (index, entry) in package.files.iter().enumerate() {
            self.fetch_file(stage, index, entry, cancel).await.map_err(|error| InstallFailure {
                error,
                file: (error != EmbeddingError::Cancelled).then(|| entry.path.as_str().into()),
            })?;
        }
        Ok(())
    }

    async fn fetch_file(
        &self,
        stage: &Path,
        index: usize,
        entry: &ModelFile,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), EmbeddingError> {
        let output = stage.join(entry.path.as_str());
        let parent = output.parent().ok_or(EmbeddingError::Manifest)?;
        tokio::fs::create_dir_all(parent).await.map_err(failed)?;
        let incoming = match &entry.download.archive {
            Some(_) => stage.join(format!(".asset-{index}.zip")),
            None => output.clone(),
        };
        let file = tokio::fs::OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(&incoming)
            .await
            .map_err(failed)?;
        self.download_one(entry, file, cancel).await?;
        let asset = entry.clone();
        let cancelled = cancel.clone();
        tokio::task::spawn_blocking(move || {
            if let Some(spec) = &asset.download.archive {
                archive::extract(&incoming, spec, &output, &asset, &cancelled)?;
                std::fs::remove_file(&incoming).map_err(failed)?;
            }
            archive::verify_signature(&output, &asset)
        })
        .await
        .map_err(failed)?
    }

    async fn download_one(
        &self,
        entry: &ModelFile,
        file: File,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), EmbeddingError> {
        let bytes = entry.download_bytes();
        let mut transfer = PartialAsset { file, offset: 0, exposed: 0, digest: Sha256::new() };
        let result = self.attempts(entry, &mut transfer, cancel).await;
        // Pending asynchronous writes must release the file before stage cleanup on Windows.
        let flushed = transfer.file.flush().await.map_err(failed);
        result?;
        flushed?;
        if transfer.offset != bytes
            || entry.download_hash().hex != format!("{:x}", transfer.digest.finalize())
        {
            return Err(EmbeddingError::Integrity);
        }
        transfer.file.sync_all().await.map_err(failed)
    }

    async fn attempts(
        &self,
        entry: &ModelFile,
        transfer: &mut PartialAsset,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), EmbeddingError> {
        for index in 0..ATTEMPTS {
            match self.download_attempt(entry, transfer, cancel).await {
                Ok(()) => return Ok(()),
                Err(AttemptError::Stop(error)) => return Err(error),
                Err(AttemptError::Retry) if index + 1 < ATTEMPTS => {
                    tokio::select! {
                        biased;
                        _ = cancel.wait_for(|&cancelled| cancelled) => return Err(EmbeddingError::Cancelled),
                        _ = tokio::time::sleep(RETRY_DELAY * (1 << index)) => {}
                    }
                }
                Err(AttemptError::Retry) => break,
            }
        }
        Err(EmbeddingError::Download)
    }

    async fn download_attempt(
        &self,
        entry: &ModelFile,
        transfer: &mut PartialAsset,
        cancel: &mut watch::Receiver<bool>,
    ) -> Result<(), AttemptError> {
        let bytes = entry.download_bytes();
        let mut response = tokio::select! {
            biased;
            _ = cancel.wait_for(|&cancelled| cancelled) => return Err(AttemptError::Stop(EmbeddingError::Cancelled)),
            opened = self.gateway.stream_release_asset_from(
                entry.download.url.clone(), bytes, (self.proxy)(), self.catalog.fixture,
                &entry.download.redirect_hosts, transfer.offset,
            ) => opened.map_err(transport_error)?,
        };
        (self.audit)(&response.final_origin.host, response.redirect_hops, response.status);
        if matches!(response.status, 408 | 429 | 500..=599) {
            return Err(AttemptError::Retry);
        }
        match response.status {
            200 => transfer.start_full().await?,
            206 if transfer.offset > 0 && correct_range(&response, transfer.offset, bytes) => {}
            206 => return Err(AttemptError::Stop(EmbeddingError::Integrity)),
            _ => return Err(AttemptError::Stop(EmbeddingError::Download)),
        }
        if response.headers.iter().any(|(name, coding)| {
            name.eq_ignore_ascii_case("content-encoding")
                && !coding.eq_ignore_ascii_case("identity")
        }) {
            return Err(AttemptError::Stop(EmbeddingError::Integrity));
        }
        loop {
            let received = tokio::select! {
                biased;
                _ = cancel.wait_for(|&cancelled| cancelled) => return Err(AttemptError::Stop(EmbeddingError::Cancelled)),
                received = response.body.next_chunk() => received,
            };
            match received {
                Ok(Some(chunk)) => {
                    let next = transfer.offset.saturating_add(chunk.len() as u64);
                    if next > bytes {
                        return Err(AttemptError::Stop(EmbeddingError::Integrity));
                    }
                    transfer.file.write_all(&chunk).await.map_err(write_error)?;
                    transfer.digest.update(&chunk);
                    transfer.offset = next;
                    if next > transfer.exposed {
                        self.track_received(next - transfer.exposed);
                        transfer.exposed = next;
                    }
                }
                Ok(None) => return Ok(()),
                Err(error) => {
                    let failure = transport_error(error);
                    if transfer.offset == bytes && matches!(failure, AttemptError::Retry) {
                        return Ok(());
                    }
                    return Err(failure);
                }
            }
        }
    }
}

impl PartialAsset {
    async fn start_full(&mut self) -> Result<(), AttemptError> {
        if self.offset > 0 {
            self.file.set_len(0).await.map_err(write_error)?;
            self.file.seek(SeekFrom::Start(0)).await.map_err(write_error)?;
            self.offset = 0;
            self.digest = Sha256::new();
        }
        Ok(())
    }
}

fn correct_range(response: &GatewayStreamResponse, offset: u64, bytes: u64) -> bool {
    let mut values =
        response.headers.iter().filter(|(name, _)| name.eq_ignore_ascii_case("content-range"));
    values
        .next()
        .is_some_and(|(_, value)| value.trim() == format!("bytes {offset}-{}/{bytes}", bytes - 1))
        && values.next().is_none()
}

fn transport_error(error: NetworkControlError) -> AttemptError {
    match error {
        NetworkControlError::RoutedTransport { error, .. } => transport_error(*error),
        NetworkControlError::Timeout
        | NetworkControlError::Transport(_)
        | NetworkControlError::ProxyInterrupted => AttemptError::Retry,
        NetworkControlError::DownloadLimitExceeded
        | NetworkControlError::ResponseTooLarge
        | NetworkControlError::ContentEncodingUnsupported
        | NetworkControlError::DecompressionFailed => AttemptError::Stop(EmbeddingError::Integrity),
        _ => AttemptError::Stop(EmbeddingError::Download),
    }
}

fn write_error(_: std::io::Error) -> AttemptError {
    AttemptError::Stop(EmbeddingError::Download)
}

fn failed<E>(_: E) -> EmbeddingError {
    EmbeddingError::Download
}

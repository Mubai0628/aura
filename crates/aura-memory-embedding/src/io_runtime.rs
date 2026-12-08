use crate::EmbeddingError;
use std::{
    future::Future,
    sync::{OnceLock, mpsc},
};
use tokio::runtime::Runtime;

pub fn io_runtime() -> Result<&'static Runtime, EmbeddingError> {
    static IO: OnceLock<Result<Runtime, EmbeddingError>> = OnceLock::new();
    IO.get_or_init(|| {
        tokio::runtime::Builder::new_multi_thread()
            .thread_name("aura-memory-embedding-io")
            .worker_threads(2)
            .enable_all()
            .build()
            .map_err(|_| EmbeddingError::Load)
    })
    .as_ref()
    .map_err(|error| *error)
}

pub fn wait_for_io<T: Send + 'static>(
    future: impl Future<Output = Result<T, EmbeddingError>> + Send + 'static,
) -> Result<T, EmbeddingError> {
    let (sender, receiver) = mpsc::sync_channel(1);
    io_runtime()?.spawn(async move {
        let _ = sender.send(future.await);
    });
    receiver.recv().map_err(|_| EmbeddingError::Load)?
}

mod archive;
mod download;
mod files;
mod release_worker;
pub use release_worker::{ReleaseWorker, WORKER_EXECUTABLE};
mod install;
mod manifest;
mod worker;

pub use install::LocalModels;
pub use manifest::{LocalCatalog, ModelFile, ModelPackage};
#[cfg(feature = "test-fixtures")]
pub use worker::fixture_worker;

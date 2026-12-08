//! The isolated desktop build can exercise the installer with a bounded loopback catalog.
use aura_memory_embedding::{EmbeddingError, local::LocalCatalog};
use std::{fs::File, io::Read, path::PathBuf};

const CATALOG_LIMIT: u64 = 1024 * 1024;

pub(super) fn load() -> Result<LocalCatalog, EmbeddingError> {
    let Some(path) = std::env::var_os("AURA_MEMORY_EMBEDDING_TEST_CATALOG") else {
        return LocalCatalog::release();
    };
    if std::env::var("AURA_E2E").as_deref() != Ok("1") {
        return Err(EmbeddingError::Manifest);
    }
    let path = PathBuf::from(path).canonicalize().map_err(|_| EmbeddingError::Manifest)?;
    let temp = std::env::temp_dir().canonicalize().map_err(|_| EmbeddingError::Manifest)?;
    if path == temp || !path.starts_with(temp) || !path.is_file() {
        return Err(EmbeddingError::Manifest);
    }
    let mut catalog = String::new();
    File::open(&path)
        .map_err(|_| EmbeddingError::Manifest)?
        .take(CATALOG_LIMIT + 1)
        .read_to_string(&mut catalog)
        .map_err(|_| EmbeddingError::Manifest)?;
    if catalog.len() as u64 > CATALOG_LIMIT {
        return Err(EmbeddingError::Manifest);
    }
    LocalCatalog::loopback_test_fixture(&catalog)
}

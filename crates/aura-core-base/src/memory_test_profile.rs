use std::path::PathBuf;

pub fn is_embed_method(method: &str) -> bool {
    aura_ipc::routes::isolated_memory_embed().is_some_and(|route| route.method == method)
}

pub fn is_association_method(method: &str) -> bool {
    aura_ipc::routes::isolated_memory_association().is_some_and(|route| route.method == method)
}

pub fn online_calibrations_path() -> Option<PathBuf> {
    #[cfg(not(any(test, feature = "test-hooks")))]
    {
        aura_ipc::routes::isolated_memory_embed()?;
        return std::env::var_os("AURA_MEMORY_TEST_ONLINE_CALIBRATIONS").map(PathBuf::from);
    }
    #[cfg(any(test, feature = "test-hooks"))]
    None
}

use super::classification::ControlResources;
use aura_core_base::release::CoreReleaseContext;
use std::path::PathBuf;

impl super::super::AgentExecution {
    pub fn register_runtime(&self, paths: &aura_config::AuraPaths, release: &CoreReleaseContext) {
        self.control_resources.register_runtime(paths, release);
        let _ = self.release.set(release.clone());
    }

    pub fn release_context(&self) -> Option<&CoreReleaseContext> {
        self.release.get()
    }
}

impl ControlResources {
    pub(in crate::agent_execution) fn for_databases(
        persistence: &aura_persistence::PersistenceCoordinator,
        journal: &crate::broker::BrokerJournal,
    ) -> anyhow::Result<Self> {
        let registry = Self::default();
        for database in [persistence.database_path().to_path_buf(), journal.lock()?.database_path()]
        {
            registry.register(database.clone());
            for suffix in ["-wal", "-shm"] {
                let mut name = database.as_os_str().to_os_string();
                name.push(suffix);
                registry.register(PathBuf::from(name));
            }
        }
        registry.register(journal.lock()?.root().join("v2-development.json"));
        // The index and metadata-only audit files are Core-owned state. This
        // never registers the actual global/project Vault as a control path:
        // fs.write's ordinary external-path rule for the global Vault stays intact.
        std::fs::create_dir_all(&journal.memory().roots().cache)?;
        registry.register(journal.memory().roots().cache.clone());
        Ok(registry)
    }
    pub fn register_runtime(&self, paths: &aura_config::AuraPaths, release: &CoreReleaseContext) {
        for module in aura_config::ConfigModule::ALL {
            self.register(paths.config_root.join(module.relative_path()));
        }
        for path in [
            &paths.config_history_dir,
            &paths.config_transaction_dir,
            &release.manifest_path,
            &release.elevated_helper_executable,
            &release.sandbox_host.executable,
            &release.egress_proxy.executable,
        ] {
            self.register(path.clone());
        }
        self.register(
            release.egress_proxy.executable.with_file_name("aura-memory-embedding-worker.exe"),
        );
        // This Core's data wherever it is, the files that say where it is, and Aura's data of
        // every namespace ask each time a model reaches into them. The global Memory Vault is not
        // among them: it stays an ordinary external folder.
        for root in paths.locations.protected_folders() {
            self.register_data_root(root);
        }
        for file in paths.locations.control_files() {
            self.register(file);
        }
        // The running Core itself is an actual bound runtime resource, even
        // when the surrounding source checkout is a user's ordinary workspace.
        if let Ok(executable) = std::env::current_exe() {
            self.register(executable);
        }
        if let Ok(base) = aura_windows_platform::common_application_data_directory()
            && let Some(root) = aura_backend_windows_user::installation::discover_published(
                &base.join("Aura/R06-Spike"),
            )
        {
            self.register(root);
        }
    }
}

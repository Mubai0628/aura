use aura_domain_common::WorkspaceId;
use aura_memory::{Vault, VaultRoots, VaultScope};
use std::{path::PathBuf, sync::Arc};

use super::sample_files::copy_sample_vault;

pub const CURRENT_REPORT: &str = "rules/report-b.md";
pub const PREVIOUS_REPORT: &str = "rules/report-a.md";
pub const REPORT_QUERY: &str = "题名规范";

pub struct SampleVault {
    pub root: PathBuf,
    pub cache: PathBuf,
    scope: VaultScope,
}

impl SampleVault {
    pub fn open(&self) -> Arc<Vault> {
        Vault::open(self.root.clone(), self.scope, &self.cache).expect("open fixed sample Vault")
    }
}

pub struct Sample {
    pub project_a: SampleVault,
    pub project_b: SampleVault,
    pub global: SampleVault,
    _temp: tempfile::TempDir,
}

impl Sample {
    pub fn new() -> Self {
        let temp = tempfile::tempdir().expect("fixed sample TEMP");
        let project = |name: &str| SampleVault {
            root: VaultRoots::project(&temp.path().join(name)),
            cache: temp.path().join("cache").join(format!("{name}.db")),
            scope: VaultScope::Project { workspace_id: WorkspaceId::new() },
        };
        let project_a = project("project-a");
        let project_b = project("project-b");
        let global = SampleVault {
            root: temp.path().join("global"),
            cache: temp.path().join("cache/global.db"),
            scope: VaultScope::Global,
        };
        for (name, vault) in
            [("project-a", &project_a), ("project-b", &project_b), ("global", &global)]
        {
            copy_sample_vault(name, &vault.root);
        }
        Self { project_a, project_b, global, _temp: temp }
    }
}

use super::assets::{REPO, StudyResult};
use aura_domain_common::{MemoryId, UtcTimestamp, WorkspaceId, WorkspacePath};
use aura_memory::{
    MemoryDocument, MemoryMetadata, MemoryScope, MemoryService, MemoryStatus, MemoryWorkspace,
    Vault, VaultRoots, render,
};
use serde::Deserialize;
use std::{collections::BTreeSet, fs, path::Path, sync::Arc};

#[derive(Clone, Copy, Debug, Deserialize, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub(super) enum Location {
    ProjectA,
    ProjectB,
    Global,
}

impl Location {
    pub fn index(self) -> usize {
        match self {
            Self::ProjectA => 0,
            Self::ProjectB => 1,
            Self::Global => 2,
        }
    }

    pub fn key(self) -> &'static str {
        ["project-a", "project-b", "global"][self.index()]
    }
}

#[derive(Deserialize)]
struct FixtureNote {
    vault: Location,
    path: String,
    body: String,
    status: Option<MemoryStatus>,
}

#[derive(Deserialize)]
pub(super) struct Probe {
    pub id: String,
    pub query: String,
    pub expected: Vec<String>,
    pub workspace: Option<Location>,
    #[serde(default)]
    pub task: Vec<String>,
    #[serde(default)]
    pub recent: Vec<String>,
    #[serde(default)]
    pub unrelated: bool,
}

#[derive(Deserialize)]
pub(super) struct Topic {
    pub id: String,
    notes: Vec<FixtureNote>,
    pub cases: Vec<Probe>,
}

pub(super) struct Corpus {
    pub vaults: [Arc<Vault>; 3],
    pub counts: [u32; 3],
    pub memory: MemoryService,
    pub projects: [MemoryWorkspace; 2],
    pub temp: tempfile::TempDir,
}

impl Corpus {
    pub fn stage(topics: &[Topic]) -> StudyResult<Self> {
        let temp = tempfile::tempdir()?;
        let roots = [
            VaultRoots::project(&temp.path().join("project-a")),
            VaultRoots::project(&temp.path().join("project-b")),
            temp.path().join("global"),
        ];
        let epoch: UtcTimestamp = "2026-09-12T10:00:00Z".parse().expect("synthetic cohort");
        let mut counts = [0; 3];
        let mut paths = BTreeSet::new();
        for topic in topics {
            for note in &topic.notes {
                let path = WorkspacePath::parse(&note.path).expect("reviewed synthetic note path");
                let index = note.vault.index();
                assert!(paths.insert((index, path.clone())), "duplicate fixture {}", topic.id);
                let scope = if note.vault == Location::Global {
                    MemoryScope::Global
                } else {
                    MemoryScope::Project
                };
                let mut metadata = MemoryMetadata::new(scope, "rules".into());
                let address = format!("{}/{}", note.vault.key(), path.as_str());
                let digest = blake3::hash(address.as_bytes());
                metadata.id = MemoryId::from_bytes(
                    digest.as_bytes()[..16].try_into().expect("16 byte fixture identity"),
                );
                metadata.created_at = epoch;
                metadata.updated_at = epoch;
                metadata.status = note.status.unwrap_or(MemoryStatus::Active);
                counts[index] += u32::from(!super::super::is_inactive(metadata.status));
                let markdown = render(&MemoryDocument { metadata, body: note.body.clone() })?;
                let file = roots[index].join(path.as_str());
                fs::create_dir_all(file.parent().expect("note parent"))?;
                fs::write(file, markdown)?;
            }
        }
        let projects = ["project-a", "project-b"].map(|name| MemoryWorkspace {
            workspace_id: WorkspaceId::new(),
            root: temp.path().join(name),
        });
        for project in &projects {
            fs::create_dir_all(&project.root)?;
        }
        let memory =
            MemoryService::new(VaultRoots::new(roots[2].clone(), temp.path().join("cache")));
        let vaults = [
            memory.vault(MemoryScope::Project, &projects[0])?,
            memory.vault(MemoryScope::Project, &projects[1])?,
            memory.global_vault()?,
        ];
        Ok(Self { vaults, counts, memory, projects, temp })
    }

    pub fn views(&self) -> [&Vault; 3] {
        std::array::from_fn(|slot| self.vaults[slot].as_ref())
    }
}

pub(super) fn fixture(name: &str) -> std::path::PathBuf {
    Path::new(REPO).join("fixtures/memory/association-n4").join(name)
}

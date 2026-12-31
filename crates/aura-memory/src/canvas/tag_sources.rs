use super::persistence;
use crate::{MemoryResult, VaultScope};
use aura_domain_common::MemoryId;
use aura_persistence_v2::memory::{IndexedFile, MemoryIndex};
use serde::{Deserialize, Serialize};
use std::{
    collections::{BTreeMap, BTreeSet},
    path::{Path, PathBuf},
    sync::Mutex,
};

pub(crate) struct TagSources {
    path: PathBuf,
    contents: Mutex<Option<TagFile>>,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct TagFile {
    users: BTreeMap<String, BTreeSet<String>>,
}

impl TagSources {
    pub fn new(cache: &Path, scope: VaultScope) -> Self {
        let owner = match scope {
            VaultScope::Global => "global".to_owned(),
            VaultScope::Project { workspace_id } => workspace_id.to_string(),
        };
        let folder = cache.parent().unwrap_or(cache).with_file_name("memory-association-control");
        Self {
            path: folder.join(format!("tag-sources-{owner}.v1.json")),
            contents: Mutex::default(),
        }
    }

    fn update<R>(&self, op: impl FnOnce(&mut TagFile) -> MemoryResult<R>) -> MemoryResult<R> {
        let mut contents = self.contents.lock().unwrap_or_else(|e| e.into_inner());
        if contents.is_none() {
            *contents = Some(persistence::read(&self.path)?.unwrap_or_default());
        }
        op(contents.as_mut().expect("opened tag source control"))
    }

    pub fn user(&self, id: MemoryId) -> MemoryResult<BTreeSet<String>> {
        self.update(|stored| Ok(stored.users.get(&id.to_string()).cloned().unwrap_or_default()))
    }

    pub fn feed_digest(&self, write: &mut impl FnMut(&[u8])) -> MemoryResult<()> {
        self.update(|stored| {
            write(&(stored.users.len() as u64).to_le_bytes());
            for (id, tags) in &stored.users {
                write(&(id.len() as u64).to_le_bytes());
                write(id.as_bytes());
                write(&(tags.len() as u64).to_le_bytes());
                for tag in tags {
                    write(&(tag.len() as u64).to_le_bytes());
                    write(tag.as_bytes());
                }
            }
            Ok(())
        })
    }

    pub fn observe<'a>(
        &self,
        index: &MemoryIndex,
        changed: impl Iterator<Item = &'a IndexedFile>,
    ) -> MemoryResult<()> {
        let mut updates = Vec::new();
        for file in changed {
            let Some(after) = file.note.as_ref().map(|note| &note.metadata) else { continue };
            let Some(before) = index.canvas_source(&file.path)?.map(|row| row.metadata) else {
                continue;
            };
            if before.id == after.id && before.tags != after.tags {
                updates.push((after.id.to_string(), before.tags, after.tags.clone()));
            }
        }
        if updates.is_empty() {
            return Ok(());
        }
        self.update(|stored| {
            let mut next = stored.clone();
            for (id, before, after) in updates {
                let user = next.users.entry(id).or_default();
                user.retain(|tag| after.contains(tag));
                user.extend(after.into_iter().filter(|tag| !before.contains(tag)));
            }
            next.users.retain(|_, tags| !tags.is_empty());
            persistence::save(&self.path, &next)?;
            *stored = next;
            Ok(())
        })
    }
}

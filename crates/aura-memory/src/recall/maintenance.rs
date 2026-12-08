use super::{pipeline::maintenance_search, verify::read_document};
use crate::{MemoryResult, MemoryStatus, Vault};
use aura_domain_common::MemoryId;

pub struct MaintenanceCandidate {
    pub id: MemoryId,
    pub path: String,
    pub hash: String,
    pub status: MemoryStatus,
    pub body: String,
}

impl Vault {
    pub fn maintenance_candidates(&self, query: &str) -> MemoryResult<Vec<MaintenanceCandidate>> {
        Ok(maintenance_search(self, query)?
            .hits
            .into_iter()
            .map(|hit| MaintenanceCandidate {
                id: hit.metadata.id,
                path: hit.path,
                hash: hit.hash,
                status: hit.metadata.status,
                body: hit.excerpt,
            })
            .collect())
    }

    pub(crate) fn contains_active_body(&self, body_hash: &str) -> MemoryResult<bool> {
        let candidates = self.lock().index.active_body_paths(body_hash)?;
        for path in candidates {
            if let Some(note) = read_document(self, &path, None, false)?
                && aura_persistence_v2::memory::body_hash(&note.body) == body_hash
            {
                return Ok(true);
            }
        }
        Ok(false)
    }
}

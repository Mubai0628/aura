use crate::{MemoryError, MemoryResult, Vault, audit::AuditLog};
use aura_domain_common::{ContentHash, SessionId, TurnTaskId, WorkspacePath};
use aura_fs_tools::vault::{VaultChange, VaultFileError, VaultRead};
use serde::{Deserialize, Serialize};
use std::collections::BTreeMap;

// Fixed-size rows leave each page well under the Vault's byte limit.
const PAGE_TURNS: usize = 2_000;

#[derive(Clone, Debug, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct OrganizedTurn {
    pub turn_id: TurnTaskId,
    pub request_hash: ContentHash,
    pub answer_hash: ContentHash,
}

#[derive(Clone, Debug, Default, Eq, PartialEq, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub struct ArchiveRunSources {
    pub included: Vec<OrganizedTurn>,
    pub omitted: Vec<TurnTaskId>,
}

struct Page {
    hash: Option<String>,
    rows: Vec<OrganizedTurn>,
}

impl Vault {
    pub fn organized_turns(
        &self,
        session: SessionId,
    ) -> MemoryResult<BTreeMap<TurnTaskId, OrganizedTurn>> {
        Ok(self.lock().audit.organized_table(session)?.0)
    }

    pub fn record_organized_turns(
        &self,
        session: SessionId,
        sources: &[OrganizedTurn],
    ) -> MemoryResult<()> {
        if sources.is_empty() {
            return Ok(());
        }
        let state = self.lock();
        let (mut known, index, mut page) = state.audit.organized_table(session)?;
        let mut new = Vec::new();
        for source in sources {
            if let Some(old) = known.insert(source.turn_id, source.clone()) {
                if old != *source {
                    return Err(MemoryError::Invalid("organized turn fingerprint changed"));
                }
            } else {
                new.push(source.clone());
            }
        }
        if new.is_empty() {
            return Ok(());
        }
        let mut changes = Vec::new();
        let available = (PAGE_TURNS - page.rows.len()).min(new.len());
        page.rows.extend(new.drain(..available));
        changes.push(page_change(session, index, page.hash, &page.rows)?);
        for (offset, rows) in new.chunks(PAGE_TURNS).enumerate() {
            changes.push(page_change(session, index + 1 + offset, None, rows)?);
        }
        state.audit.fs.apply(&changes)?;
        Ok(())
    }
}

impl AuditLog {
    fn organized_table(
        &self,
        session: SessionId,
    ) -> MemoryResult<(BTreeMap<TurnTaskId, OrganizedTurn>, usize, Page)> {
        let mut known = BTreeMap::new();
        let mut index = 0;
        loop {
            let read = self.read_optional(&page_path(session, index))?;
            let hash = read.as_ref().map(|read| read.hash.clone());
            let rows: Vec<OrganizedTurn> =
                read.map(|read| decode(&read.bytes)).transpose()?.unwrap_or_default();
            if rows.len() > PAGE_TURNS {
                return Err(MemoryError::Invalid("organized turn page size"));
            }
            for row in &rows {
                if known.insert(row.turn_id, row.clone()).is_some() {
                    return Err(MemoryError::Invalid("duplicate organized turn"));
                }
            }
            if rows.len() < PAGE_TURNS {
                return Ok((known, index, Page { hash, rows }));
            }
            index += 1;
        }
    }

    pub(crate) fn read_optional(&self, path: &WorkspacePath) -> MemoryResult<Option<VaultRead>> {
        match self.fs.read(path) {
            Ok(read) => Ok(Some(read)),
            Err(VaultFileError::Io(error)) if error.kind() == std::io::ErrorKind::NotFound => {
                Ok(None)
            }
            Err(error) => Err(error.into()),
        }
    }
}

fn page_path(session: SessionId, index: usize) -> WorkspacePath {
    let part = if index == 0 { String::new() } else { format!("-{index:06}") };
    WorkspacePath::parse(format!("organized/{session}{part}.json")).expect("typed session path")
}

fn page_change(
    session: SessionId,
    index: usize,
    expected_hash: Option<String>,
    rows: &[OrganizedTurn],
) -> MemoryResult<VaultChange> {
    Ok(VaultChange {
        path: page_path(session, index),
        expected_hash,
        bytes: Some(serde_json::to_vec(rows).map_err(|_| MemoryError::Invalid("organized turns"))?),
    })
}

fn decode(bytes: &[u8]) -> MemoryResult<Vec<OrganizedTurn>> {
    serde_json::from_slice(bytes).map_err(|_| MemoryError::Invalid("organized turns"))
}

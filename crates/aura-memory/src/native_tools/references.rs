use crate::{GraphNodeId, MemoryError, MemoryResult, VaultRoots, VaultScope};
use aura_domain_common::{MemoryId, SessionId};
use serde::{Deserialize, Serialize};
use std::{collections::BTreeMap, path::PathBuf, sync::Mutex};

const LIMIT: usize = 200_000;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
pub(super) struct Seen {
    pub subject: GraphNodeId,
    pub hash: String,
}

#[derive(Clone, Default, Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Ledger {
    seen: Vec<Seen>,
}

pub(crate) struct References {
    root: PathBuf,
    gate: Mutex<()>,
}

impl References {
    pub fn new(roots: &VaultRoots) -> Self {
        Self {
            root: roots.cache.with_file_name("memory-association-control").join("references"),
            gate: Mutex::default(),
        }
    }

    fn open(&self, session: SessionId) -> MemoryResult<(PathBuf, Ledger)> {
        let path = self.root.join(format!("{session}.v1.json"));
        let ledger = crate::canvas::persistence::read::<Ledger>(&path)?.unwrap_or_default();
        if ledger.seen.len() > LIMIT {
            return Err(MemoryError::AssociationControl);
        }
        Ok((path, ledger))
    }

    pub(super) fn show(&self, session: SessionId, rows: &[Seen]) -> MemoryResult<Vec<String>> {
        self.number(session, rows, None, true)
    }

    pub(super) fn preview(&self, session: SessionId, rows: &[Seen]) -> MemoryResult<Vec<String>> {
        self.number(session, rows, None, false)
    }

    pub(super) fn publish(
        &self,
        session: SessionId,
        rows: &[Seen],
        expected: &[String],
    ) -> MemoryResult<()> {
        self.number(session, rows, Some(expected), true)?;
        Ok(())
    }

    fn number(
        &self,
        session: SessionId,
        rows: &[Seen],
        expected: Option<&[String]>,
        save: bool,
    ) -> MemoryResult<Vec<String>> {
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        let (path, mut ledger) = self.open(session)?;
        let mut known = ledger
            .seen
            .iter()
            .enumerate()
            .map(|(index, item)| (item.subject, index))
            .collect::<BTreeMap<_, _>>();
        let mut updated = false;
        let mut result = Vec::with_capacity(rows.len());
        for row in rows {
            let index = if let Some(&index) = known.get(&row.subject) {
                if ledger.seen[index].hash != row.hash {
                    ledger.seen[index].hash.clone_from(&row.hash);
                    updated = true;
                }
                index
            } else {
                let index = ledger.seen.len();
                if index >= LIMIT {
                    return Err(MemoryError::Invalid("conversation memory number limit"));
                }
                ledger.seen.push(row.clone());
                known.insert(row.subject, index);
                updated = true;
                index
            };
            result.push(format!("n{}", index + 1));
        }
        if expected.is_some_and(|numbers| numbers != result) {
            return Err(MemoryError::Invalid(
                "conversation memory numbers changed during context preparation",
            ));
        }
        if updated && save {
            #[cfg(feature = "test-fixtures")]
            crate::search_probe::mark("before_ledger_write");
            crate::canvas::persistence::save(&path, &ledger)?;
            #[cfg(feature = "test-fixtures")]
            crate::search_probe::mark("ledger_write");
        }
        Ok(result)
    }

    pub(super) fn resolve(&self, session: SessionId, reference: &str) -> MemoryResult<Seen> {
        let Some(number) = reference
            .strip_prefix('n')
            .filter(|v| !v.starts_with('0') && v.bytes().all(|b| b.is_ascii_digit()))
            .and_then(|v| v.parse::<usize>().ok())
            .and_then(|v| v.checked_sub(1))
        else {
            return Err(MemoryError::NotFound);
        };
        let _guard = self.gate.lock().unwrap_or_else(|e| e.into_inner());
        self.open(session)?.1.seen.get(number).cloned().ok_or(MemoryError::NotFound)
    }
}

impl Seen {
    pub fn new(scope: VaultScope, memory_id: MemoryId, hash: String) -> Self {
        let subject = match scope {
            VaultScope::Global => GraphNodeId::Global { memory_id },
            VaultScope::Project { workspace_id } => {
                GraphNodeId::Project { workspace_id, memory_id }
            }
        };
        Self { subject, hash }
    }

    pub fn id_in(&self, scope: VaultScope) -> MemoryResult<MemoryId> {
        match (self.subject, scope) {
            (GraphNodeId::Global { memory_id }, VaultScope::Global) => Ok(memory_id),
            (
                GraphNodeId::Project { workspace_id, memory_id },
                VaultScope::Project { workspace_id: expected },
            ) if workspace_id == expected => Ok(memory_id),
            _ => Err(MemoryError::NotFound),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn trial_numbers_only_record_the_rows_that_fit() {
        let root = tempfile::tempdir().expect("isolated directory");
        let roots = VaultRoots::new(root.path().join("global"), root.path().join("cache"));
        let refs = References::new(&roots);
        let session = SessionId::new();
        let notes = ["included", "excluded"]
            .map(|hash| Seen::new(VaultScope::Global, MemoryId::new(), hash.into()));
        let numbers = refs.preview(session, &notes).expect("preview");
        assert_eq!(numbers, ["n1", "n2"]);
        assert!(refs.resolve(session, "n1").is_err());
        refs.publish(session, &notes[..1], &numbers[..1]).expect("fit");
        assert_eq!(refs.resolve(session, "n1").expect("shown").hash, "included");
        assert!(refs.resolve(session, "n2").is_err());
    }

    #[test]
    fn conversation_number_survives_owner_restart_and_refreshes_the_seen_revision() {
        let root = tempfile::tempdir().expect("isolated directory");
        let roots = VaultRoots::new(root.path().join("global"), root.path().join("cache"));
        let session = SessionId::new();
        let alternate = SessionId::new();
        let id = MemoryId::new();
        let refs = References::new(&roots);
        let note = Seen::new(VaultScope::Global, id, "previous".into());
        let number = &refs.show(session, &[note]).expect("publish reference")[0];
        assert_eq!(number, "n1");
        assert!(refs.resolve(alternate, number).is_err());
        drop(refs);
        let refs = References::new(&roots);
        assert_eq!(refs.resolve(session, number).expect("reopen").hash, "previous");
        assert_eq!(
            refs.show(session, &[Seen::new(VaultScope::Global, id, "current".into())])
                .expect("refresh"),
            vec!["n1"]
        );
        assert_eq!(refs.resolve(session, number).expect("refreshed").hash, "current");
    }
}

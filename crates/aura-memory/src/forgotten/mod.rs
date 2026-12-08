pub(crate) mod records;

use crate::{
    MemoryError, MemoryForgetAction, MemoryForgottenNote, MemoryForgottenPage, MemoryResult,
    MemoryStatus, MemoryWrite, Vault, WriteActor, recall::read_current_document,
};
use aura_domain_common::{ContentHash, MemoryId, UtcTimestamp, WorkspacePath};

const PAGE: usize = 50;

impl Vault {
    fn restore_info(
        &self,
        id: MemoryId,
        hash: &str,
    ) -> MemoryResult<(MemoryStatus, Option<UtcTimestamp>)> {
        let state = self.lock();
        if state.recovery_required {
            return Err(MemoryError::RecoveryRequired);
        }
        let record = state.forget_records.get(id)?;
        Ok(match record {
            Some(record) if record.after_hash == hash => (record.previous, Some(record.at)),
            _ => (MemoryStatus::Active, None),
        })
    }

    pub fn change_forgotten(
        &self,
        id: MemoryId,
        expected_hash: &str,
        action: MemoryForgetAction,
        actor: &WriteActor,
    ) -> MemoryResult<(String, MemoryStatus)> {
        if !ContentHash::is_valid_hex(expected_hash) {
            return Err(MemoryError::Invalid("expected_hash must be a lowercase BLAKE3 hash"));
        }
        let mut read = self.read_id(id)?;
        if read.hash != expected_hash {
            return Err(MemoryError::Conflict { current_hash: read.hash });
        }
        let status = match (action, read.note.metadata.status) {
            (MemoryForgetAction::Restore, MemoryStatus::Forgotten) => {
                self.restore_info(id, expected_hash)?.0
            }
            (MemoryForgetAction::Forget, MemoryStatus::Forgotten) => {
                return Err(MemoryError::ForgetState);
            }
            (MemoryForgetAction::Forget, _) => MemoryStatus::Forgotten,
            (MemoryForgetAction::Restore, _) => return Err(MemoryError::ForgetState),
        };
        read.note.metadata.status = status;
        let write =
            MemoryWrite { path: read.path, expected_hash: Some(read.hash), note: read.note };
        let hashes = self.write_visibility(&[write], actor)?;
        Ok((hashes.into_iter().next().expect("one status change"), status))
    }

    pub fn forgotten_page(
        &self,
        after: Option<&WorkspacePath>,
    ) -> MemoryResult<MemoryForgottenPage> {
        let paths = {
            let state = self.lock();
            self.require_available()?;
            if state.recovery_required {
                return Err(MemoryError::RecoveryRequired);
            }
            state
                .index
                .forgotten_paths(after.map_or("", WorkspacePath::as_str), (PAGE + 1) as u32)?
        };
        let mut notes = Vec::new();
        let mut next = None;
        for (index, raw) in paths.iter().take(PAGE).enumerate() {
            let path = WorkspacePath::parse(raw)
                .map_err(|_| MemoryError::Invalid("indexed forgotten path"))?;
            if index + 1 == PAGE && paths.len() > PAGE {
                next = Some(path.clone());
            }
            let Some((hash, note)) = read_current_document(self, &path, None)? else { continue };
            if note.metadata.status == MemoryStatus::Forgotten {
                let (restore_to, forgotten_at) = self.restore_info(note.metadata.id, &hash)?;
                notes.push(MemoryForgottenNote {
                    id: note.metadata.id,
                    title: crate::display::title(&note),
                    path,
                    hash,
                    forgotten_at,
                    restore_to,
                });
            }
        }
        Ok(MemoryForgottenPage { notes, after: next })
    }
}

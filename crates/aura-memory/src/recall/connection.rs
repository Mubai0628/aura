use crate::{MemoryResult, Vault};
use aura_persistence_v2::memory::MemoryIndex;
use std::{ops::Deref, sync::MutexGuard};

pub(crate) enum RecallReader<'a> {
    Shared(MutexGuard<'a, Option<MemoryIndex>>),
    Independent(Box<MemoryIndex>),
}

impl<'a> RecallReader<'a> {
    pub(crate) fn open(vault: &'a Vault) -> MemoryResult<Self> {
        // Preserve the SQLite page cache across sequential queries without serializing
        // concurrent readers or borrowing the writer's longer busy handler.
        if let Ok(mut reader) = vault.recall_reader.try_lock() {
            if reader.is_none() {
                *reader = Some(MemoryIndex::open_recall_reader(&vault.cache)?);
            }
            Ok(Self::Shared(reader))
        } else {
            Ok(Self::Independent(Box::new(MemoryIndex::open_recall_reader(&vault.cache)?)))
        }
    }
}

impl Deref for RecallReader<'_> {
    type Target = MemoryIndex;

    fn deref(&self) -> &MemoryIndex {
        match self {
            Self::Shared(reader) => reader.as_ref().expect("opened recall reader"),
            Self::Independent(reader) => reader,
        }
    }
}

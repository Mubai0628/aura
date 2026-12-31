//! Durable admission and publication. No database or file lock is held while
//! the working tree changes. A reservation is consumed only by the same receipt.
use super::*;
use crate::{
    legacy, policy, receipts,
    vault::{self, Vault},
};
use rusqlite::{TransactionBehavior, params};

#[derive(Debug)]
pub(super) struct CapacityReached;
impl std::fmt::Display for CapacityReached {
    fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
        f.write_str("checkpoint.quota")
    }
}
impl std::error::Error for CapacityReached {}

#[derive(Clone)]
pub(super) enum Receipt {
    Sealed(PathBuf),
    Indexed(TurnTaskId, EventId),
}

pub fn forget(database: &Path, session: SessionId) -> Result<()> {
    let root = database.with_file_name("task-checkpoints");
    let _guard = vault::guard(&root);
    if !root.try_exists()? {
        return Ok(());
    }
    let _held = vault::folder(&root, false)?;
    if vault::ordinary_file(&root.join(vault::FILE))? {
        let mut store = Vault::open(&root)?;
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        // Content never crosses session boundaries. Deleting this session leaves
        // no basis, delta or pin even when publication was interrupted.
        for sql in [
            "DELETE FROM receipts WHERE session=?",
            "DELETE FROM objects WHERE session=?",
            "DELETE FROM pins WHERE session=?",
        ] {
            tx.execute(sql, [session.to_string()])?;
        }
        vault::advance(tx)?;
    }
    legacy::forget(&root, session)
}

impl Ledger {
    pub(super) fn reserve(&self, record: &Record, output_bytes: usize) -> Result<Receipt> {
        let planned = output_bytes as u64;
        let count = record.changes.len() as u64;
        // Allow for authenticated chunks, record growth, B-tree splits and
        // the future rollback markers without persisting unverified postimages.
        let room = planned
            .saturating_add(planned.div_ceil(crate::codec::PIECE as u64) * 512)
            .saturating_add(8192 + count * 16384);
        ensure!(room <= crate::codec::MAX_SEALED as u64, "checkpoint.preimage_too_large");
        let _guard = vault::guard(&self.root);
        let mut store = Vault::open(&self.root)?;
        let id = EventId::new();
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let hard = u64::from(policy::get(&tx)?.hard_limit_mib) * policy::MIB;
        let prior =
            legacy::inventory(&self.root)?.iter().fold(0_u64, |n, e| n.saturating_add(e.charge));
        receipts::put(&tx, &store.salt, self, id, record, Some(room))?;
        let total =
            vault::footprint(&tx)?.saturating_add(prior).saturating_add(vault::reserved(&tx)?);
        ensure!(total <= hard, CapacityReached);
        vault::advance(tx)?;
        Ok(Receipt::Indexed(record.turn, id))
    }

    pub(super) fn complete(&self, slot: &Receipt, record: &Record) -> Result<()> {
        let _guard = vault::guard(&self.root);
        let Receipt::Indexed(turn, id) = slot else { anyhow::bail!("checkpoint.wrong_slot") };
        ensure!(*turn == record.turn, "checkpoint.wrong_turn");
        let mut store = Vault::open(&self.root)?;
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        receipts::put(&tx, &store.salt, self, *id, record, None)?;
        vault::advance(tx)
    }

    pub(super) fn amend(
        &self,
        slot: &Receipt,
        update: impl FnOnce(&mut Record) -> Result<()>,
    ) -> Result<()> {
        let _guard = vault::guard(&self.root);
        let mut store = Vault::open(&self.root)?;
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        match slot {
            Receipt::Sealed(file) => {
                let mut record = self.legacy_read(file)?;
                update(&mut record)?;
                self.legacy_update(file, &record)?;
            }
            Receipt::Indexed(turn, id) => {
                let mut record = receipts::read(&tx, &store.salt, self, *id, *turn)?;
                update(&mut record)?;
                receipts::put(&tx, &store.salt, self, *id, &record, None)?;
            }
        }
        vault::advance(tx)
    }

    pub(super) fn visit(
        &self,
        turns: &[TurnTaskId],
        mut read: impl FnMut(Receipt, Record) -> Result<()>,
    ) -> Result<()> {
        let _guard = vault::guard(&self.root);
        if !self.root.try_exists()? {
            return Ok(());
        }
        let _held = vault::folder(&self.root, false)?;
        let old = legacy::list(&self.root, self.session)?;
        let vault = vault::ordinary_file(&self.root.join(vault::FILE))?
            .then(|| Vault::open(&self.root))
            .transpose()?;
        let connection = vault.as_ref().map(|v| v.db.unchecked_transaction()).transpose()?;
        for turn in turns {
            for entry in old.iter().filter(|r| r.turn == Some(*turn)) {
                let record = self.legacy_read(&entry.path)?;
                ensure!(record.turn == *turn, "checkpoint.wrong_turn");
                read(Receipt::Sealed(entry.path.clone()), record)?;
            }
            if let (Some(v), Some(db)) = (&vault, &connection) {
                let mut query =
                    db.prepare("SELECT id FROM receipts WHERE session=? AND turn=? ORDER BY seq")?;
                let ids = query
                    .query_map(params![self.session.to_string(), turn.to_string()], |r| {
                        r.get::<_, String>(0)
                    })?;
                for raw in ids {
                    let id = raw?.parse()?;
                    let record = receipts::read(db, &v.salt, self, id, *turn)?;
                    read(Receipt::Indexed(*turn, id), record)?;
                }
            }
        }
        Ok(())
    }
}

#[cfg(test)]
mod tests;

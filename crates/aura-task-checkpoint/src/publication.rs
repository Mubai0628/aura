//! A reserved byte belongs to a live file publisher. Dropping an unfinished
//! callback or losing its process does not turn its preimage into a result.
use super::*;
use crate::{
    disk::Receipt,
    vault::{self, Vault},
};
use aura_windows_platform::{retain_process, snapshot_process};
use rusqlite::{TransactionBehavior, params};
use std::sync::LazyLock;

pub(super) fn started() -> Option<u64> {
    static START: LazyLock<Option<u64>> = LazyLock::new(|| {
        snapshot_process(std::process::id()).ok().map(|id| id.creation_time_100ns)
    });
    *START
}

pub(super) fn owner_exited(pid: u32, birth: u64) -> bool {
    if pid == std::process::id() {
        return started().is_some_and(|time| time != birth);
    }
    // Windows returns ERROR_INVALID_PARAMETER for a PID with no process.
    // An access error or an indeterminate wait must keep the reservation.
    match retain_process(pid) {
        Ok(handle) => {
            handle.identity().creation_time_100ns != birth
                || matches!(handle.is_running(), Ok(false))
        }
        Err(e) => pid != 0 && e.raw_os_error() == Some(87),
    }
}

pub(super) struct Pending {
    ledger: Ledger,
    slot: Receipt,
    done: bool,
}

impl Pending {
    pub fn new(ledger: &Ledger, slot: Receipt) -> Self {
        Self { ledger: ledger.clone(), slot, done: false }
    }
    pub fn complete(mut self, record: &Record) -> Result<()> {
        self.ledger.complete(&self.slot, record)?;
        self.done = true;
        Ok(())
    }

    fn release(&self) -> Result<()> {
        let Receipt::Indexed(turn, id) = &self.slot else { return Ok(()) };
        let root = &self.ledger.root;
        let _guard = vault::guard(root);
        if !vault::ordinary_file(&root.join(vault::FILE))? {
            return Ok(());
        }
        let mut store = Vault::open(root)?;
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        let changed = tx.execute(
            "UPDATE receipts SET reserved=0,publisher=NULL,publisher_start=NULL
             WHERE id=? AND session=? AND turn=? AND reserved>0 AND unsettled=1",
            params![id.to_string(), self.ledger.session.to_string(), turn.to_string()],
        )?;
        if changed > 0 {
            vault::advance(tx)?;
        }
        Ok(())
    }
}

impl Drop for Pending {
    fn drop(&mut self) {
        if !self.done {
            // Failure here leaves conservative accounting until process exit.
            let _ = self.release();
        }
    }
}

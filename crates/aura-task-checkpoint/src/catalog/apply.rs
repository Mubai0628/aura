use super::*;
use rusqlite::{TransactionBehavior, params};

impl Plan {
    fn selected(&self, change: &CheckpointAction, batch: usize) -> Result<Vec<Task>> {
        match *change {
            CheckpointAction::Clean => {
                let mut rows: Vec<_> = self.points.iter().filter(|(_, p)| p.eligible()).collect();
                rows.sort_by_key(|(key, p)| {
                    (p.status != CheckpointStatus::Expired, p.latest, **key)
                });
                Ok(rows.into_iter().take(batch).map(|(key, _)| *key).collect())
            }
            CheckpointAction::Remove { session_id, root_user_event_id } => {
                let task = (session_id, root_user_event_id);
                let point =
                    self.points.get(&task).ok_or_else(|| anyhow::anyhow!("checkpoint.stale"))?;
                ensure!(point.status != CheckpointStatus::Protected, "checkpoint.protected");
                // Unpinning is a separate, revision-bound decision.
                ensure!(!point.pinned, "checkpoint.pinned");
                Ok(vec![task])
            }
            CheckpointAction::Configure { policy } => {
                ensure!(policy == self.policy, "checkpoint.preview_required");
                policy::validate(&policy)?;
                Ok(vec![])
            }
            CheckpointAction::Pin { session_id, root_user_event_id, pinned } => {
                let task = (session_id, root_user_event_id);
                ensure!(
                    self.points.get(&task).is_some_and(|p| p.pinned != pinned),
                    "checkpoint.stale"
                );
                Ok(vec![])
            }
        }
    }

    pub(super) fn apply(self, change: CheckpointAction, batch: usize) -> Result<CheckpointResult> {
        ensure!(
            self.policy == self.inventory.policy
                || matches!(change, CheckpointAction::Configure { .. }),
            "checkpoint.preview_only"
        );
        let selected = self.selected(&change, batch)?;
        if selected.is_empty() && matches!(change, CheckpointAction::Clean) {
            return Ok(CheckpointResult { removed_tasks: 0, released_bytes: 0 });
        }
        let snapshot = &self.inventory;
        let _lock = vault::guard(&snapshot.root);
        let before = vault::ordinary_file(&snapshot.root.join(vault::FILE))?;
        ensure!(before == snapshot.generation.is_some(), "checkpoint.stale");
        let mut store = Vault::open(&snapshot.root)?;
        let tx = store.db.transaction_with_behavior(TransactionBehavior::Immediate)?;
        ensure!(
            inventory::generation(&tx)? == snapshot.generation.unwrap_or(1),
            "checkpoint.stale"
        );
        ensure!(legacy::inventory(&snapshot.root)? == snapshot.legacy, "checkpoint.stale");
        let mut legacy_files = vec![];
        match change {
            CheckpointAction::Configure { policy } => policy::set(&tx, &policy)?,
            CheckpointAction::Pin { session_id, root_user_event_id, pinned } => {
                let sql = if pinned {
                    "INSERT INTO pins(session,turn) VALUES(?,?)"
                } else {
                    "DELETE FROM pins WHERE session=? AND turn=?"
                };
                ensure!(
                    tx.execute(
                        sql,
                        params![session_id.to_string(), root_user_event_id.to_string()]
                    )? == 1,
                    "checkpoint.stale"
                );
            }
            CheckpointAction::Clean | CheckpointAction::Remove { .. } => {
                for key in &selected {
                    let point = &self.points[key];
                    for id in &point.receipts {
                        vault::erase(&tx, id)?;
                    }
                    for &i in &point.legacy {
                        let entry = &snapshot.legacy[i];
                        let ledger = Ledger {
                            root: snapshot.root.clone(),
                            session: key.0,
                            workspace: point.workspace,
                            expected: Default::default(),
                        };
                        let record = ledger.legacy_read(&entry.path)?;
                        ensure!(record.settled(), "checkpoint.protected");
                        legacy_files.push(entry);
                    }
                }
            }
        }
        vault::advance(tx)?;
        // Original receipts remain independent files. Delete only validated
        // members of the reviewed set; failure never starts a second operation.
        for file in &legacy_files {
            let parent =
                file.path.parent().ok_or_else(|| anyhow::anyhow!("checkpoint.no_parent"))?;
            let _held = vault::folder(parent, false)?;
            ensure!(vault::ordinary_file(&file.path)?, "checkpoint.lost_legacy");
            std::fs::remove_file(&file.path)?;
        }
        let legacy = snapshot
            .legacy
            .iter()
            .map(|r| r.bytes)
            .sum::<u64>()
            .saturating_sub(legacy_files.iter().map(|r| r.bytes).sum());
        let after = vault::footprint(&store.db)?.saturating_add(legacy);
        Ok(CheckpointResult {
            removed_tasks: u32::try_from(selected.len())?,
            released_bytes: snapshot.bytes.saturating_sub(after),
        })
    }
}

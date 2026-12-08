//! The stepped purge disables SQLite cascades, so these two references follow their deleted parents explicitly.
use aura_persistence_core::StoreResult;
use rusqlite::Transaction;

use crate::model::evidence;

pub(super) struct Parent {
    pub key: &'static str,
    pub child: &'static str,
    child_key: &'static str,
}

pub(super) fn parent(table: &str) -> Option<Parent> {
    match table {
        "events" => {
            Some(Parent { key: "event_id", child: "model_event_evidence", child_key: "event_id" })
        }
        "transport_attempts" => {
            Some(Parent { key: "id", child: "model_attempt_evidence", child_key: "attempt_id" })
        }
        _ => None,
    }
}

pub(super) fn remove_references(
    tx: &Transaction<'_>,
    parent: &Parent,
    ids: &[String],
) -> StoreResult<()> {
    if ids.is_empty() {
        return Ok(());
    }
    let mut delete = tx.prepare(&format!(
        "DELETE FROM {} WHERE {} IN (SELECT value FROM json_each(?1)) RETURNING evidence_id",
        parent.child, parent.child_key,
    ))?;
    let frames = delete
        .query_map([serde_json::to_string(ids)?], |row| row.get(0))?
        .collect::<Result<Vec<i64>, _>>()?;
    evidence::collect_frames(tx, &frames)
}

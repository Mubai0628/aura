//! The outbox is a latest-value store for the reviewed projections. Only
//! unpublished workspace snapshots are replayed; their publication settles them.
use aura_domain_common::UtcTimestamp;
use rusqlite::{Connection, Transaction, params};

use crate::PersistenceError;

pub(crate) mod retired_runtime;

const KINDS: [&str; 14] = [
    "model_settings",
    "provider_catalog",
    "endpoint_detail",
    "model_profile",
    "session_model_selector",
    "model_availability_test",
    "model_discovery",
    "tool_definition",
    "tool_settings",
    "tool_package_list",
    "security_runtime",
    "security_session_permission",
    "security_pending_approval",
    "workspace_session",
];
const WORKSPACE: &str = "workspace_session";
const INDEX: &str = "CREATE INDEX IF NOT EXISTS projection_outbox_by_key
    ON projection_outbox(projection_kind, projection_key, outbox_id);";

pub(crate) fn ensure_key_index(db: &Connection) -> rusqlite::Result<()> {
    db.execute_batch(INDEX)
}

fn kind_list() -> String {
    KINDS.map(|kind| format!("'{kind}'")).join(",")
}

/// An older database can lack the key index. Grouping in one pass also works on
/// that schema, and a store without stale rows does not need to create an index here.
pub(crate) fn has_prunable(db: &Connection) -> rusqlite::Result<bool> {
    let has_outbox: bool = db.query_row(
        "SELECT EXISTS(SELECT 1 FROM sqlite_schema WHERE name='projection_outbox')",
        [],
        |row| row.get(0),
    )?;
    if !has_outbox {
        return Ok(false);
    }
    if retired_runtime::any(db)? {
        return Ok(true);
    }
    db.query_row(
        &format!(
            "SELECT EXISTS(
                 SELECT 1 FROM projection_outbox
                 WHERE projection_kind IN ({})
                 GROUP BY projection_kind, projection_key
                 HAVING min(CASE WHEN projection_kind <> '{WORKSPACE}'
                                   OR published_at IS NOT NULL THEN outbox_id END) < max(outbox_id)
             )",
            kind_list()
        ),
        [],
        |row| row.get(0),
    )
}

/// Compute supersession again inside the maintenance transaction.
pub(crate) fn prune_sql() -> String {
    format!(
        "BEGIN IMMEDIATE;
         {INDEX}
         {}
         DELETE FROM projection_outbox AS old
         WHERE old.projection_kind IN ({})
           AND (old.projection_kind <> '{WORKSPACE}' OR old.published_at IS NOT NULL)
           AND EXISTS (
               SELECT 1 FROM projection_outbox AS newer
               WHERE newer.projection_kind = old.projection_kind
                 AND newer.projection_key = old.projection_key
                 AND newer.outbox_id > old.outbox_id
           );
         COMMIT;",
        retired_runtime::offline_sql(),
        kind_list(),
    )
}

pub(crate) fn counts(db: &Connection) -> rusqlite::Result<(i64, i64)> {
    db.query_row(
        "SELECT (SELECT count(*) FROM projection_outbox), (SELECT count(*) FROM projection_revisions)",
        [],
        |row| Ok((row.get(0)?, row.get(1)?)),
    )
}

/// The caller allocates a revision and appends its replacement in this same
/// transaction. A rollback therefore leaves the previously readable row intact.
pub(crate) fn before_append(tx: &Transaction<'_>, kind: &str, key: &str) -> rusqlite::Result<()> {
    if KINDS.contains(&kind) {
        tx.execute(
            "DELETE FROM projection_outbox
             WHERE projection_kind=?1 AND projection_key=?2
               AND (projection_kind <> 'workspace_session' OR published_at IS NOT NULL)",
            params![kind, key],
        )?;
    }
    Ok(())
}

pub(crate) fn mark_workspace_published(
    db: &mut Connection,
    outbox_id: i64,
) -> Result<(), PersistenceError> {
    let tx = db.transaction()?;
    mark_published(&tx, outbox_id)?;
    tx.commit()?;
    Ok(())
}

pub(crate) fn mark_published(tx: &Transaction<'_>, outbox_id: i64) -> rusqlite::Result<()> {
    tx.execute(
        "UPDATE projection_outbox SET published_at=?1 WHERE outbox_id=?2",
        params![UtcTimestamp::now().to_string(), outbox_id],
    )?;
    tx.execute(
        "DELETE FROM projection_outbox AS old
         WHERE old.outbox_id=?1 AND old.projection_kind='workspace_session'
           AND EXISTS (
               SELECT 1 FROM projection_outbox AS newer
               WHERE newer.projection_kind=old.projection_kind
                 AND newer.projection_key=old.projection_key
                 AND newer.outbox_id > old.outbox_id
           )",
        [outbox_id],
    )?;
    Ok(())
}

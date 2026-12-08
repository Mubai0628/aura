//! Runtime-scoped projections have no reader once their runtime ends.
use aura_domain_common::RuntimeInstanceId;
use rusqlite::Connection;

use super::kind_list;
use crate::{PersistenceCoordinator, PersistenceError};

/// Cap the number of independently keyed snapshots one writer job can remove.
const BATCH: usize = 32;

fn candidates(while_serving: bool) -> String {
    let active_guard = if while_serving {
        "AND runtime <> ?1 AND NOT EXISTS(
             SELECT 1 FROM runtime_instances
             WHERE runtime_instance_id=runtime AND ended_at IS NULL
         )"
    } else {
        ""
    };
    // ProjectionKey carries three fields. A key with unfamiliar fields or an
    // invalid RuntimeInstanceId is left alone. Workspace snapshots have their
    // own publication and replay protocol.
    format!(
        "WITH keys AS (
             SELECT projection_kind, projection_key FROM projection_revisions
             WHERE projection_kind IN ({kinds}) AND projection_kind<>'workspace_session'
             UNION
             SELECT projection_kind, projection_key FROM projection_outbox
             WHERE projection_kind IN ({kinds}) AND projection_kind<>'workspace_session'
         ), scoped AS (
             SELECT projection_kind, projection_key,
                 CASE WHEN json_valid(projection_key) THEN
                     CASE WHEN json_type(projection_key, '$.projection_scope')='object'
                               AND json_extract(projection_key, '$.projection_kind')=projection_kind
                               AND (SELECT count(*) FROM json_each(projection_key))=3
                          THEN json_extract(projection_key, '$.runtime_instance_id') END
                 END AS runtime
             FROM keys
         )
         SELECT projection_kind, projection_key FROM scoped
         WHERE typeof(runtime)='text' AND length(runtime)=30
           AND substr(runtime,1,5) GLOB 'run_[0-7]'
           AND substr(runtime,5) NOT GLOB '*[^0123456789ABCDEFGHJKMNPQRSTVWXYZ]*'
           {active_guard}",
        kinds = kind_list(),
    )
}

pub(super) fn any(db: &Connection) -> rusqlite::Result<bool> {
    db.query_row(&format!("SELECT EXISTS({})", candidates(false)), [], |row| row.get(0))
}

/// The launcher owns the database here. Clear the selected pairs together
/// inside the same transaction as the rest of projection maintenance.
pub(super) fn offline_sql() -> String {
    format!(
        "CREATE TEMP TABLE retired_projection_keys(kind TEXT, key TEXT, PRIMARY KEY(kind,key))
         WITHOUT ROWID;
         INSERT INTO retired_projection_keys {};
         DELETE FROM projection_outbox WHERE (projection_kind,projection_key) IN retired_projection_keys;
         DELETE FROM projection_revisions WHERE (projection_kind,projection_key) IN retired_projection_keys;
         DROP TABLE retired_projection_keys;",
        candidates(false)
    )
}

pub(crate) fn after_ready(
    store: &PersistenceCoordinator,
) -> Result<(usize, usize), PersistenceError> {
    let runtime = store.runtime_instance_id();
    let sql = candidates(true);
    let candidates = store.with_reader(|db| {
        let mut statement = db.prepare(&sql)?;
        let rows = statement
            .query_map([runtime.to_string()], |row| Ok((row.get(0)?, row.get(1)?)))?
            .collect::<Result<Vec<(String, String)>, _>>()?;
        Ok(rows)
    })?;
    let mut outbox_rows = 0;
    let mut revision_keys = 0;
    for batch in candidates.chunks(BATCH) {
        let keys = serde_json::to_string(batch)?;
        let (rows, revisions) =
            store.dispatch_index_with_room(store.index_deadline_instant(), || {
                let keys = keys.clone();
                move |db| delete_batch(db, runtime, &keys)
            })?;
        outbox_rows += rows;
        revision_keys += revisions;
    }
    Ok((outbox_rows, revision_keys))
}

fn delete_batch(
    db: &mut Connection,
    runtime: RuntimeInstanceId,
    keys: &str,
) -> Result<(usize, usize), PersistenceError> {
    let tx = db.transaction()?;
    let still_current: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM runtime_instances
         WHERE runtime_instance_id=?1 AND process_kind='core' AND ended_at IS NULL)",
        [runtime.to_string()],
        |row| row.get(0),
    )?;
    // A replacement Core can register between planning and the writer job.
    if !still_current {
        return Ok((0, 0));
    }
    let active_guard = "SELECT value->>0, value->>1 FROM json_each(?1)
        WHERE NOT EXISTS(SELECT 1 FROM runtime_instances
                         WHERE runtime_instance_id=json_extract(value->>1, '$.runtime_instance_id')
                           AND ended_at IS NULL)";
    let rows = tx.execute(
        &format!("DELETE FROM projection_outbox WHERE (projection_kind,projection_key) IN ({active_guard})"),
        [keys],
    )?;
    let revisions = tx.execute(
        &format!("DELETE FROM projection_revisions WHERE (projection_kind,projection_key) IN ({active_guard})"),
        [keys],
    )?;
    tx.commit()?;
    Ok((rows, revisions))
}

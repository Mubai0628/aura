//! The process page consumes existing Shell observations; no new process owner.
use aura_domain_common::*;
use aura_persistence_core::StoreResult;
use aura_windows_user_contract::*;
use rusqlite::Connection;
pub fn running_shells(
    db: &Connection,
    session: SessionId,
    live: &[SecurityOperationId],
) -> StoreResult<Vec<ManagedProcessViewV1>> {
    if live.is_empty() {
        return Ok(Vec::new());
    }
    use rusqlite::{OptionalExtension, params};
    let session_text = session.to_string();
    let mut statement = db.prepare(
        "SELECT c.id, o.id, c.rowid FROM operations o \
         JOIN tool_calls c ON c.operation_id=o.id \
         WHERE o.id=?1 \
           AND json_extract(o.payload,'$.content.identity.session_id')=?2 \
           AND json_extract(o.payload,'$.content.action_kind') IN ('shell.cmd','shell.powershell')",
    )?;
    let mut seen = std::collections::HashSet::new();
    let mut ids = Vec::new();
    for operation in live {
        if !seen.insert(*operation) {
            continue;
        }
        if let Some(row) = statement
            .query_row(params![operation.to_string(), &session_text], |row| {
                Ok((row.get::<_, i64>(2)?, row.get::<_, String>(0)?, row.get::<_, String>(1)?))
            })
            .optional()?
        {
            ids.push(row);
        }
    }
    drop(statement);
    ids.sort_by_key(|(rowid, _, _)| *rowid);
    let mut result = Vec::new();
    for (_, id, _) in ids {
        let call = id.parse().map_err(|_| aura_persistence_core::PersistenceCoreError::Conflict)?;
        let view = super::shell::query(
            db,
            session,
            &ShellQueryInput {
                tool_call_id: call,
                stdout_offset: 0,
                stderr_offset: 0,
                max_bytes: 1,
            },
        )?;
        if view.background == Some(BackgroundState::Running)
            && let Some(started_at) = view.started_at
        {
            let mut command: String = view.original_input.script.chars().take(4096).collect();
            if command.len() < view.original_input.script.len() {
                command.push('…');
            }
            result.push(ManagedProcessViewV1 {
                kind: ManagedProcessKindV1::Shell,
                command,
                started_at,
                tool_call_id: call,
                terminal_id: None,
            });
        }
    }
    Ok(result)
}

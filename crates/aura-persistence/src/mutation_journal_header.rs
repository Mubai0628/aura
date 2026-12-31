use std::str::FromStr;

use aura_domain_common::{ErrorCode, MutationJournalId, RuntimeInstanceId, UtcTimestamp};
use rusqlite::{Connection, OptionalExtension, params};

use crate::{
    MutationJournalRecord, PersistenceError,
    mutation_journal::{
        from_sql_epoch, is_terminal_mutation_state, next_lease_epoch, release_mutation_lease,
        to_sql_epoch,
    },
};

#[derive(Clone, Debug, PartialEq)]
pub(crate) struct MutationJournalHeader {
    pub journal_id: MutationJournalId,
    pub journal_kind: String,
    pub idempotency_key: Option<String>,
    pub state: String,
    pub owner_runtime_instance_id: RuntimeInstanceId,
    pub lease_epoch: u64,
    pub error_code: Option<ErrorCode>,
    pub created_at: UtcTimestamp,
    pub updated_at: UtcTimestamp,
}

impl MutationJournalHeader {
    pub(crate) fn into_record(self, payload: serde_json::Value) -> MutationJournalRecord {
        MutationJournalRecord {
            journal_id: self.journal_id,
            journal_kind: self.journal_kind,
            idempotency_key: self.idempotency_key,
            state: self.state,
            payload,
            owner_runtime_instance_id: self.owner_runtime_instance_id,
            lease_epoch: self.lease_epoch,
            error_code: self.error_code,
            created_at: self.created_at,
            updated_at: self.updated_at,
        }
    }
}

pub(crate) fn assert_current_mutation_lease_header(
    connection: &Connection,
    header: &MutationJournalHeader,
    runtime_instance_id: RuntimeInstanceId,
) -> Result<(), PersistenceError> {
    assert_lease_fields(
        connection,
        header.journal_id,
        header.owner_runtime_instance_id,
        header.lease_epoch,
        runtime_instance_id,
    )
}

pub(crate) fn assert_lease_fields(
    connection: &Connection,
    journal_id: MutationJournalId,
    owner_runtime_instance_id: RuntimeInstanceId,
    lease_epoch: u64,
    runtime_instance_id: RuntimeInstanceId,
) -> Result<(), PersistenceError> {
    let lease = connection
        .query_row(
            "SELECT runtime_instance_id, lease_epoch
             FROM mutation_leases WHERE journal_id=?1",
            [journal_id.to_string()],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, i64>(1)?)),
        )
        .optional()?;
    let Some((leased_runtime, leased_epoch)) = lease else {
        return Err(PersistenceError::MutationLeaseConflict);
    };
    if owner_runtime_instance_id != runtime_instance_id
        || leased_runtime != runtime_instance_id.to_string()
        || from_sql_epoch(leased_epoch)? != lease_epoch
    {
        return Err(PersistenceError::MutationLeaseConflict);
    }
    Ok(())
}

pub(crate) fn adopt_lease_in_tx(
    transaction: &Connection,
    journal_id: MutationJournalId,
    expected_journal_kind: &'static str,
    resource_kind: &'static str,
    resource_id: &str,
    runtime_instance_id: RuntimeInstanceId,
) -> Result<MutationJournalHeader, PersistenceError> {
    let mut header = load_mutation_journal_header(transaction, journal_id)?
        .ok_or(PersistenceError::MutationJournalNotFound)?;
    if header.journal_kind != expected_journal_kind {
        return Err(PersistenceError::MutationJournalKindConflict);
    }
    let existing = transaction
        .query_row(
            "SELECT journal_id, runtime_instance_id, lease_epoch
             FROM mutation_leases
             WHERE resource_kind=?1 AND resource_id=?2",
            params![resource_kind, resource_id],
            |row| Ok((row.get::<_, String>(0)?, row.get::<_, String>(1)?, row.get::<_, i64>(2)?)),
        )
        .optional()?;
    if let Some((leased_journal, leased_runtime, leased_epoch)) = existing {
        if leased_journal == journal_id.to_string()
            && leased_runtime == runtime_instance_id.to_string()
            && from_sql_epoch(leased_epoch)? == header.lease_epoch
        {
            return Ok(header);
        }
        return Err(PersistenceError::MutationLeaseConflict);
    }

    let lease_epoch = next_lease_epoch(transaction)?;
    let now = UtcTimestamp::now();
    let changed = transaction.execute(
        "UPDATE mutation_journals
         SET owner_runtime_instance_id=?1, lease_epoch=?2, updated_at=?3
         WHERE journal_id=?4 AND journal_kind=?5 AND state NOT IN (
            'completed', 'aborted', 'reconciliation_required'
         )",
        params![
            runtime_instance_id.to_string(),
            to_sql_epoch(lease_epoch)?,
            now.to_string(),
            journal_id.to_string(),
            expected_journal_kind,
        ],
    )?;
    if changed != 1 {
        return Err(PersistenceError::MutationJournalStateConflict);
    }
    transaction.execute(
        "INSERT INTO mutation_leases(
            resource_kind, resource_id, journal_id, runtime_instance_id,
            lease_epoch, acquired_at, heartbeat_at
         ) VALUES (?1, ?2, ?3, ?4, ?5, ?6, ?6)",
        params![
            resource_kind,
            resource_id,
            journal_id.to_string(),
            runtime_instance_id.to_string(),
            to_sql_epoch(lease_epoch)?,
            now.to_string(),
        ],
    )?;
    header.owner_runtime_instance_id = runtime_instance_id;
    header.lease_epoch = lease_epoch;
    header.updated_at = now;
    Ok(header)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn transition_in_tx(
    transaction: &Connection,
    journal_id: MutationJournalId,
    expected_journal_kind: &str,
    expected_state: &str,
    next_state: &str,
    error_code: Option<ErrorCode>,
    compacted_payload_json: Option<&str>,
    runtime_instance_id: RuntimeInstanceId,
) -> Result<MutationJournalHeader, PersistenceError> {
    let mut header = load_mutation_journal_header(transaction, journal_id)?
        .ok_or(PersistenceError::MutationJournalNotFound)?;
    assert_current_mutation_lease_header(transaction, &header, runtime_instance_id)?;
    let now = UtcTimestamp::now();
    let changed = execute_state_update(
        transaction,
        journal_id,
        expected_journal_kind,
        expected_state,
        next_state,
        error_code.as_ref().map(ToString::to_string).as_deref(),
        compacted_payload_json,
        now,
        runtime_instance_id,
        header.lease_epoch,
    )?;
    if changed != 1 {
        return Err(PersistenceError::MutationJournalStateConflict);
    }
    if is_terminal_mutation_state(next_state) {
        release_mutation_lease(transaction, journal_id, runtime_instance_id)?;
    }
    header.state = next_state.to_owned();
    header.error_code = error_code;
    header.updated_at = now;
    Ok(header)
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn execute_state_update(
    transaction: &Connection,
    journal_id: MutationJournalId,
    expected_journal_kind: &str,
    expected_state: &str,
    next_state: &str,
    error_code: Option<&str>,
    compacted_payload_json: Option<&str>,
    now: UtcTimestamp,
    runtime_instance_id: RuntimeInstanceId,
    lease_epoch: u64,
) -> Result<usize, PersistenceError> {
    let changed = if let Some(payload_json) = compacted_payload_json {
        transaction.execute(
            "UPDATE mutation_journals
             SET state=?1, error_code=?2, payload_json=?3, updated_at=?4
             WHERE journal_id=?5 AND journal_kind=?6 AND state=?7
               AND owner_runtime_instance_id=?8 AND lease_epoch=?9",
            params![
                next_state,
                error_code,
                payload_json,
                now.to_string(),
                journal_id.to_string(),
                expected_journal_kind,
                expected_state,
                runtime_instance_id.to_string(),
                to_sql_epoch(lease_epoch)?,
            ],
        )?
    } else {
        transaction.execute(
            "UPDATE mutation_journals
             SET state=?1, error_code=?2, updated_at=?3
             WHERE journal_id=?4 AND journal_kind=?5 AND state=?6
               AND owner_runtime_instance_id=?7 AND lease_epoch=?8",
            params![
                next_state,
                error_code,
                now.to_string(),
                journal_id.to_string(),
                expected_journal_kind,
                expected_state,
                runtime_instance_id.to_string(),
                to_sql_epoch(lease_epoch)?,
            ],
        )?
    };
    Ok(changed)
}

pub(crate) fn load_mutation_journal_header(
    connection: &Connection,
    journal_id: MutationJournalId,
) -> Result<Option<MutationJournalHeader>, PersistenceError> {
    let raw = connection
        .query_row(
            "SELECT journal_id, journal_kind, idempotency_key, state,
                    owner_runtime_instance_id, lease_epoch, error_code,
                    created_at, updated_at
             FROM mutation_journals WHERE journal_id=?1",
            [journal_id.to_string()],
            |row| {
                Ok((
                    row.get::<_, String>(0)?,
                    row.get::<_, String>(1)?,
                    row.get::<_, Option<String>>(2)?,
                    row.get::<_, String>(3)?,
                    row.get::<_, String>(4)?,
                    row.get::<_, i64>(5)?,
                    row.get::<_, Option<String>>(6)?,
                    row.get::<_, String>(7)?,
                    row.get::<_, String>(8)?,
                ))
            },
        )
        .optional()?;
    raw.map(|(jid, kind, idem, state, owner, epoch, err, created, updated)| {
        parse_journal_header(jid, kind, idem, state, owner, epoch, err, created, updated)
    })
    .transpose()
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn parse_journal_header(
    journal_id: String,
    journal_kind: String,
    idempotency_key: Option<String>,
    state: String,
    owner_runtime_instance_id: String,
    lease_epoch: i64,
    error_code: Option<String>,
    created_at: String,
    updated_at: String,
) -> Result<MutationJournalHeader, PersistenceError> {
    Ok(MutationJournalHeader {
        journal_id: MutationJournalId::from_str(&journal_id)?,
        journal_kind,
        idempotency_key,
        state,
        owner_runtime_instance_id: RuntimeInstanceId::from_str(&owner_runtime_instance_id)?,
        lease_epoch: from_sql_epoch(lease_epoch)?,
        error_code: error_code
            .map(|value| {
                ErrorCode::from_str(&value).map_err(|_| {
                    PersistenceError::InvalidRequest(
                        "persisted mutation journal error code is invalid".to_owned(),
                    )
                })
            })
            .transpose()?,
        created_at: UtcTimestamp::from_str(&created_at).map_err(|_| {
            PersistenceError::InvalidRequest(
                "persisted mutation journal created_at is invalid".to_owned(),
            )
        })?,
        updated_at: UtcTimestamp::from_str(&updated_at).map_err(|_| {
            PersistenceError::InvalidRequest(
                "persisted mutation journal updated_at is invalid".to_owned(),
            )
        })?,
    })
}

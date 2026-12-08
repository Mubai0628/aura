//! Splice only the embedded evidence. An inline attempt's surrounding JSON keeps its own bytes.
use aura_domain_common::TransportAttemptId;
use aura_model_domain::TransportAttemptRecord;
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, record};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::Deserialize;
use serde_json::value::RawValue;

use super::{Frame, frame_for_attempt, marker, read_frame, reference};

#[derive(Deserialize)]
struct EvidenceField<'a> {
    #[serde(borrow)]
    request_evidence: &'a RawValue,
}

pub(crate) struct Slot<'a> {
    before: &'a str,
    pub raw: &'a str,
    after: &'a str,
}

impl<'a> Slot<'a> {
    pub(crate) fn find(json: &'a str) -> StoreResult<Self> {
        let field: EvidenceField<'a> = serde_json::from_str(json)?;
        let raw = field.request_evidence.get();
        let start = (raw.as_ptr() as usize)
            .checked_sub(json.as_ptr() as usize)
            .ok_or(Error::Invalid("model attempt evidence span"))?;
        let end = start + raw.len();
        Ok(Self {
            before: json.get(..start).ok_or(Error::Invalid("model attempt evidence span"))?,
            raw,
            after: json.get(end..).ok_or(Error::Invalid("model attempt evidence span"))?,
        })
    }

    pub(crate) fn replace(&self, value: &str) -> String {
        let mut json = String::with_capacity(self.before.len() + value.len() + self.after.len());
        json.push_str(self.before);
        json.push_str(value);
        json.push_str(self.after);
        json
    }
}

pub(crate) fn link(tx: &Transaction<'_>, attempt: &str, frame: i64) -> StoreResult<()> {
    tx.execute(
        "INSERT INTO model_attempt_evidence(attempt_id,evidence_id) VALUES(?1,?2)",
        params![attempt, frame],
    )?;
    Ok(())
}

pub(crate) fn read(db: &Connection, id: TransportAttemptId) -> StoreResult<Option<AttemptRead>> {
    let row: Option<(String, String)> = db
        .query_row(
            "SELECT snapshot_id,payload FROM transport_attempts WHERE id=?1",
            [id.to_string()],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?;
    let Some((snapshot, stored)) = row else { return Ok(None) };
    let slot = Slot::find(&stored)?;
    let frame = reference(slot.raw)?;
    let raw_evidence = if let Some(frame) = frame {
        let actual: Option<i64> = db
            .query_row(
                "SELECT evidence_id FROM model_attempt_evidence WHERE attempt_id=?1",
                [id.to_string()],
                |row| row.get(0),
            )
            .optional()?;
        if actual != Some(frame) {
            return Err(Error::Invalid("missing or mismatched model attempt evidence reference"));
        }
        read_frame(db, frame)?
    } else {
        slot.raw.to_owned()
    };
    let logical = slot.replace(&raw_evidence);
    let value: TransportAttemptRecord = record::decode(&logical)?;
    if value.id != id {
        return Err(Error::Conflict);
    }
    Ok(Some(AttemptRead { snapshot, stored, raw_evidence, frame, value }))
}

pub(crate) struct AttemptRead {
    pub snapshot: String,
    pub stored: String,
    pub raw_evidence: String,
    pub frame: Option<i64>,
    pub value: TransportAttemptRecord,
}

pub(crate) fn insert(
    tx: &Transaction<'_>,
    snapshot: &str,
    attempt: &TransportAttemptRecord,
) -> StoreResult<()> {
    let json = record::encode(attempt)?;
    let slot = Slot::find(&json)?;
    let frame = frame_for_attempt(tx, snapshot, slot.raw, || Frame::prepare(slot.raw))?;
    let id = attempt.id.to_string();
    tx.execute(
        "INSERT INTO transport_attempts VALUES(?1,?2,?3,1,?4)",
        params![id, snapshot, record::encode(&attempt.state)?, slot.replace(&marker(frame)?)],
    )?;
    link(tx, &id, frame)
}

pub(crate) fn update(
    tx: &Transaction<'_>,
    old: &AttemptRead,
    value: &TransportAttemptRecord,
) -> StoreResult<()> {
    if old.value.id != value.id || old.value.request_evidence != value.request_evidence {
        return Err(Error::Conflict);
    }
    let id = value.id.to_string();
    let frame = match old.frame {
        Some(frame) => frame,
        None => frame_for_attempt(tx, &old.snapshot, &old.raw_evidence, || {
            Frame::prepare(&old.raw_evidence)
        })?,
    };
    let next = record::encode(value)?;
    let json = Slot::find(&next)?.replace(&marker(frame)?);
    record::changed(tx.execute(
        "UPDATE transport_attempts SET state=?2,revision=revision+1,payload=?3
         WHERE id=?1 AND snapshot_id=?4 AND payload=?5",
        params![id, record::encode(&value.state)?, json, old.snapshot, old.stored],
    )?)?;
    if old.frame.is_none() {
        link(tx, &id, frame)?;
    }
    Ok(())
}

//! A request's event and its byte-identical attempts can share one verified frame.
use aura_domain_common::{ContentHash, EventId, ModelExecutionSnapshotId, UtcTimestamp};
use aura_persistence_core::{
    PersistenceCoreError as Error, StoreResult, event, record, storage_frame,
};
use rusqlite::{Connection, OptionalExtension, Transaction, params};
use serde::{Deserialize, Serialize};

pub(crate) mod transport;

pub(crate) const EVENT_KIND: &str = "model.request_evidence";

#[derive(Deserialize, Serialize)]
#[serde(deny_unknown_fields)]
struct Marker {
    aura_model_evidence: i64,
}

pub(crate) fn marker(id: i64) -> StoreResult<String> {
    Ok(serde_json::to_string(&Marker { aura_model_evidence: id })?)
}

pub(crate) fn reference(raw: &str) -> StoreResult<Option<i64>> {
    if !raw.trim_start().starts_with("{\"aura_model_evidence\"") {
        return Ok(None);
    }
    let marker: Marker = serde_json::from_str(raw)?;
    if marker.aura_model_evidence <= 0 {
        return Err(Error::Invalid("invalid model evidence reference"));
    }
    Ok(Some(marker.aura_model_evidence))
}

pub(crate) struct Frame {
    length: usize,
    hash: String,
    compressed: Vec<u8>,
}

impl Frame {
    pub(crate) fn prepare(raw: &str) -> StoreResult<Self> {
        let bytes = raw.as_bytes();
        Ok(Self {
            length: bytes.len(),
            hash: ContentHash::sha256(bytes).hex,
            compressed: storage_frame::encode(bytes)?,
        })
    }

    pub(crate) fn store(self, tx: &Transaction<'_>) -> StoreResult<i64> {
        let id = tx.query_row(
            "INSERT INTO model_evidence_frames(codec,raw_length,raw_sha256,frame)
             VALUES(?1,?2,?3,?4) RETURNING id",
            params![storage_frame::ZSTD_V1, self.length as i64, self.hash, self.compressed],
            |row| row.get(0),
        )?;
        Ok(id)
    }
}

pub(crate) fn read_frame(db: &Connection, id: i64) -> StoreResult<String> {
    let (codec, length, hash, bytes): (i64, i64, String, Vec<u8>) = db
        .query_row(
            "SELECT codec,raw_length,raw_sha256,frame FROM model_evidence_frames WHERE id=?1",
            [id],
            |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?, row.get(3)?)),
        )
        .optional()?
        .ok_or(Error::Invalid("missing model evidence frame"))?;
    let length =
        usize::try_from(length).map_err(|_| Error::Invalid("invalid model evidence length"))?;
    let decoded = storage_frame::decode(codec, &bytes, length)?;
    if ContentHash::sha256(&decoded).hex != hash {
        return Err(Error::Invalid("model evidence hash mismatch"));
    }
    String::from_utf8(decoded).map_err(|_| Error::Invalid("model evidence is not UTF-8"))
}

pub(crate) fn event_reference(db: &Connection, event_id: &str) -> StoreResult<Option<(i64, bool)>> {
    Ok(db
        .query_row(
            "SELECT evidence_id,packed FROM model_event_evidence WHERE event_id=?1",
            [event_id],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub(crate) fn link_event(
    tx: &Transaction<'_>,
    event_id: &str,
    frame: i64,
    packed: bool,
) -> StoreResult<()> {
    record::changed(tx.execute(
        "INSERT INTO model_event_evidence(event_id,evidence_id,packed) VALUES(?1,?2,?3)
         ON CONFLICT(event_id) DO UPDATE SET packed=excluded.packed
         WHERE evidence_id=excluded.evidence_id",
        params![event_id, frame, packed],
    )?)
}

pub(crate) fn event_payload(
    db: &Connection,
    event_id: &str,
    stored: String,
) -> StoreResult<String> {
    if let Some(expected) = reference(&stored)? {
        if event_reference(db, event_id)? != Some((expected, true)) {
            return Err(Error::Invalid("missing or mismatched model event evidence reference"));
        }
        read_frame(db, expected)
    } else {
        Ok(stored)
    }
}

fn latest_event(db: &Connection, snapshot: &str) -> StoreResult<Option<(String, String)>> {
    Ok(db
        .query_row(
            "SELECT event_id,payload FROM events WHERE owner=?1 AND kind=?2 AND version=1
             ORDER BY sequence DESC LIMIT 1",
            params![snapshot, EVENT_KIND],
            |row| Ok((row.get(0)?, row.get(1)?)),
        )
        .optional()?)
}

pub(super) fn read_request(
    db: &Connection,
    snapshot: ModelExecutionSnapshotId,
) -> StoreResult<Option<String>> {
    latest_event(db, &snapshot.to_string())?
        .map(|(id, raw)| event_payload(db, &id, raw))
        .transpose()
}

pub(super) fn append_request(
    tx: &Transaction<'_>,
    snapshot: ModelExecutionSnapshotId,
    raw: &str,
    at: UtcTimestamp,
) -> StoreResult<()> {
    let id = EventId::new();
    let frame = Frame::prepare(raw)?.store(tx)?;
    event::append(
        tx,
        &event::EventDraft {
            id,
            owner: &snapshot.to_string(),
            kind: EVENT_KIND,
            version: 1,
            payload: &serde_json::to_value(Marker { aura_model_evidence: frame })?,
            at,
        },
        "model",
    )?;
    link_event(tx, &id.to_string(), frame, true)
}

pub(crate) fn frame_for_attempt(
    tx: &Transaction<'_>,
    snapshot: &str,
    raw: &str,
    prepare: impl FnOnce() -> StoreResult<Frame>,
) -> StoreResult<i64> {
    if let Some((id, stored)) = latest_event(tx, snapshot)? {
        let frame = event_reference(tx, &id)?;
        let has_marker = reference(&stored)?.is_some();
        if event_payload(tx, &id, stored)? == raw {
            if let Some((frame, packed)) = frame {
                if packed != has_marker || (!packed && read_frame(tx, frame)? != raw) {
                    return Err(Error::Invalid("mismatched inline model event evidence reference"));
                }
                return Ok(frame);
            }
            // The event stays byte-for-byte inline until the background job converts it.
            let frame = prepare()?.store(tx)?;
            link_event(tx, &id, frame, false)?;
            return Ok(frame);
        }
    }
    prepare()?.store(tx)
}

pub(crate) fn collect_frames(tx: &Transaction<'_>, ids: &[i64]) -> StoreResult<()> {
    tx.execute(
        "DELETE FROM model_evidence_frames WHERE id IN (SELECT value FROM json_each(?1))
         AND NOT EXISTS(SELECT 1 FROM model_event_evidence WHERE evidence_id=model_evidence_frames.id)
         AND NOT EXISTS(SELECT 1 FROM model_attempt_evidence WHERE evidence_id=model_evidence_frames.id)",
        [serde_json::to_string(ids)?],
    )?;
    Ok(())
}

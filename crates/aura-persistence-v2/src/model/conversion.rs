//! Resumable representation changes, prepared off the live writer and committed in small batches.
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, artifact, record};
use rusqlite::{Connection, OptionalExtension, Transaction, params};

use super::{evidence, manifest};
use crate::{V2Store, session_purge::guards};

const MAX_ROWS: usize = 48;
const MAX_BYTES: usize = 4 * 1024 * 1024;
const TERMINAL: &str = r#"state IN ('"completed"','"failed"','"cancelled"')"#;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
enum Phase {
    Events,
    Attempts,
    Manifests,
    Done,
}

impl Phase {
    fn from_sql(state: i64) -> StoreResult<Self> {
        Ok(match state {
            0 => Self::Events,
            1 => Self::Attempts,
            2 => Self::Manifests,
            3 => Self::Done,
            _ => return Err(Error::Invalid("unknown model storage conversion phase")),
        })
    }
    fn next(self) -> Self {
        match self {
            Self::Events => Self::Attempts,
            Self::Attempts => Self::Manifests,
            Self::Manifests | Self::Done => Self::Done,
        }
    }
}

#[derive(Debug, PartialEq, Eq)]
struct Cursor {
    phase: Phase,
    key: String,
}

impl Cursor {
    fn read(db: &Connection) -> StoreResult<Self> {
        let saved: Option<(i64, String)> = db
            .query_row(
                "SELECT phase,last_key FROM model_payload_conversion WHERE id=1",
                [],
                |row| Ok((row.get(0)?, row.get(1)?)),
            )
            .optional()?;
        let (state, key) = saved.unwrap_or_default();
        Ok(Self { phase: Phase::from_sql(state)?, key })
    }
}

/// One bounded portion of the old store. The input cursor and each affected row
/// are checked again under the writer before publishing prepared frames.
pub struct Batch {
    from: Cursor,
    to: Cursor,
    items: Vec<Item>,
    retained_inline: usize,
}

#[derive(Debug, Default)]
pub struct Applied {
    pub converted: usize,
    pub retained_inline: usize,
    pub already_changed: usize,
    pub done: bool,
}

impl Batch {
    pub fn prepare(db: &Connection) -> StoreResult<Option<Self>> {
        let from = Cursor::read(db)?;
        if from.phase == Phase::Done {
            return Ok(None);
        }
        let keys = candidates(db, &from)?;
        let mut key = from.key.clone();
        let mut bytes = 0;
        let mut items = Vec::new();
        let mut retained_inline = 0;
        for candidate in &keys {
            if bytes > 0 && bytes + candidate.length > MAX_BYTES {
                break;
            }
            key.clone_from(&candidate.cursor);
            match load_item(db, from.phase, candidate) {
                Ok(Some(item)) => items.push(item),
                Ok(None) => {}
                Err(Error::Invalid(_) | Error::Json(_)) => retained_inline += 1,
                Err(error) => return Err(error),
            }
            bytes += candidate.length;
        }
        let exhausted = keys.last().is_none_or(|item| item.cursor == key) && keys.len() < MAX_ROWS;
        let to = if exhausted {
            Cursor { phase: from.phase.next(), key: String::new() }
        } else {
            Cursor { phase: from.phase, key }
        };
        Ok(Some(Self { from, to, items, retained_inline }))
    }

    pub fn apply(self, store: &mut V2Store) -> StoreResult<Applied> {
        store.database.unit_of_work(|tx| self.commit(tx))
    }

    fn commit(self, tx: &Transaction<'_>) -> StoreResult<Applied> {
        if Cursor::read(tx)? != self.from {
            return Err(Error::Conflict);
        }
        let lifted = (self.from.phase == Phase::Events && !self.items.is_empty())
            .then(|| guards::lift(tx, guards::EVENT_UPDATE))
            .transpose()?;
        let mut result = Applied { retained_inline: self.retained_inline, ..Default::default() };
        for item in self.items {
            match item.apply(tx)? {
                Outcome::Packed => result.converted += 1,
                Outcome::Changed => result.already_changed += 1,
                Outcome::VerifyFailed => result.retained_inline += 1,
            }
        }
        if let Some(lifted) = lifted {
            guards::restore(tx, lifted)?;
        }
        tx.execute(
            "INSERT INTO model_payload_conversion(id,phase,last_key) VALUES(1,?1,?2)
             ON CONFLICT(id) DO UPDATE SET phase=excluded.phase,last_key=excluded.last_key",
            params![self.to.phase as i64, self.to.key],
        )?;
        result.done = self.to.phase == Phase::Done;
        Ok(result)
    }
}

struct Candidate {
    id: String,
    cursor: String,
    length: usize,
}

fn candidates(db: &Connection, cursor: &Cursor) -> StoreResult<Vec<Candidate>> {
    let sql = match cursor.phase {
        Phase::Events => {
            "SELECT e.event_id,CAST(e.sequence AS TEXT),octet_length(e.payload)
            FROM events e WHERE e.sequence>CAST(?1 AS INTEGER) AND e.kind='model.request_evidence'
            AND e.version=1 AND NOT EXISTS(SELECT 1 FROM model_event_evidence l
                 WHERE l.event_id=e.event_id AND l.packed=1)
            ORDER BY e.sequence LIMIT ?2"
        }
        Phase::Attempts => {
            "SELECT t.id,t.id,octet_length(t.payload)
            FROM transport_attempts t
            WHERE t.id>?1 AND state IN ('\"completed\"','\"failed\"','\"cancelled\"')
            AND NOT EXISTS(SELECT 1 FROM model_attempt_evidence l WHERE l.attempt_id=t.id)
            ORDER BY t.id LIMIT ?2"
        }
        Phase::Manifests => {
            "SELECT o.hash,o.hash,o.byte_length FROM artifact_objects o
            WHERE o.hash>?1
            AND EXISTS(SELECT 1 FROM artifacts a WHERE a.object_hash=o.hash AND a.media_type=?3)
            AND NOT EXISTS(SELECT 1 FROM model_packed_manifests p WHERE p.object_hash=o.hash)
            ORDER BY o.hash LIMIT ?2"
        }
        Phase::Done => return Ok(Vec::new()),
    };
    let mut query = db.prepare(sql)?;
    let decode = |row: &rusqlite::Row<'_>| -> rusqlite::Result<Candidate> {
        let length: i64 = row.get(2)?;
        let length = usize::try_from(length)
            .map_err(|_| rusqlite::Error::IntegralValueOutOfRange(2, length))?;
        Ok(Candidate { id: row.get(0)?, cursor: row.get(1)?, length })
    };
    let rows = if cursor.phase == Phase::Manifests {
        query.query_map(params![cursor.key, MAX_ROWS as i64, manifest::MEDIA], decode)?
    } else {
        query.query_map(params![cursor.key, MAX_ROWS as i64], decode)?
    };
    Ok(rows.collect::<Result<_, _>>()?)
}

enum Item {
    Event { id: String, raw: String, frame: evidence::Frame },
    Attempt { id: String, snapshot: String, revision: i64, raw: String, frame: evidence::Frame },
    Manifest { hash: String, raw: Vec<u8>, packed: Vec<u8> },
}

fn load_item(db: &Connection, phase: Phase, item: &Candidate) -> StoreResult<Option<Item>> {
    if item.length > aura_persistence_core::storage_frame::MAX_DECODED_BYTES {
        return Err(Error::Invalid("model storage record exceeds the conversion budget"));
    }
    match phase {
        Phase::Events => {
            let raw: Option<String> = db
                .query_row("SELECT payload FROM events WHERE event_id=?1", [&item.id], |row| {
                    row.get(0)
                })
                .optional()?;
            let Some(raw) = raw else { return Ok(None) };
            if evidence::reference(&raw)?.is_some() {
                // Another job may have converted it since the bounded key read.
                evidence::event_payload(db, &item.id, raw)?;
                return Ok(None);
            }
            let frame = evidence::Frame::prepare(&raw)?;
            Ok(Some(Item::Event { id: item.id.clone(), raw, frame }))
        }
        Phase::Attempts => {
            let row: Option<(String, i64, String)> = db.query_row(
                &format!("SELECT snapshot_id,revision,payload FROM transport_attempts WHERE id=?1 AND {TERMINAL}"),
                [&item.id],
                |row| Ok((row.get(0)?, row.get(1)?, row.get(2)?)),
            ).optional()?;
            let Some((snapshot, revision, raw)) = row else { return Ok(None) };
            let slot = evidence::transport::Slot::find(&raw)?;
            if evidence::reference(slot.raw)?.is_some() {
                return Ok(None);
            }
            if slot.replace(slot.raw) != raw {
                return Err(Error::Invalid("model attempt round trip changed the original bytes"));
            }
            let frame = evidence::Frame::prepare(slot.raw)?;
            Ok(Some(Item::Attempt { id: item.id.clone(), snapshot, revision, raw, frame }))
        }
        Phase::Manifests => {
            let raw: Option<Vec<u8>> = db
                .query_row(
                    "SELECT bytes FROM artifact_objects WHERE hash=?1
                 AND NOT EXISTS(SELECT 1 FROM model_packed_manifests WHERE object_hash=?1)",
                    [&item.id],
                    |row| row.get(0),
                )
                .optional()?;
            let Some(raw) = raw else { return Ok(None) };
            if blake3::hash(&raw).to_hex().as_str() != item.id {
                return Err(Error::Invalid("manifest original hash mismatch"));
            }
            Ok(artifact::packed_object(&raw)?.map(|packed| Item::Manifest {
                hash: item.id.clone(),
                raw,
                packed,
            }))
        }
        Phase::Done => Ok(None),
    }
}

enum Outcome {
    Packed,
    Changed,
    VerifyFailed,
}

impl Item {
    fn apply(self, tx: &Transaction<'_>) -> StoreResult<Outcome> {
        match self {
            Self::Event { id, raw, frame } => apply_event(tx, &id, &raw, frame),
            Self::Attempt { id, snapshot, revision, raw, frame } => {
                apply_attempt(tx, &id, &snapshot, revision, &raw, frame)
            }
            Self::Manifest { hash, raw, packed } => {
                let changed = tx.execute(
                    "UPDATE artifact_objects SET bytes=?2,byte_length=?3 WHERE hash=?1 AND bytes=?4
                     AND EXISTS(SELECT 1 FROM artifacts a WHERE a.object_hash=?1 AND a.media_type=?5)",
                    params![hash, packed, packed.len() as i64, raw, manifest::MEDIA],
                )?;
                if changed == 0 {
                    return Ok(Outcome::Changed);
                }
                manifest::mark_packed(tx, &hash, raw.len())?;
                Ok(Outcome::Packed)
            }
        }
    }
}

fn apply_event(
    tx: &Transaction<'_>,
    id: &str,
    raw: &str,
    prepared: evidence::Frame,
) -> StoreResult<Outcome> {
    let same: bool = tx.query_row(
        "SELECT EXISTS(SELECT 1 FROM events WHERE event_id=?1 AND payload=?2
         AND kind='model.request_evidence' AND version=1)",
        params![id, raw],
        |row| row.get(0),
    )?;
    if !same {
        return Ok(Outcome::Changed);
    }
    let frame = if let Some((id, false)) = evidence::event_reference(tx, id)? {
        if !evidence::read_frame(tx, id).is_ok_and(|value| value == raw) {
            return Ok(Outcome::VerifyFailed);
        }
        id
    } else {
        prepared.store(tx)?
    };
    record::changed(tx.execute(
        "UPDATE events SET payload=?2 WHERE event_id=?1 AND payload=?3",
        params![id, evidence::marker(frame)?, raw],
    )?)?;
    evidence::link_event(tx, id, frame, true)?;
    Ok(Outcome::Packed)
}

fn apply_attempt(
    tx: &Transaction<'_>,
    id: &str,
    snapshot: &str,
    revision: i64,
    raw: &str,
    prepared: evidence::Frame,
) -> StoreResult<Outcome> {
    let same: bool = tx.query_row(
        &format!(
            "SELECT EXISTS(SELECT 1 FROM transport_attempts
          WHERE id=?1 AND snapshot_id=?2 AND revision=?3 AND payload=?4 AND {TERMINAL})"
        ),
        params![id, snapshot, revision, raw],
        |row| row.get(0),
    )?;
    if !same {
        return Ok(Outcome::Changed);
    }
    let slot = evidence::transport::Slot::find(raw)?;
    let frame = evidence::frame_for_attempt(tx, snapshot, slot.raw, || Ok(prepared))?;
    record::changed(tx.execute(
        "UPDATE transport_attempts SET payload=?2 WHERE id=?1 AND payload=?3",
        params![id, slot.replace(&evidence::marker(frame)?), raw],
    )?)?;
    evidence::transport::link(tx, id, frame)?;
    Ok(Outcome::Packed)
}

//! Sealed metadata and independent copies of content are committed atomically.
use super::*;
use crate::{codec, objects::Objects};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;

#[derive(Serialize, Deserialize)]
#[serde(deny_unknown_fields)]
struct Packed {
    record: Record,
    keys: Vec<[Option<String>; 2]>,
}

fn owner(ledger: &Ledger, id: EventId, turn: TurnTaskId) -> String {
    format!("aura-checkpoint-v2/{}/{}/receipt/{turn}/{id}", ledger.workspace, ledger.session)
}

fn take(item: &mut Option<Snapshot>) -> Option<String> {
    item.as_mut().and_then(|s| s.text.take())
}

impl Packed {
    fn split(record: &Record, objects: &mut Objects<'_>) -> Result<Self> {
        let mut keys = Vec::with_capacity(record.changes.len());
        let mut copy = Record {
            turn: record.turn,
            operation: record.operation,
            scope: record.scope.clone(),
            changes: record.changes.clone(),
            completed: record.completed,
        };
        for item in &mut copy.changes {
            let before = take(&mut item.before);
            let original = before.as_deref().map(|s| objects.put(s, None)).transpose()?;
            let after = take(&mut item.after);
            let current = after
                .as_deref()
                .map(|s| objects.put(s, original.as_deref().zip(before.as_deref())))
                .transpose()?;
            keys.push([original, current]);
        }
        Ok(Self { record: copy, keys })
    }

    fn expand(mut self, objects: &mut Objects<'_>) -> Result<Record> {
        ensure!(self.record.changes.len() == self.keys.len(), "checkpoint.missing_version");
        let mut bytes = 0;
        for (item, [first, last]) in self.record.changes.iter_mut().zip(self.keys) {
            for (image, key) in [(&mut item.before, first), (&mut item.after, last)] {
                let Some(snapshot) = image else {
                    ensure!(key.is_none(), "checkpoint.unexpected_image");
                    continue;
                };
                ensure!(
                    snapshot.text.is_none() && key.is_some() == snapshot.id.is_some(),
                    "checkpoint.wrong_version"
                );
                if let Some(key) = key {
                    let text = objects.read(&key)?;
                    bytes += text.len();
                    ensure!(bytes <= codec::MAX_SEALED, "checkpoint.large_record");
                    snapshot.text = Some(text);
                }
            }
        }
        Ok(self.record)
    }
}

fn references(db: &Connection, ledger: &Ledger, id: EventId) -> Result<BTreeSet<String>> {
    let mut stmt = db.prepare("SELECT key FROM members WHERE receipt=? AND session=?")?;
    let rows = stmt.query_map(params![id.to_string(), ledger.session.to_string()], |r| {
        r.get::<_, String>(0)
    })?;
    Ok(rows.collect::<rusqlite::Result<_>>()?)
}

pub(super) fn read(
    db: &Connection,
    salt: &[u8; 32],
    ledger: &Ledger,
    id: EventId,
    turn: TurnTaskId,
) -> Result<Record> {
    let bytes: Vec<u8> = db.query_row(
        "SELECT envelope FROM receipts WHERE id=? AND session=? AND workspace=?
            AND turn=? AND length(envelope)<=?",
        params![
            id.to_string(),
            ledger.session.to_string(),
            ledger.workspace.to_string(),
            turn.to_string(),
            codec::MAX_SEALED as i64
        ],
        |r| r.get(0),
    )?;
    let row: Packed = codec::unpack(&bytes, &owner(ledger, id, turn))?;
    ensure!(row.record.turn == turn, "checkpoint.wrong_turn");
    let mut objects = Objects::new(db, salt, ledger);
    let record = row.expand(&mut objects)?;
    ensure!(objects.keys == references(db, ledger, id)?, "checkpoint.missing_reference");
    Ok(record)
}

pub(super) fn put(
    db: &Connection,
    salt: &[u8; 32],
    ledger: &Ledger,
    id: EventId,
    record: &Record,
    reservation: Option<u64>,
) -> Result<()> {
    let session = ledger.session.to_string();
    let mut objects = Objects::new(db, salt, ledger);
    let packed = Packed::split(record, &mut objects)?;
    let bytes = codec::pack(&packed, &owner(ledger, id, record.turn))?;
    let turn = record.turn.to_string();
    let workspace = ledger.workspace.to_string();
    let unsettled = !record.settled();
    if let Some(amount) = reservation {
        ensure!(!record.completed, "checkpoint.not_prepared");
        db.execute(
            "INSERT INTO receipts(id,session,workspace,turn,created,reserved,unsettled,publisher,publisher_start,envelope)
            VALUES(?,?,?,?,?,?,?,?,?,?)",
            params![
                id.to_string(),
                session,
                workspace,
                turn,
                i64::try_from(crate::policy::now())?,
                i64::try_from(amount)?,
                unsettled,
                std::process::id(),
                super::publication::started().map(i64::try_from).transpose()?,
                bytes
            ],
        )?;
    } else {
        let previous = db
            .query_row(
                "SELECT reserved FROM receipts WHERE id=? AND session=? AND workspace=? AND turn=?",
                params![id.to_string(), session, workspace, turn],
                |r| r.get::<_, i64>(0),
            )
            .optional()?;
        ensure!(previous.is_some() && record.completed, "checkpoint.missing_reservation");
        let old = references(db, ledger, id)?;
        ensure!(
            old.is_subset(&objects.keys) && (previous != Some(0) || old == objects.keys),
            "checkpoint.references_changed"
        );
        db.execute(
            "UPDATE receipts SET reserved=0,publisher=NULL,publisher_start=NULL,unsettled=?,envelope=? WHERE id=?",
            params![unsettled, bytes, id.to_string()],
        )?;
    }
    let mut add = db.prepare("INSERT OR IGNORE INTO members(receipt,session,key) VALUES(?,?,?)")?;
    for key in objects.keys {
        add.execute(params![id.to_string(), session, key])?;
    }
    Ok(())
}

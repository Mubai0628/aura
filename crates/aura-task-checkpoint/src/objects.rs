//! The content store is scoped to a single session. A shared body is stored once.
//! A delta uses an immutable full version as its Zstandard dictionary. An edit of
//! a delta reuses its original full basis, never the delta itself as a dictionary.
use super::*;
use crate::{codec, snapshots::LIMIT};
use rusqlite::{Connection, OptionalExtension, params};
use std::collections::BTreeSet;
use zeroize::Zeroizing;

const LEVEL: i32 = 3;
const MAX_FRAME: usize = LIMIT as usize + 64 * 1024;

pub(super) struct Objects<'a> {
    db: &'a Connection,
    prefix: String,
    session: String,
    salt: &'a [u8; 32],
    pub keys: BTreeSet<String>,
}

impl<'a> Objects<'a> {
    pub fn new(db: &'a Connection, salt: &'a [u8; 32], ledger: &Ledger) -> Self {
        Self {
            db,
            salt,
            session: ledger.session.to_string(),
            prefix: format!("aura-checkpoint-v2/{}/{}/object", ledger.workspace, ledger.session),
            keys: BTreeSet::new(),
        }
    }

    fn key(&self, text: &str) -> String {
        let mut hash = blake3::Hasher::new_keyed(self.salt);
        hash.update(self.prefix.as_bytes());
        hash.update(&[0]);
        hash.update(text.as_bytes());
        hash.finalize().to_hex().to_string()
    }

    fn owner(&self, key: &str, basis: Option<&str>) -> String {
        format!("{}/{}/{}", self.prefix, key, basis.unwrap_or("full"))
    }

    fn raw(&self, key: &str) -> Result<(Option<String>, Vec<u8>)> {
        ensure!(key.len() == 64, "checkpoint.bad_key");
        Ok(self.db.query_row(
            "SELECT basis,envelope FROM objects WHERE session=?1 AND key=?2
                 AND length(envelope)<=?3",
            params![self.session, key, codec::MAX_SEALED as i64],
            |r| Ok((r.get(0)?, r.get(1)?)),
        )?)
    }

    fn decode(&self, key: &str, cipher: &[u8], base: Option<(&str, &str)>) -> Result<String> {
        let packed = codec::open(cipher, &self.owner(key, base.map(|x| x.0)), MAX_FRAME)?;
        let bytes = if let Some((_, basis)) = base {
            zstd::bulk::Decompressor::with_dictionary(basis.as_bytes())?
                .decompress(&packed, LIMIT as usize)?
        } else {
            zstd::bulk::decompress(&packed, LIMIT as usize)?
        };
        let text = String::from_utf8(bytes)?;
        ensure!(text.len() <= LIMIT as usize && self.key(&text) == key, "checkpoint.body_mismatch");
        Ok(text)
    }

    fn full(&self, key: &str) -> Result<String> {
        let (parent, data) = self.raw(key)?;
        ensure!(parent.is_none(), "checkpoint.nested_delta");
        self.decode(key, &data, None)
    }

    pub fn read(&mut self, key: &str) -> Result<String> {
        let (basis, data) = self.raw(key)?;
        self.keys.insert(key.to_owned());
        match basis {
            None => self.decode(key, &data, None),
            Some(base) => {
                self.keys.insert(base.clone());
                let dict = Zeroizing::new(self.full(&base)?);
                self.decode(key, &data, Some((&base, &dict)))
            }
        }
    }

    pub fn put(&mut self, text: &str, previous: Option<(&str, &str)>) -> Result<String> {
        ensure!(text.len() <= LIMIT as usize, "checkpoint.body_too_large");
        let key = self.key(text);
        if self.keys.contains(&key) {
            return Ok(key);
        }
        let exists: bool = self.db.query_row(
            "SELECT EXISTS(SELECT 1 FROM objects WHERE session=? AND key=?)",
            params![self.session, key],
            |r| r.get(0),
        )?;
        if exists {
            // Never let a damaged shared body become a new operation's only copy.
            ensure!(self.read(&key)? == text, "checkpoint.body_mismatch");
            return Ok(key);
        }
        let mut packed = zstd::bulk::compress(text.as_bytes(), LEVEL)?;
        let mut basis = None;
        if let Some((old_key, old)) = previous
            && packed.len() > 160
            && !old.is_empty()
        {
            let original = self
                .db
                .query_row(
                    "SELECT basis FROM objects WHERE session=? AND key=?",
                    params![self.session, old_key],
                    |r| r.get::<_, Option<String>>(0),
                )
                .optional()?
                .ok_or_else(|| anyhow::anyhow!("checkpoint.missing_base"))?;
            let full;
            let (base, dict) = if let Some(ref start) = original {
                full = Zeroizing::new(self.full(start)?);
                (start.as_str(), full.as_str())
            } else {
                (old_key, old)
            };
            let delta = zstd::bulk::Compressor::with_dictionary(LEVEL, dict.as_bytes())?
                .compress(text.as_bytes())?;
            // No new dependency for negligible savings.
            if delta.len() + 128 < packed.len() {
                basis = Some(base.to_owned());
                packed = delta;
            }
        }
        ensure!(packed.len() <= MAX_FRAME, "checkpoint.large_frame");
        let cipher = codec::seal(&packed, &self.owner(&key, basis.as_deref()))?;
        self.db.execute(
            "INSERT INTO objects(session,key,basis,envelope) VALUES(?1,?2,?3,?4)",
            params![self.session, key, basis, cipher],
        )?;
        self.keys.insert(key.clone());
        if let Some(base) = basis {
            self.keys.insert(base);
        }
        Ok(key)
    }
}

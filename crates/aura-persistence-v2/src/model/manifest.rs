//! Published egress manifests keep their object identity and authorization links.
use aura_domain_common::{ArtifactId, UtcTimestamp};
use aura_persistence_core::{PersistenceCoreError as Error, StoreResult, artifact, record};
use rusqlite::{Transaction, params};

pub(crate) const MEDIA: &str = "application/vnd.aura.model-egress-manifest+json";

pub fn put_context_artifact(
    tx: &Transaction<'_>,
    id: ArtifactId,
    owner: &str,
    media: &str,
    raw: &[u8],
    at: UtcTimestamp,
) -> StoreResult<()> {
    if media != MEDIA {
        return artifact::put(tx, id, owner, media, raw, at);
    }
    if artifact::put_packed(tx, id, owner, media, raw, at)? {
        mark_packed(tx, blake3::hash(raw).to_hex().as_str(), raw.len())?;
    }
    Ok(())
}

pub(crate) fn mark_packed(tx: &Transaction<'_>, hash: &str, length: usize) -> StoreResult<()> {
    let length = record::sql_u64(length as u64)?;
    let actual: i64 = tx.query_row(
        "INSERT INTO model_packed_manifests(object_hash,raw_length) VALUES(?1,?2)
         ON CONFLICT(object_hash) DO UPDATE SET raw_length=raw_length RETURNING raw_length",
        params![hash, length],
        |row| row.get(0),
    )?;
    if actual != length {
        return Err(Error::Invalid("packed manifest length mismatch"));
    }
    Ok(())
}

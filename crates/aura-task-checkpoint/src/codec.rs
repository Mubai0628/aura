//! Authenticated envelopes. The digest binds the sequence of bounded DPAPI pieces.
//! The caller supplies the profile-local owner, role, content or receipt identifier.
use anyhow::{Result, ensure};
use aura_windows_platform::{protect_for_current_user, unprotect_for_current_user};

pub(super) const PIECE: usize = 60 * 1024;
pub(super) const MAX_SEALED: usize = 10 * 1024 * 1024;

// The binding digest sits outside DPAPI. Prefix the compressed plaintext
// with secret per-envelope randomness so that equal bodies do not expose
// an equality test across sessions. Standalone receipts retain their layout.
const BLIND: usize = 32;

pub(super) fn seal(data: &[u8], owner: &str) -> Result<Vec<u8>> {
    ensure!(!data.is_empty() && data.len() <= MAX_SEALED - BLIND, "checkpoint.invalid_size");
    let mut raw = zeroize::Zeroizing::new(Vec::with_capacity(data.len() + BLIND));
    raw.resize(BLIND, 0);
    getrandom::fill(&mut raw).map_err(|_| anyhow::anyhow!("checkpoint.entropy"))?;
    raw.extend_from_slice(data);
    seal_v1(&raw, owner)
}

pub(super) fn open(data: &[u8], owner: &str, limit: usize) -> Result<Vec<u8>> {
    let raw =
        zeroize::Zeroizing::new(open_v1(data, owner, limit.saturating_add(BLIND).min(MAX_SEALED))?);
    ensure!(raw.len() > BLIND, "checkpoint.invalid_size");
    Ok(raw[BLIND..].to_vec())
}

pub(super) fn seal_v1(data: &[u8], owner: &str) -> Result<Vec<u8>> {
    ensure!(!data.is_empty() && data.len() <= MAX_SEALED, "checkpoint.invalid_size");
    let digest = blake3::hash(data);
    let mut out = digest.as_bytes().to_vec();
    for (index, part) in data.chunks(PIECE).enumerate() {
        let mut entropy = format!("{owner}/{index}").into_bytes();
        entropy.extend_from_slice(digest.as_bytes());
        let chunk = protect_for_current_user(part, &entropy)?;
        out.extend_from_slice(&u32::try_from(chunk.len())?.to_le_bytes());
        out.extend_from_slice(&chunk);
    }
    ensure!(out.len() <= MAX_SEALED, "checkpoint.invalid_size");
    Ok(out)
}

pub(super) fn open_v1(data: &[u8], owner: &str, limit: usize) -> Result<Vec<u8>> {
    use std::io::Read;
    ensure!(data.len() <= MAX_SEALED && data.len() > 32, "checkpoint.invalid_size");
    let (digest, mut rest) = data.split_at(32);
    let mut plain = Vec::new();
    let mut index = 0;
    while !rest.is_empty() {
        let mut bytes = [0; 4];
        rest.read_exact(&mut bytes)?;
        let n = u32::from_le_bytes(bytes) as usize;
        ensure!(
            n <= rest.len() && n <= 128 * 1024 && index < limit.div_ceil(PIECE),
            "checkpoint.invalid_chunk"
        );
        let mut entropy = format!("{owner}/{index}").into_bytes();
        entropy.extend_from_slice(digest);
        let value = unprotect_for_current_user(&rest[..n], &entropy)?;
        ensure!(
            value.expose().len() <= PIECE && plain.len() + value.expose().len() <= limit,
            "checkpoint.oversized_chunk"
        );
        plain.extend_from_slice(value.expose());
        index += 1;
        rest = &rest[n..];
    }
    ensure!(blake3::hash(&plain).as_bytes() == digest, "checkpoint.invalid_record");
    Ok(plain)
}

pub(super) fn pack<T: serde::Serialize>(row: &T, owner: &str) -> Result<Vec<u8>> {
    let data = serde_json::to_vec(row)?;
    ensure!(data.len() <= MAX_SEALED, "checkpoint.large_record");
    seal(&zstd::bulk::compress(&data, 3)?, owner)
}
pub(super) fn unpack<T: serde::de::DeserializeOwned>(data: &[u8], owner: &str) -> Result<T> {
    let sealed = open(data, owner, MAX_SEALED)?;
    Ok(serde_json::from_slice(&zstd::bulk::decompress(&sealed, MAX_SEALED)?)?)
}

#[cfg(test)]
mod tests {
    use super::*;
    #[test]
    fn sealed_bodies_have_no_stable_cleartext_fingerprint() -> Result<()> {
        let body = b"ordinary workspace content";
        let a = seal(body, "session-a")?;
        let b = seal(body, "session-b")?;
        assert!(a[..32] != b[..32], "equal content was identifiable across sessions");
        assert_ne!(&a[..32], blake3::hash(body).as_bytes());
        assert_eq!(open(&a, "session-a", body.len())?, body);
        Ok(())
    }

    #[test]
    fn reordered_truncated_or_foreign_pieces_are_rejected() -> Result<()> {
        let data = vec![42; PIECE * 2 + 1];
        let mut envelope = seal(&data, "test")?;
        assert_eq!(open(&envelope, "test", data.len())?, data);
        assert!(open(&envelope, "test", PIECE).is_err());
        assert!(open(&envelope, "foreign", data.len()).is_err());
        let first = u32::from_le_bytes(envelope[32..36].try_into()?) as usize;
        assert!(open(&envelope[..36 + first], "test", data.len()).is_err());
        envelope[36..36 + first].reverse();
        assert!(open(&envelope, "test", data.len()).is_err());
        Ok(())
    }
}

//! Lossless storage frames. The recorded length also bounds allocation on reads.
use crate::{PersistenceCoreError as Error, StoreResult};

pub const MAX_DECODED_BYTES: usize = 64 * 1024 * 1024;
pub const ZSTD_V1: i64 = 1;

pub fn encode(bytes: &[u8]) -> StoreResult<Vec<u8>> {
    if bytes.len() > MAX_DECODED_BYTES {
        return Err(Error::Invalid("storage frame exceeds the size limit"));
    }
    let compressed = zstd::bulk::compress(bytes, 3)
        .map_err(|_| Error::Invalid("storage frame compression failed"))?;
    if decode(ZSTD_V1, &compressed, bytes.len())? != bytes {
        return Err(Error::Invalid("storage frame round trip changed the original bytes"));
    }
    Ok(compressed)
}

pub fn decode(codec: i64, bytes: &[u8], original_length: usize) -> StoreResult<Vec<u8>> {
    if codec != ZSTD_V1 {
        return Err(Error::Invalid("unsupported storage frame encoding"));
    }
    if original_length > MAX_DECODED_BYTES {
        return Err(Error::Invalid("storage frame exceeds the size limit"));
    }
    let decoded = zstd::bulk::decompress(bytes, original_length)
        .map_err(|_| Error::Invalid("damaged compressed storage frame"))?;
    if decoded.len() != original_length {
        return Err(Error::Invalid("storage frame length mismatch"));
    }
    Ok(decoded)
}

//! Tagged artifact representations. Object identity continues to hash the original bytes.
use crate::{PersistenceCoreError as Error, StoreResult, storage_frame};
use std::borrow::Cow;

const MAGIC: &[u8] = b"\0AuraObject";
const HEADER: usize = 1 + size_of::<u64>();

/// Build a representation only if it saves space, having verified the exact original bytes.
pub fn packed_object(raw: &[u8]) -> StoreResult<Option<Vec<u8>>> {
    if raw.len() > storage_frame::MAX_DECODED_BYTES {
        return Ok(None);
    }
    let packed = storage_frame::encode(raw)?;
    if packed.len() + MAGIC.len() + HEADER >= raw.len() {
        return Ok(None);
    }
    let mut object = Vec::with_capacity(MAGIC.len() + HEADER + packed.len());
    object.extend_from_slice(MAGIC);
    object.push(storage_frame::ZSTD_V1 as u8);
    object.extend_from_slice(&(raw.len() as u64).to_le_bytes());
    object.extend_from_slice(&packed);
    Ok(Some(object))
}

pub(super) fn verified<'a>(stored: &'a [u8], hash: &str) -> StoreResult<Cow<'a, [u8]>> {
    if blake3::hash(stored).to_hex().as_str() == hash {
        // Even an ordinary object whose first bytes equal the tag retains its original identity.
        return Ok(Cow::Borrowed(stored));
    }
    let frame = stored.strip_prefix(MAGIC).ok_or(Error::Invalid("artifact corruption"))?;
    let (fields, data) =
        frame.split_at_checked(HEADER).ok_or(Error::Invalid("artifact storage header"))?;
    let mut length = [0; 8];
    length.copy_from_slice(&fields[1..]);
    let length = usize::try_from(u64::from_le_bytes(length))
        .map_err(|_| Error::Invalid("artifact storage length"))?;
    let raw = storage_frame::decode(i64::from(fields[0]), data, length)?;
    if blake3::hash(&raw).to_hex().as_str() != hash {
        return Err(Error::Invalid("artifact corruption"));
    }
    Ok(Cow::Owned(raw))
}

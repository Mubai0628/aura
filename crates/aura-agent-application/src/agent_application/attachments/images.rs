//! Validate pasted image bytes before reserving a conversation turn. Preserve the original
//! encoding: a successful read must not change the attachment's digest or wire representation.
use std::io::Cursor;

// Bound work on compressed input. The composer normally sends at most 2048 x 2048 pixels.
const MAX_PIXELS: u64 = 16 * 1024 * 1024;

pub(super) fn readable(bytes: &[u8], media: &str) -> bool {
    match media {
        "image/png" => png_readable(bytes).unwrap_or(false),
        "image/jpeg" => jpeg_readable(bytes).unwrap_or(false),
        _ => false,
    }
}

fn png_readable(bytes: &[u8]) -> Result<bool, png::DecodingError> {
    let mut reader = png::Decoder::new(Cursor::new(bytes)).read_info()?;
    let (width, height) = reader.info().size();
    if u64::from(width) * u64::from(height) > MAX_PIXELS {
        return Ok(false);
    }
    while reader.next_row()?.is_some() {}
    reader.finish()?;
    Ok(true)
}

fn jpeg_readable(bytes: &[u8]) -> Result<bool, jpeg_decoder::Error> {
    let mut reader = jpeg_decoder::Decoder::new(Cursor::new(bytes));
    reader.read_info()?;
    let Some(info) = reader.info() else { return Ok(false) };
    if u64::from(info.width) * u64::from(info.height) > MAX_PIXELS {
        return Ok(false);
    }
    reader.decode()?;
    Ok(true)
}

#[cfg(test)]
mod tests {
    use super::*;
    use base64::Engine as _;

    #[test]
    fn decodes_complete_images_and_rejects_truncated_pixels_and_mislabeled_data() {
        for (encoded, mime, other) in [
            (
                "iVBORw0KGgoAAAANSUhEUgAAAAEAAAABCAYAAAAfFcSJAAAADUlEQVR42mNk+M9QDwADhgGAWjR9awAAAABJRU5ErkJggg==",
                "image/png",
                "image/jpeg",
            ),
            (
                "/9j/4AAQSkZJRgABAgAAAQABAAD//gAPTGF2YzYzLjEuMTAxAP/bAEMACAQEBAQEBQUFBQUFBgYGBgYGBgYGBgYGBgcHBwgICAcHBwYGBwcICAgICQkJCAgICAkJCgoKDAwLCw4ODhERFP/EAEwAAQEAAAAAAAAAAAAAAAAAAAAGAQEBAAAAAAAAAAAAAAAAAAAGBxABAAAAAAAAAAAAAAAAAAAAABEBAAAAAAAAAAAAAAAAAAAAAP/AABEIABAAEAMBIgACEQADEQD/2gAMAwEAAhEDEQA/AIsATX9//9k=",
                "image/jpeg",
                "image/png",
            ),
        ] {
            let Ok(bytes) = base64::engine::general_purpose::STANDARD.decode(encoded) else {
                panic!("test image")
            };
            assert!(readable(&bytes, mime));
            assert!(!readable(&bytes, other));
            assert!(!readable(&bytes[..bytes.len() / 2], mime));
            assert!(!readable(&bytes[..bytes.len() - 4], mime));
        }
    }
}

//! Normalizes local picture files before sending them to a vision model.
//!
//! Original files on disk are never modified. Only the copy stored as a model artifact is scaled
//! and compressed to keep multi-image requests well within upload and token budgets.

use std::io::Cursor;

use image::codecs::gif::GifDecoder;
use image::codecs::jpeg::JpegEncoder;
use image::codecs::png::PngEncoder;
use image::imageops::FilterType;
use image::{
    AnimationDecoder, ColorType, DynamicImage, GenericImageView, ImageDecoder, ImageEncoder,
    ImageFormat, ImageReader, Limits, Rgb, RgbImage,
};

/// Maximum original image file size accepted for normalization (20 MiB).
pub const MAX_INPUT_IMAGE_BYTES: u64 = 20 * 1024 * 1024;
/// Default maximum long edge sent to vision models.
pub const MAX_LONG_EDGE: u32 = 1568;
/// Fallback long edge when first-pass compression still exceeds [`TARGET_MAX_BYTES`].
pub const FALLBACK_LONG_EDGE: u32 = 1280;
/// Floor long edge for extreme high-entropy images.
pub const FLOOR_LONG_EDGE: u32 = 1024;
/// Images already within [`MAX_LONG_EDGE`] and this byte size pass through unchanged.
pub const PASSTHROUGH_MAX_BYTES: usize = 256 * 1024;
/// Maximum byte size to retain PNG encoding for images with real alpha transparency.
pub const ALPHA_PNG_MAX_BYTES: usize = 384 * 1024;
/// Maximum byte size to pass an animated GIF through unchanged.
pub const ANIMATED_GIF_PASSTHROUGH_MAX_BYTES: usize = 384 * 1024;
/// Target upper bound for a single normalized model image.
pub const TARGET_MAX_BYTES: usize = 512 * 1024;
/// Hard ceiling for a normalized model image.
pub const HARD_MAX_BYTES: usize = 1024 * 1024;
/// Primary JPEG encoding quality.
pub const PRIMARY_JPEG_QUALITY: u8 = 82;
/// Secondary JPEG encoding quality when primary output exceeds [`TARGET_MAX_BYTES`].
pub const FALLBACK_JPEG_QUALITY: u8 = 70;
/// Last-resort JPEG encoding quality.
pub const FLOOR_JPEG_QUALITY: u8 = 55;

const MAX_DECODE_DIMENSION: u32 = 16_384;
const MAX_DECODE_ALLOC_BYTES: u64 = 256 * 1024 * 1024;
const ALPHA_BACKDROP: Rgb<u8> = Rgb([245, 245, 245]);

/// A normalized image ready to persist as a model-visible artifact.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct NormalizedImage {
    pub media_type: &'static str,
    pub bytes: Vec<u8>,
    pub original_dimensions: [u32; 2],
    pub sent_dimensions: [u32; 2],
    pub compressed: bool,
    pub animated_first_frame_only: bool,
}

/// Errors returned while validating or normalizing an image for model delivery.
#[derive(Debug, Eq, PartialEq, thiserror::Error)]
pub enum ImageNormError {
    #[error("image.too_large")]
    TooLarge { byte_length: u64, limit: u64 },
    #[error("image.unsupported_format")]
    UnsupportedFormat,
    #[error("image.decode_failed")]
    DecodeFailed,
    #[error("image.encode_failed")]
    EncodeFailed,
}

/// Identifies supported picture formats from the leading magic bytes.
#[must_use]
pub fn detect_media_type(head: &[u8]) -> Option<&'static str> {
    if head.starts_with(&[0x89, b'P', b'N', b'G', 0x0d, 0x0a, 0x1a, 0x0a]) {
        Some("image/png")
    } else if head.starts_with(&[0xff, 0xd8, 0xff]) {
        Some("image/jpeg")
    } else if head.starts_with(b"GIF87a") || head.starts_with(b"GIF89a") {
        Some("image/gif")
    } else if head.len() >= 12 && &head[..4] == b"RIFF" && &head[8..12] == b"WEBP" {
        Some("image/webp")
    } else {
        None
    }
}

/// Scales and compresses a supported image for vision model consumption.
pub fn normalize_for_model(bytes: &[u8]) -> Result<NormalizedImage, ImageNormError> {
    let byte_length = u64::try_from(bytes.len()).unwrap_or(u64::MAX);
    if byte_length > MAX_INPUT_IMAGE_BYTES {
        return Err(ImageNormError::TooLarge { byte_length, limit: MAX_INPUT_IMAGE_BYTES });
    }
    let media_type = detect_media_type(bytes).ok_or(ImageNormError::UnsupportedFormat)?;
    let format = format_for_media_type(media_type);

    if format == ImageFormat::Gif {
        return normalize_gif(bytes);
    }

    let img = decode_with_limits(bytes, format)?;
    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Err(ImageNormError::DecodeFailed);
    }

    if orig_w.max(orig_h) <= MAX_LONG_EDGE && bytes.len() <= PASSTHROUGH_MAX_BYTES {
        return Ok(NormalizedImage {
            media_type,
            bytes: bytes.to_vec(),
            original_dimensions: [orig_w, orig_h],
            sent_dimensions: [orig_w, orig_h],
            compressed: false,
            animated_first_frame_only: false,
        });
    }

    encode_static_image(img, [orig_w, orig_h], false, Some((media_type, bytes)))
}

fn normalize_gif(bytes: &[u8]) -> Result<NormalizedImage, ImageNormError> {
    let mut decoder =
        GifDecoder::new(Cursor::new(bytes)).map_err(|_| ImageNormError::DecodeFailed)?;
    let _ = decoder.set_limits(decode_limits());
    let mut frames = decoder.into_frames();
    let first = frames
        .next()
        .ok_or(ImageNormError::DecodeFailed)?
        .map_err(|_| ImageNormError::DecodeFailed)?;
    let has_more = frames.next().is_some();
    let img = DynamicImage::ImageRgba8(first.into_buffer());
    let (orig_w, orig_h) = img.dimensions();
    if orig_w == 0 || orig_h == 0 {
        return Err(ImageNormError::DecodeFailed);
    }

    if has_more
        && orig_w.max(orig_h) <= MAX_LONG_EDGE
        && bytes.len() <= ANIMATED_GIF_PASSTHROUGH_MAX_BYTES
    {
        return Ok(NormalizedImage {
            media_type: "image/gif",
            bytes: bytes.to_vec(),
            original_dimensions: [orig_w, orig_h],
            sent_dimensions: [orig_w, orig_h],
            compressed: false,
            animated_first_frame_only: false,
        });
    }

    if !has_more && orig_w.max(orig_h) <= MAX_LONG_EDGE && bytes.len() <= PASSTHROUGH_MAX_BYTES {
        return Ok(NormalizedImage {
            media_type: "image/gif",
            bytes: bytes.to_vec(),
            original_dimensions: [orig_w, orig_h],
            sent_dimensions: [orig_w, orig_h],
            compressed: false,
            animated_first_frame_only: false,
        });
    }

    let original_fallback = (!has_more).then_some(("image/gif", bytes));
    encode_static_image(img, [orig_w, orig_h], has_more, original_fallback)
}

fn encode_static_image(
    img: DynamicImage,
    original_dimensions: [u32; 2],
    animated_first_frame_only: bool,
    original_fallback: Option<(&'static str, &[u8])>,
) -> Result<NormalizedImage, ImageNormError> {
    let resized = resize_to_long_edge(&img, MAX_LONG_EDGE);
    let (sent_w, sent_h) = resized.dimensions();

    if has_transparency(&resized) {
        let png = encode_png(&resized)?;
        if png.len() <= ALPHA_PNG_MAX_BYTES {
            return Ok(pick_smaller_or_encoded(
                "image/png",
                png,
                original_dimensions,
                [sent_w, sent_h],
                animated_first_frame_only,
                original_fallback,
            ));
        }
    }

    let attempts: [(u32, u8); 4] = [
        (MAX_LONG_EDGE, PRIMARY_JPEG_QUALITY),
        (MAX_LONG_EDGE, FALLBACK_JPEG_QUALITY),
        (FALLBACK_LONG_EDGE, FALLBACK_JPEG_QUALITY),
        (FLOOR_LONG_EDGE, FLOOR_JPEG_QUALITY),
    ];

    let mut best: Option<(Vec<u8>, [u32; 2])> = None;
    for (edge, quality) in attempts {
        let candidate_img =
            if edge == MAX_LONG_EDGE { resized.clone() } else { resize_to_long_edge(&img, edge) };
        let (cw, ch) = candidate_img.dimensions();
        let rgb = flatten_to_rgb(&candidate_img);
        let jpeg = encode_jpeg(&rgb, quality)?;
        let within_target = jpeg.len() <= TARGET_MAX_BYTES;
        if best.as_ref().is_none_or(|(prev, _)| jpeg.len() < prev.len()) {
            best = Some((jpeg, [cw, ch]));
        }
        if within_target {
            break;
        }
    }

    let (encoded, sent_dimensions) = best.ok_or(ImageNormError::EncodeFailed)?;
    let chosen = pick_smaller_or_encoded(
        "image/jpeg",
        encoded,
        original_dimensions,
        sent_dimensions,
        animated_first_frame_only,
        original_fallback,
    );
    if chosen.bytes.len() > HARD_MAX_BYTES {
        return Err(ImageNormError::TooLarge {
            byte_length: chosen.bytes.len() as u64,
            limit: HARD_MAX_BYTES as u64,
        });
    }
    Ok(chosen)
}

fn pick_smaller_or_encoded(
    encoded_media_type: &'static str,
    encoded: Vec<u8>,
    original_dimensions: [u32; 2],
    sent_dimensions: [u32; 2],
    animated_first_frame_only: bool,
    original_fallback: Option<(&'static str, &[u8])>,
) -> NormalizedImage {
    if let Some((orig_media_type, orig_bytes)) = original_fallback
        && orig_media_type == encoded_media_type
        && original_dimensions == sent_dimensions
        && orig_bytes.len() <= encoded.len()
        && orig_bytes.len() <= HARD_MAX_BYTES
    {
        return NormalizedImage {
            media_type: orig_media_type,
            bytes: orig_bytes.to_vec(),
            original_dimensions,
            sent_dimensions: original_dimensions,
            compressed: false,
            animated_first_frame_only,
        };
    }
    NormalizedImage {
        media_type: encoded_media_type,
        bytes: encoded,
        original_dimensions,
        sent_dimensions,
        compressed: true,
        animated_first_frame_only,
    }
}

fn format_for_media_type(media_type: &str) -> ImageFormat {
    match media_type {
        "image/png" => ImageFormat::Png,
        "image/jpeg" => ImageFormat::Jpeg,
        "image/gif" => ImageFormat::Gif,
        "image/webp" => ImageFormat::WebP,
        _ => ImageFormat::Png,
    }
}

fn decode_limits() -> Limits {
    let mut limits = Limits::default();
    limits.max_image_width = Some(MAX_DECODE_DIMENSION);
    limits.max_image_height = Some(MAX_DECODE_DIMENSION);
    limits.max_alloc = Some(MAX_DECODE_ALLOC_BYTES);
    limits
}

fn decode_with_limits(bytes: &[u8], format: ImageFormat) -> Result<DynamicImage, ImageNormError> {
    let mut reader = ImageReader::with_format(Cursor::new(bytes), format);
    reader.limits(decode_limits());
    reader.decode().map_err(|_| ImageNormError::DecodeFailed)
}

fn resize_to_long_edge(img: &DynamicImage, max_edge: u32) -> DynamicImage {
    let (w, h) = img.dimensions();
    let longest = w.max(h);
    if longest <= max_edge {
        return img.clone();
    }
    let scale = f64::from(max_edge) / f64::from(longest);
    let target_w = ((f64::from(w) * scale).round() as u32).max(1);
    let target_h = ((f64::from(h) * scale).round() as u32).max(1);
    img.resize_exact(target_w, target_h, FilterType::CatmullRom)
}

fn has_transparency(img: &DynamicImage) -> bool {
    if !img.color().has_alpha() {
        return false;
    }
    img.to_rgba8().pixels().any(|px| px.0[3] < u8::MAX)
}

fn flatten_to_rgb(img: &DynamicImage) -> RgbImage {
    if !img.color().has_alpha() {
        return img.to_rgb8();
    }
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut rgb = RgbImage::new(w, h);
    let bg = ALPHA_BACKDROP.0;
    for (dst, src) in rgb.pixels_mut().zip(rgba.pixels()) {
        let [r, g, b, a] = src.0;
        if a == u8::MAX {
            dst.0 = [r, g, b];
        } else {
            let alpha = u16::from(a);
            let inv = 255_u16 - alpha;
            dst.0 = [
                ((u16::from(r) * alpha + u16::from(bg[0]) * inv) / 255) as u8,
                ((u16::from(g) * alpha + u16::from(bg[1]) * inv) / 255) as u8,
                ((u16::from(b) * alpha + u16::from(bg[2]) * inv) / 255) as u8,
            ];
        }
    }
    rgb
}

fn encode_jpeg(rgb: &RgbImage, quality: u8) -> Result<Vec<u8>, ImageNormError> {
    let mut out = Vec::new();
    let mut encoder = JpegEncoder::new_with_quality(&mut out, quality);
    encoder.encode_image(rgb).map_err(|_| ImageNormError::EncodeFailed)?;
    Ok(out)
}

fn encode_png(img: &DynamicImage) -> Result<Vec<u8>, ImageNormError> {
    let rgba = img.to_rgba8();
    let (w, h) = rgba.dimensions();
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    encoder
        .write_image(rgba.as_raw(), w, h, ColorType::Rgba8.into())
        .map_err(|_| ImageNormError::EncodeFailed)?;
    Ok(out)
}

#[cfg(test)]
mod tests;

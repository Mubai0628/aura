use super::*;
use image::codecs::gif::GifEncoder;
use image::codecs::webp::WebPEncoder;
use image::{Frame, Rgba, RgbaImage};

fn make_rendered_png(width: u32, height: u32, with_alpha: bool) -> Vec<u8> {
    let mut out = Vec::new();
    let encoder = PngEncoder::new(&mut out);
    if with_alpha {
        let mut img = RgbaImage::new(width, height);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let r = ((x * 255) / width.max(1)) as u8;
            let g = ((y * 255) / height.max(1)) as u8;
            let b = (((x + y) / 8) % 256) as u8;
            let a = if (x / 16 + y / 16) % 3 == 0 { 160 } else { 255 };
            *px = Rgba([r, g, b, a]);
        }
        encoder
            .write_image(img.as_raw(), width, height, ColorType::Rgba8.into())
            .expect("encode rgba png");
    } else {
        let mut img = RgbImage::new(width, height);
        for (x, y, px) in img.enumerate_pixels_mut() {
            let card = (120..960).contains(&x) && (300..1500).contains(&y);
            let base_r = ((x * 200) / width.max(1)) as u8;
            let base_g = ((y * 200) / height.max(1)) as u8;
            let grain = ((x.wrapping_mul(17) ^ y.wrapping_mul(31)) & 0x0f) as u8;
            if card {
                *px = Rgb([
                    230_u8.saturating_sub(grain),
                    235_u8.saturating_sub(grain),
                    240_u8.saturating_sub(grain),
                ]);
            } else {
                *px = Rgb([
                    base_r.saturating_add(grain),
                    base_g.saturating_add(grain),
                    110_u8.saturating_add(grain),
                ]);
            }
        }
        encoder
            .write_image(img.as_raw(), width, height, ColorType::Rgb8.into())
            .expect("encode rgb png");
    }
    out
}

fn make_high_entropy_rgb(width: u32, height: u32) -> RgbImage {
    let mut img = RgbImage::new(width, height);
    for (x, y, px) in img.enumerate_pixels_mut() {
        let h = x.wrapping_mul(2_654_435_761) ^ y.wrapping_mul(2_246_822_519);
        *px = Rgb([(h & 0xff) as u8, ((h >> 8) & 0xff) as u8, ((h >> 16) & 0xff) as u8]);
    }
    img
}

fn make_high_entropy_png(width: u32, height: u32) -> Vec<u8> {
    let img = make_high_entropy_rgb(width, height);
    let mut out = Vec::new();
    PngEncoder::new(&mut out)
        .write_image(img.as_raw(), width, height, ColorType::Rgb8.into())
        .expect("encode noisy png");
    out
}

fn make_gif(width: u32, height: u32, frame_count: usize, noisy: bool) -> Vec<u8> {
    let mut out = Vec::new();
    {
        let mut encoder = GifEncoder::new(&mut out);
        for index in 0..frame_count {
            let mut img = RgbaImage::new(width, height);
            for (x, y, px) in img.enumerate_pixels_mut() {
                if noisy {
                    let h = x
                        .wrapping_mul(2_654_435_761)
                        .wrapping_add(y.wrapping_mul(2_246_822_519))
                        .wrapping_add((index as u32).wrapping_mul(1_013_904_223));
                    *px = Rgba([
                        (h & 0xff) as u8,
                        ((h >> 8) & 0xff) as u8,
                        ((h >> 16) & 0xff) as u8,
                        255,
                    ]);
                } else {
                    *px = Rgba([((x + index as u32 * 20) % 256) as u8, (y % 256) as u8, 120, 255]);
                }
            }
            encoder.encode_frame(Frame::new(img)).expect("encode gif frame");
        }
    }
    out
}

#[test]
fn large_opaque_png_is_scaled_and_reencoded_to_compact_jpeg() {
    let raw = make_rendered_png(1080, 1920, false);
    assert!(raw.len() > 500 * 1024, "fixture should be large: {}", raw.len());

    let norm = normalize_for_model(&raw).expect("normalized");
    assert_eq!(norm.media_type, "image/jpeg");
    assert_eq!(norm.original_dimensions, [1080, 1920]);
    assert_eq!(norm.sent_dimensions, [882, 1568]);
    assert!(norm.compressed);
    assert!(!norm.animated_first_frame_only);
    assert!(
        norm.bytes.len() <= TARGET_MAX_BYTES,
        "compressed size {} should be <= {}",
        norm.bytes.len(),
        TARGET_MAX_BYTES
    );
    assert!(norm.bytes.len() < raw.len() / 2);
}

#[test]
fn high_entropy_png_steps_down_to_stay_bounded() {
    let raw = make_high_entropy_png(1080, 1920);
    let norm = normalize_for_model(&raw).expect("bounded high-entropy image");
    assert_eq!(norm.media_type, "image/jpeg");
    assert!(norm.sent_dimensions[1] <= FALLBACK_LONG_EDGE);
    assert!(norm.bytes.len() <= HARD_MAX_BYTES);
    assert!(norm.bytes.len() < raw.len() / 3);
}

#[test]
fn small_image_within_bounds_passes_through_unchanged() {
    let raw = make_rendered_png(120, 80, false);
    assert!(raw.len() <= PASSTHROUGH_MAX_BYTES);

    let norm = normalize_for_model(&raw).expect("passthrough");
    assert_eq!(norm.media_type, "image/png");
    assert_eq!(norm.bytes, raw);
    assert_eq!(norm.original_dimensions, [120, 80]);
    assert_eq!(norm.sent_dimensions, [120, 80]);
    assert!(!norm.compressed);
}

#[test]
fn alpha_png_keeps_png_when_compact_and_flattens_when_oversized() {
    let mut small_alpha = RgbaImage::new(1600, 120);
    for (x, y, px) in small_alpha.enumerate_pixels_mut() {
        *px = Rgba([40, 120, 200, if (x + y) % 2 == 0 { 100 } else { 255 }]);
    }
    let mut compact_png = Vec::new();
    PngEncoder::new(&mut compact_png)
        .write_image(small_alpha.as_raw(), 1600, 120, ColorType::Rgba8.into())
        .expect("png");
    let kept = normalize_for_model(&compact_png).expect("kept alpha png");
    assert_eq!(kept.media_type, "image/png");
    assert_eq!(kept.sent_dimensions[0], MAX_LONG_EDGE);

    let mut textured_alpha = RgbaImage::new(1400, 1400);
    for (x, y, px) in textured_alpha.enumerate_pixels_mut() {
        let grain = ((x.wrapping_mul(13) ^ y.wrapping_mul(29)) & 0x0f) as u8;
        let r = (((x * 200) / 1400) as u8).saturating_add(grain);
        let g = (((y * 200) / 1400) as u8).saturating_add(grain);
        let b = 120_u8.saturating_add(grain);
        let a = if (x / 16 + y / 16) % 2 == 0 { 180 } else { 255 };
        *px = Rgba([r, g, b, a]);
    }
    let mut big_alpha = Vec::new();
    PngEncoder::new(&mut big_alpha)
        .write_image(textured_alpha.as_raw(), 1400, 1400, ColorType::Rgba8.into())
        .expect("big alpha png");
    assert!(big_alpha.len() > ALPHA_PNG_MAX_BYTES);
    let flattened = normalize_for_model(&big_alpha).expect("flattened alpha");
    assert_eq!(flattened.media_type, "image/jpeg");
    assert!(flattened.bytes.len() <= TARGET_MAX_BYTES);
}

#[test]
fn gif_passes_through_when_compact_and_extracts_first_frame_when_large() {
    let small_anim = make_gif(64, 64, 3, false);
    assert!(small_anim.len() <= ANIMATED_GIF_PASSTHROUGH_MAX_BYTES);
    let kept = normalize_for_model(&small_anim).expect("small animated gif");
    assert_eq!(kept.media_type, "image/gif");
    assert_eq!(kept.bytes, small_anim);
    assert!(!kept.compressed);
    assert!(!kept.animated_first_frame_only);

    let large_anim = make_gif(640, 640, 4, true);
    assert!(
        large_anim.len() > ANIMATED_GIF_PASSTHROUGH_MAX_BYTES,
        "animated gif fixture should exceed passthrough threshold: {}",
        large_anim.len()
    );
    let first_only = normalize_for_model(&large_anim).expect("oversized animated gif");
    assert_eq!(first_only.media_type, "image/jpeg");
    assert!(first_only.compressed);
    assert!(first_only.animated_first_frame_only);
    assert!(first_only.bytes.len() <= TARGET_MAX_BYTES);
}

#[test]
fn webp_passes_through_when_small_and_reencodes_opaque_large_to_jpeg() {
    let small_rgb = RgbImage::from_pixel(120, 80, Rgb([40, 90, 160]));
    let mut small_webp = Vec::new();
    WebPEncoder::new_lossless(&mut small_webp)
        .write_image(small_rgb.as_raw(), 120, 80, ColorType::Rgb8.into())
        .expect("small webp");
    assert!(small_webp.len() <= PASSTHROUGH_MAX_BYTES);
    let passthrough = normalize_for_model(&small_webp).expect("small webp passthrough");
    assert_eq!(passthrough.media_type, "image/webp");
    assert_eq!(passthrough.bytes, small_webp);
    assert!(!passthrough.compressed);

    let big_rgb = make_high_entropy_rgb(800, 600);
    let mut big_webp = Vec::new();
    WebPEncoder::new_lossless(&mut big_webp)
        .write_image(big_rgb.as_raw(), 800, 600, ColorType::Rgb8.into())
        .expect("large lossless webp");
    assert!(
        big_webp.len() > PASSTHROUGH_MAX_BYTES,
        "large webp fixture should exceed passthrough threshold: {}",
        big_webp.len()
    );
    let encoded = normalize_for_model(&big_webp).expect("large opaque webp -> jpeg");
    assert_eq!(encoded.media_type, "image/jpeg");
    assert!(encoded.compressed);
    assert!(encoded.bytes.len() <= TARGET_MAX_BYTES);
}

#[test]
fn rejects_unsupported_corrupt_and_oversized_inputs() {
    assert_eq!(normalize_for_model(b"plain text"), Err(ImageNormError::UnsupportedFormat));
    assert_eq!(
        normalize_for_model(b"\x89PNG\r\n\x1a\nnot-a-valid-png"),
        Err(ImageNormError::DecodeFailed)
    );
    let huge = vec![0_u8; (MAX_INPUT_IMAGE_BYTES as usize) + 1];
    assert_eq!(
        normalize_for_model(&huge),
        Err(ImageNormError::TooLarge {
            byte_length: MAX_INPUT_IMAGE_BYTES + 1,
            limit: MAX_INPUT_IMAGE_BYTES,
        })
    );
}

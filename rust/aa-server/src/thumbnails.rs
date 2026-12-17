//! WebP thumbnail generation for stored image attachments.
//!
//! Mirrors Python `agent_server/services/thumbnails.py`: widths snap to
//! 256/512/1024 px, previews live beside the blob as
//! `<file_id>.thumb-<width>.webp` and are immutable once written. Decoding is
//! bounded by a pixel budget so a decompression bomb cannot exhaust memory.

use image::codecs::webp::WebPEncoder;
use image::imageops::FilterType;
use image::{DynamicImage, ExtendedColorType, ImageFormat, ImageReader};
use std::path::{Path, PathBuf};

pub const THUMBNAIL_WIDTHS: [u32; 3] = [256, 512, 1024];
pub const DEFAULT_THUMBNAIL_WIDTH: u32 = 512;
pub const MAX_THUMBNAIL_PIXELS: u64 = 16_000_000;

pub fn normalise_width(width: Option<i64>) -> u32 {
    let Some(width) = width.filter(|value| *value > 0) else {
        return DEFAULT_THUMBNAIL_WIDTH;
    };
    *THUMBNAIL_WIDTHS
        .iter()
        .min_by_key(|size| ((**size as i64) - width).abs())
        .unwrap_or(&DEFAULT_THUMBNAIL_WIDTH)
}

pub fn thumbnail_path(blob: &Path, width: u32) -> PathBuf {
    let stem = blob
        .file_stem()
        .map(|value| value.to_string_lossy().to_string())
        .unwrap_or_else(|| "image".to_string());
    blob.with_file_name(format!("{stem}.thumb-{width}.webp"))
}

pub fn is_supported_media_type(media_type: &str) -> bool {
    let normalized = media_type
        .split(';')
        .next()
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    matches!(
        normalized.as_str(),
        "image/jpeg" | "image/png" | "image/webp" | "image/gif" | "image/bmp"
    )
}

fn supported_format(format: Option<ImageFormat>) -> bool {
    matches!(
        format,
        Some(ImageFormat::Jpeg)
            | Some(ImageFormat::Png)
            | Some(ImageFormat::WebP)
            | Some(ImageFormat::Gif)
            | Some(ImageFormat::Bmp)
    )
}

fn encode_webp(image: &DynamicImage) -> Option<Vec<u8>> {
    let (width, height) = (image.width(), image.height());
    let mut buffer = Vec::new();
    let encoder = WebPEncoder::new_lossless(&mut buffer);
    let (pixels, color_type) = if image.color().has_alpha() {
        (image.to_rgba8().into_raw(), ExtendedColorType::Rgba8)
    } else {
        (image.to_rgb8().into_raw(), ExtendedColorType::Rgb8)
    };
    encoder.encode(&pixels, width, height, color_type).ok()?;
    Some(buffer)
}

/// Decode one image and write a downscaled WebP beside it.
pub fn render(blob: &Path, destination: &Path, width: u32) -> bool {
    let reader = match ImageReader::open(blob) {
        Ok(reader) => reader,
        Err(_) => return false,
    };
    let reader = match reader.with_guessed_format() {
        Ok(reader) => reader,
        Err(_) => return false,
    };
    if !supported_format(reader.format()) {
        return false;
    }
    let dimensions = match reader.into_dimensions() {
        Ok(dimensions) => dimensions,
        Err(_) => return false,
    };
    if u64::from(dimensions.0) * u64::from(dimensions.1) > MAX_THUMBNAIL_PIXELS {
        return false;
    }
    let reader = match ImageReader::open(blob) {
        Ok(reader) => match reader.with_guessed_format() {
            Ok(reader) => reader,
            Err(_) => return false,
        },
        Err(_) => return false,
    };
    let image = match reader.decode() {
        Ok(image) => image,
        Err(_) => return false,
    };
    let image = if image.width() > width {
        let height = (u64::from(image.height()) * u64::from(width) + u64::from(image.width()) / 2)
            / u64::from(image.width());
        let height = (height.max(1)) as u32;
        image.resize_exact(width, height, FilterType::Lanczos3)
    } else {
        image
    };
    let Some(bytes) = encode_webp(&image) else {
        return false;
    };
    let temporary = destination.with_file_name(format!(
        "{}.part",
        destination
            .file_name()
            .map(|value| value.to_string_lossy().to_string())
            .unwrap_or_else(|| "thumb.webp".into())
    ));
    if std::fs::write(&temporary, bytes).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return false;
    }
    if std::fs::rename(&temporary, destination).is_err() {
        let _ = std::fs::remove_file(&temporary);
        return false;
    }
    true
}

/// Return the (possibly cached) WebP preview for `blob`, rendering it once.
pub async fn ensure_thumbnail(blob: &Path, width: u32) -> Option<PathBuf> {
    let width = normalise_width(Some(i64::from(width)));
    let destination = thumbnail_path(blob, width);
    if is_non_empty_file(&destination).await {
        return Some(destination);
    }
    if !is_non_empty_file(blob).await {
        return None;
    }
    let blob = blob.to_path_buf();
    let target = destination.clone();
    let rendered = tokio::task::spawn_blocking(move || render(&blob, &target, width))
        .await
        .unwrap_or(false);
    if rendered {
        Some(destination)
    } else {
        None
    }
}

async fn is_non_empty_file(path: &Path) -> bool {
    match tokio::fs::metadata(path).await {
        Ok(metadata) => metadata.len() > 0,
        Err(_) => false,
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn width_snaps_to_supported_sizes() {
        assert_eq!(normalise_width(None), 512);
        assert_eq!(normalise_width(Some(0)), 512);
        assert_eq!(normalise_width(Some(100)), 256);
        assert_eq!(normalise_width(Some(512)), 512);
        assert_eq!(normalise_width(Some(900)), 1024);
        assert_eq!(normalise_width(Some(384)), 256);
    }

    #[test]
    fn media_type_check_normalises_parameters() {
        assert!(is_supported_media_type("image/png"));
        assert!(is_supported_media_type("IMAGE/JPEG; charset=binary"));
        assert!(!is_supported_media_type("text/plain"));
        assert!(!is_supported_media_type(""));
    }

    #[tokio::test]
    async fn renders_and_caches_webp() {
        let root = tempfile::tempdir().unwrap();
        let blob = root.path().join("file_demo.bin");
        let image = image::RgbImage::from_fn(320, 240, |x, y| {
            image::Rgb([x as u8, y as u8, (x + y) as u8])
        });
        image.save_with_format(&blob, ImageFormat::Png).unwrap();

        let thumb = ensure_thumbnail(&blob, 256).await.expect("thumbnail");
        assert_eq!(thumb, thumbnail_path(&blob, 256));
        assert!(thumb.is_file());
        let decoded = image::open(&thumb).unwrap();
        assert_eq!((decoded.width(), decoded.height()), (256, 192));
    }

    #[tokio::test]
    async fn rejects_unreadable_and_oversized_images() {
        let root = tempfile::tempdir().unwrap();
        let blob = root.path().join("file_broken.bin");
        std::fs::write(&blob, b"\x00not-an-image").unwrap();
        assert!(ensure_thumbnail(&blob, 512).await.is_none());

        let big = root.path().join("file_big.bin");
        let image = image::RgbImage::new(5000, 4000); // 20 MP > budget
        image.save_with_format(&big, ImageFormat::Png).unwrap();
        assert!(ensure_thumbnail(&big, 512).await.is_none());
    }
}

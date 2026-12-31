#![forbid(unsafe_code)]

use std::io::Cursor;

use moxcms::{ColorProfile, Layout, TransformOptions};
use thiserror::Error;

/// Upper safety bound for decoded dimensions (128 megapixels = 512 MiB in BGRA8).
pub const MAX_DECODE_PIXELS: u64 = 128_000_000;
/// Cap animation frame count to prevent runaway memory usage on adversarial files.
pub const MAX_ANIMATION_FRAMES: usize = 300;
/// Cap static multi-page image count (e.g., multi-page TIFF) to prevent memory exhaustion.
pub const MAX_MULTIPAGE_FRAMES: usize = 300;
/// Cap total decoded bytes for a single animated or multi-page image (128 MiB).
pub const MAX_ANIMATION_BYTES: usize = 128 * 1024 * 1024;

#[derive(Debug, Error)]
pub enum DecodeError {
    #[error("empty image payload")]
    EmptyInput,
    #[error("image dimensions {width}x{height} exceed safety limit")]
    DimensionsTooLarge { width: u32, height: u32 },
    #[error("unsupported or corrupted image: {0}")]
    InvalidData(String),
    #[error("WIC decoder failed: {0}")]
    WicFailed(String),
    #[error("libwebp decoder failed: {0}")]
    WebpFailed(String),
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PixelFormat {
    /// Premultiplied BGRA8 (sRGB / SDR default for Direct2D `DXGI_FORMAT_B8G8R8A8_UNORM`).
    Bgra8Premul,
    /// Premultiplied RGBA16F (linear scRGB / HDR for Direct2D `DXGI_FORMAT_R16G16B16A16_FLOAT`).
    Rgba16F,
}

impl PixelFormat {
    #[must_use]
    pub const fn bytes_per_pixel(self) -> usize {
        match self {
            Self::Bgra8Premul => 4,
            Self::Rgba16F => 8,
        }
    }
}

#[derive(Debug, Clone)]
pub struct DecodedFrame {
    pub width: u32,
    pub height: u32,
    pub format: PixelFormat,
    pub pixels: Vec<u8>,
    pub delay_ms: u32,
    pub has_alpha: bool,
}

impl DecodedFrame {
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.pixels.len()
    }
}

#[derive(Debug, Clone, Default)]
pub struct ExifSummary {
    pub orientation: u32,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub date_time: Option<String>,
}

impl ExifSummary {
    #[must_use]
    pub fn display_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(model) = &self.camera_model {
            let label = match &self.camera_make {
                Some(make) if !model.starts_with(make.as_str()) => format!("{make} {model}"),
                _ => model.clone(),
            };
            lines.push(format!("Camera: {label}"));
        }
        let mut shot_parts = Vec::new();
        if let Some(f) = &self.focal_length {
            shot_parts.push(f.clone());
        }
        if let Some(ap) = &self.f_number {
            shot_parts.push(ap.clone());
        }
        if let Some(exp) = &self.exposure_time {
            shot_parts.push(exp.clone());
        }
        if let Some(iso) = &self.iso {
            shot_parts.push(format!("ISO {iso}"));
        }
        if !shot_parts.is_empty() {
            lines.push(format!("Shot: {}", shot_parts.join("  ")));
        }
        if let Some(dt) = &self.date_time {
            lines.push(format!("Date: {dt}"));
        }
        lines
    }
}

#[derive(Debug, Clone)]
pub struct DecodedImage {
    pub frames: Vec<DecodedFrame>,
    pub decoder_name: &'static str,
    pub exif: ExifSummary,
    pub has_icc: bool,
}

impl DecodedImage {
    #[must_use]
    pub fn primary_frame(&self) -> Option<&DecodedFrame> {
        self.frames.first()
    }

    #[must_use]
    pub fn width(&self) -> u32 {
        self.primary_frame().map_or(0, |f| f.width)
    }

    #[must_use]
    pub fn height(&self) -> u32 {
        self.primary_frame().map_or(0, |f| f.height)
    }

    /// Returns `true` only for auto-playing animated images (GIF / Animated WebP / APNG).
    #[must_use]
    pub fn is_animated(&self) -> bool {
        self.frames.len() > 1 && self.frames.iter().any(|f| f.delay_ms > 0)
    }

    /// Returns `true` for static multi-page containers (e.g., multi-page TIFF) that should be
    /// stepped manually rather than auto-played on a timer.
    #[must_use]
    pub fn is_multipage(&self) -> bool {
        self.frames.len() > 1 && !self.is_animated()
    }

    #[must_use]
    pub fn has_alpha(&self) -> bool {
        self.frames.iter().any(|f| f.has_alpha)
    }

    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.frames
            .iter()
            .fold(0usize, |acc, f| acc.saturating_add(f.byte_size()))
    }
}

pub fn validate_dimensions(width: u32, height: u32) -> Result<usize, DecodeError> {
    if width == 0 || height == 0 {
        return Err(DecodeError::InvalidData("zero image dimensions".to_owned()));
    }
    let pixels = u64::from(width).saturating_mul(u64::from(height));
    if pixels > MAX_DECODE_PIXELS {
        return Err(DecodeError::DimensionsTooLarge { width, height });
    }
    usize::try_from(pixels).map_err(|_| DecodeError::DimensionsTooLarge { width, height })
}

#[must_use]
pub fn parse_exif(bytes: &[u8]) -> ExifSummary {
    let mut cursor = Cursor::new(bytes);
    let Ok(exif) = exif::Reader::new().read_from_container(&mut cursor) else {
        return ExifSummary {
            orientation: 1,
            ..ExifSummary::default()
        };
    };

    let orientation = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(1);

    let field_str = |tag: exif::Tag| -> Option<String> {
        let val = exif
            .get_field(tag, exif::In::PRIMARY)?
            .display_value()
            .with_unit(&exif)
            .to_string();
        let trimmed = val.trim().trim_matches('"').trim().to_owned();
        if trimmed.is_empty() {
            None
        } else {
            Some(trimmed)
        }
    };

    ExifSummary {
        orientation,
        camera_make: field_str(exif::Tag::Make),
        camera_model: field_str(exif::Tag::Model),
        exposure_time: field_str(exif::Tag::ExposureTime),
        f_number: field_str(exif::Tag::FNumber),
        iso: field_str(exif::Tag::PhotographicSensitivity),
        focal_length: field_str(exif::Tag::FocalLength),
        date_time: field_str(exif::Tag::DateTimeOriginal)
            .or_else(|| field_str(exif::Tag::DateTime)),
    }
}

/// Applies embedded ICC profile conversion to sRGB on an RGBA8 buffer if valid.
/// Returns `true` when an ICC transform was actually applied.
pub fn apply_icc_rgba8(rgba: &mut [u8], icc_bytes: &[u8]) -> bool {
    if icc_bytes.is_empty() || rgba.is_empty() || !rgba.len().is_multiple_of(4) {
        return false;
    }
    let Ok(src_profile) = ColorProfile::new_from_slice(icc_bytes) else {
        return false;
    };
    let dst_profile = ColorProfile::new_srgb();
    let Ok(transform) = src_profile.create_transform_8bit(
        Layout::Rgba,
        &dst_profile,
        Layout::Rgba,
        TransformOptions::default(),
    ) else {
        return false;
    };

    let mut out = vec![0u8; rgba.len()];
    if transform.transform(rgba, &mut out).is_err() {
        return false;
    }
    rgba.copy_from_slice(&out);
    true
}

/// Applies embedded ICC profile to an opaque RGB8 buffer in-place via a scratch buffer.
pub fn apply_icc_rgb8(rgb: &mut [u8], icc_bytes: &[u8]) -> bool {
    if icc_bytes.is_empty() || rgb.is_empty() || !rgb.len().is_multiple_of(3) {
        return false;
    }
    let Ok(src_profile) = ColorProfile::new_from_slice(icc_bytes) else {
        return false;
    };
    let dst_profile = ColorProfile::new_srgb();
    let Ok(transform) = src_profile.create_transform_8bit(
        Layout::Rgb,
        &dst_profile,
        Layout::Rgb,
        TransformOptions::default(),
    ) else {
        return false;
    };

    let mut out = vec![0u8; rgb.len()];
    if transform.transform(rgb, &mut out).is_err() {
        return false;
    }
    rgb.copy_from_slice(&out);
    true
}

/// Returns `true` if any pixel in `pixels` has an alpha channel strictly below fully opaque.
#[must_use]
pub fn detect_has_alpha(format: PixelFormat, pixels: &[u8]) -> bool {
    match format {
        PixelFormat::Bgra8Premul => pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 255),
        PixelFormat::Rgba16F => pixels.as_chunks::<8>().0.iter().any(|px| {
            // IEEE 754 binary16 `1.0` is `0x3C00`; anything below `1.0` or negative is translucent.
            let alpha_bits = u16::from_le_bytes([px[6], px[7]]);
            alpha_bits < 0x3C00 || (alpha_bits & 0x8000) != 0
        }),
    }
}

#[inline]
fn premul_channel(c: u8, a: u8) -> u8 {
    let prod = u16::from(c) * u16::from(a) + 127;
    ((prod + (prod >> 8)) >> 8) as u8
}

#[must_use]
pub fn rgba8_to_bgra8_premul(rgba: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; rgba.len()];
    for (src, dst) in rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[3];
        if a == 255 {
            dst[0] = src[2];
            dst[1] = src[1];
            dst[2] = src[0];
            dst[3] = 255;
        } else if a == 0 {
            dst.fill(0);
        } else {
            dst[0] = premul_channel(src[2], a);
            dst[1] = premul_channel(src[1], a);
            dst[2] = premul_channel(src[0], a);
            dst[3] = a;
        }
    }
    out
}

#[must_use]
pub fn rgb8_to_bgra8_premul(rgb: &[u8]) -> Vec<u8> {
    let pixel_count = rgb.len() / 3;
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];
    for (src, dst) in rgb
        .as_chunks::<3>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        dst[0] = src[2];
        dst[1] = src[1];
        dst[2] = src[0];
        dst[3] = 255;
    }
    out
}

#[must_use]
pub fn gray8_to_bgra8_premul(gray: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; gray.len().saturating_mul(4)];
    for (&g, dst) in gray.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
        dst[0] = g;
        dst[1] = g;
        dst[2] = g;
        dst[3] = 255;
    }
    out
}

#[must_use]
pub fn gray_alpha8_to_bgra8_premul(ga: &[u8]) -> Vec<u8> {
    let pixel_count = ga.len() / 2;
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];
    for (src, dst) in ga
        .as_chunks::<2>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = src[1];
        let g = premul_channel(src[0], a);
        dst[0] = g;
        dst[1] = g;
        dst[2] = g;
        dst[3] = a;
    }
    out
}

/// Applies EXIF orientation (values 2..=8) to a 4-byte-per-pixel frame.
pub fn apply_exif_orientation(frame: &mut DecodedFrame, orientation: u32) {
    if !(2..=8).contains(&orientation) || frame.format != PixelFormat::Bgra8Premul {
        return;
    }
    let w = frame.width as usize;
    let h = frame.height as usize;
    let expected = w.saturating_mul(h).saturating_mul(4);
    if frame.pixels.len() != expected || w == 0 || h == 0 {
        return;
    }

    let swap_dims = matches!(orientation, 5..=8);
    let (dst_w, dst_h) = if swap_dims { (h, w) } else { (w, h) };
    let mut dst = vec![0u8; expected];

    for y in 0..h {
        for x in 0..w {
            let (dx, dy) = map_exif_coord(x, y, w, h, orientation);
            let src_off = (y * w + x) * 4;
            let dst_off = (dy * dst_w + dx) * 4;
            if let (Some(s), Some(d)) = (
                frame.pixels.get(src_off..src_off + 4),
                dst.get_mut(dst_off..dst_off + 4),
            ) {
                d.copy_from_slice(s);
            }
        }
    }

    frame.pixels = dst;
    frame.width = dst_w as u32;
    frame.height = dst_h as u32;
}

fn map_exif_coord(x: usize, y: usize, w: usize, h: usize, orientation: u32) -> (usize, usize) {
    match orientation {
        2 => (w - 1 - x, y),
        3 => (w - 1 - x, h - 1 - y),
        4 => (x, h - 1 - y),
        5 => (y, x),
        6 => (h - 1 - y, x),
        7 => (h - 1 - y, w - 1 - x),
        8 => (y, w - 1 - x),
        _ => (x, y),
    }
}

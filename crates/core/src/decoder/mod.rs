pub mod apng;
pub mod dds_psd;
pub mod extra_formats;
pub mod metadata;
pub mod pixel;
pub mod raw_preview;
pub mod rust_decoders;
pub mod webp_ffi;
pub mod wic;

pub use metadata::ExifSummary;
pub use pixel::{DecodeError, DecodedFrame, DecodedImage, PixelFormat};
pub use wic::WicContext;

use std::sync::Arc;

use self::metadata::parse_exif;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct DecodeOptions {
    pub enable_icc: bool,
    pub request_hdr: bool,
    pub auto_rotate_exif: bool,
    pub monitor_icc: Option<Arc<[u8]>>,
    pub prefer_raw_preview: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            enable_icc: true,
            request_hdr: false,
            auto_rotate_exif: true,
            monitor_icc: None,
            prefer_raw_preview: true,
        }
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum ImageFormat {
    Png,
    Jpeg,
    Webp,
    Jxl,
    Gif,
    Qoi,
    Tga,
    Dds,
    Psd,
    Svg,
    WicNative,
}

pub trait ImageDecoder {
    fn decode(
        &self,
        bytes: &[u8],
        ext_hint: Option<&str>,
        options: DecodeOptions,
        wic: Option<&WicContext>,
    ) -> Result<DecodedImage, DecodeError>;
}

/// Hybrid production decoder combining pure-Rust SIMD, native C `libwebp`, and Windows WIC.
#[derive(Debug, Default, Clone, Copy)]
pub struct HybridDecoder;

impl HybridDecoder {
    #[must_use]
    pub fn detect_format(bytes: &[u8], ext_hint: Option<&str>) -> ImageFormat {
        if let Some(by_magic) = detect_format_by_magic(bytes) {
            return by_magic;
        }
        match ext_hint.map(str::to_ascii_lowercase).as_deref() {
            Some("png") => ImageFormat::Png,
            Some("jpg" | "jpeg" | "jpe" | "jfif") => ImageFormat::Jpeg,
            Some("webp") => ImageFormat::Webp,
            Some("jxl") => ImageFormat::Jxl,
            Some("gif") => ImageFormat::Gif,
            Some("qoi") => ImageFormat::Qoi,
            Some("tga") => ImageFormat::Tga,
            Some("dds") => ImageFormat::Dds,
            Some("psd" | "psb") => ImageFormat::Psd,
            Some("svg" | "svgz") => ImageFormat::Svg,
            _ => ImageFormat::WicNative,
        }
    }
}

fn detect_format_by_magic(bytes: &[u8]) -> Option<ImageFormat> {
    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        return Some(ImageFormat::Png);
    }
    if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
        return Some(ImageFormat::Jpeg);
    }
    if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
        return Some(ImageFormat::Webp);
    }
    if bytes.starts_with(&[0xFF, 0x0A])
        || bytes.starts_with(&[
            0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
        ])
    {
        return Some(ImageFormat::Jxl);
    }
    if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
        return Some(ImageFormat::Gif);
    }
    if bytes.starts_with(b"qoif") {
        return Some(ImageFormat::Qoi);
    }
    if bytes.starts_with(b"DDS ") {
        return Some(ImageFormat::Dds);
    }
    if bytes.starts_with(b"8BPS") {
        return Some(ImageFormat::Psd);
    }
    if looks_like_svg_payload(bytes) {
        return Some(ImageFormat::Svg);
    }
    None
}

fn looks_like_svg_payload(bytes: &[u8]) -> bool {
    let head = bytes.get(..bytes.len().min(512)).unwrap_or(&[]);
    let Ok(text) = std::str::from_utf8(head) else {
        return false;
    };
    let trimmed = text.trim_start_matches('\u{FEFF}').trim_start();
    trimmed.starts_with("<svg") || (trimmed.starts_with("<?xml") && trimmed.contains("<svg"))
}

impl ImageDecoder for HybridDecoder {
    fn decode(
        &self,
        bytes: &[u8],
        ext_hint: Option<&str>,
        options: DecodeOptions,
        wic: Option<&WicContext>,
    ) -> Result<DecodedImage, DecodeError> {
        if bytes.is_empty() {
            return Err(DecodeError::EmptyInput);
        }

        let mut exif = parse_exif(bytes);
        if !options.auto_rotate_exif {
            exif.orientation = 1;
        }
        let mon_icc = if options.enable_icc {
            options.monitor_icc.as_deref()
        } else {
            None
        };

        // Fast-open camera RAW via embedded full-size JPEG preview unless user toggled Full RAW.
        if raw_preview::is_raw_extension(ext_hint) {
            if options.prefer_raw_preview
                && let Ok(img) = raw_preview::decode_raw_embedded_preview(
                    bytes,
                    options.enable_icc,
                    mon_icc,
                    exif.clone(),
                )
            {
                return Ok(img);
            }
            let mut full_exif = exif;
            full_exif.format_details = Some("RAW 完整解碼 (WIC，按 Alt+D 切回極速預覽)".to_owned());
            return decode_via_wic(bytes, options.request_hdr, mon_icc, full_exif, wic);
        }

        let format = Self::detect_format(bytes, ext_hint);
        if options.request_hdr
            && !skip_wic_hdr_for(format, bytes)
            && let Ok(img) = decode_via_wic(bytes, true, None, exif.clone(), wic)
        {
            return Ok(img);
        }

        let primary = dispatch_primary_decoder(format, bytes, options.enable_icc, mon_icc, &exif);
        match primary {
            Some(Ok(img)) => Ok(img),
            Some(Err(primary_err)) => {
                decode_via_wic(bytes, options.request_hdr, mon_icc, exif, wic).or(Err(primary_err))
            }
            None => decode_via_wic(bytes, options.request_hdr, mon_icc, exif, wic),
        }
    }
}

fn skip_wic_hdr_for(format: ImageFormat, bytes: &[u8]) -> bool {
    matches!(
        format,
        ImageFormat::Gif
            | ImageFormat::Webp
            | ImageFormat::Qoi
            | ImageFormat::Tga
            | ImageFormat::Dds
            | ImageFormat::Psd
            | ImageFormat::Svg
    ) || (format == ImageFormat::Png && apng::has_apng_actl(bytes))
}

fn dispatch_primary_decoder(
    format: ImageFormat,
    bytes: &[u8],
    enable_icc: bool,
    mon_icc: Option<&[u8]>,
    exif: &ExifSummary,
) -> Option<Result<DecodedImage, DecodeError>> {
    Some(match format {
        ImageFormat::Png => rust_decoders::decode_png(bytes, enable_icc, mon_icc, exif.clone()),
        ImageFormat::Jpeg => rust_decoders::decode_jpeg(bytes, enable_icc, mon_icc, exif.clone()),
        ImageFormat::Webp => webp_ffi::decode_webp(bytes, enable_icc, mon_icc, exif.clone()),
        ImageFormat::Jxl => rust_decoders::decode_jxl(bytes, enable_icc, mon_icc, exif.clone()),
        ImageFormat::Gif => rust_decoders::decode_gif(bytes, mon_icc, exif.clone()),
        ImageFormat::Qoi => extra_formats::decode_qoi(bytes, mon_icc, exif.clone()),
        ImageFormat::Tga => extra_formats::decode_tga(bytes, mon_icc, exif.clone()),
        ImageFormat::Dds => dds_psd::decode_dds(bytes, mon_icc, exif.clone()),
        ImageFormat::Psd => dds_psd::decode_psd(bytes, mon_icc, exif.clone()),
        ImageFormat::Svg => extra_formats::decode_svg(bytes, mon_icc, exif.clone()),
        ImageFormat::WicNative => return None,
    })
}

fn decode_via_wic(
    bytes: &[u8],
    request_hdr: bool,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
    wic: Option<&WicContext>,
) -> Result<DecodedImage, DecodeError> {
    if let Some(ctx) = wic {
        return ctx.decode_bytes(bytes, request_hdr, monitor_icc, exif);
    }
    let ephemeral = WicContext::new_mta()?;
    ephemeral.decode_bytes(bytes, request_hdr, monitor_icc, exif)
}

pub mod apng;
pub mod pixel;
pub mod rust_decoders;
pub mod webp_ffi;
pub mod wic;

pub use pixel::{DecodeError, DecodedFrame, DecodedImage, ExifSummary, PixelFormat};
pub use wic::WicContext;

use self::pixel::parse_exif;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct DecodeOptions {
    pub enable_icc: bool,
    pub request_hdr: bool,
    pub auto_rotate_exif: bool,
}

impl Default for DecodeOptions {
    fn default() -> Self {
        Self {
            enable_icc: true,
            request_hdr: false,
            auto_rotate_exif: true,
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
        if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
            return ImageFormat::Png;
        }
        if bytes.starts_with(&[0xFF, 0xD8, 0xFF]) {
            return ImageFormat::Jpeg;
        }
        if bytes.len() >= 12 && &bytes[0..4] == b"RIFF" && &bytes[8..12] == b"WEBP" {
            return ImageFormat::Webp;
        }
        if bytes.starts_with(&[0xFF, 0x0A])
            || bytes.starts_with(&[
                0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
            ])
        {
            return ImageFormat::Jxl;
        }
        if bytes.starts_with(b"GIF87a") || bytes.starts_with(b"GIF89a") {
            return ImageFormat::Gif;
        }

        match ext_hint.map(str::to_ascii_lowercase).as_deref() {
            Some("png") => ImageFormat::Png,
            Some("jpg" | "jpeg" | "jpe" | "jfif") => ImageFormat::Jpeg,
            Some("webp") => ImageFormat::Webp,
            Some("jxl") => ImageFormat::Jxl,
            Some("gif") => ImageFormat::Gif,
            _ => ImageFormat::WicNative,
        }
    }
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
        let format = Self::detect_format(bytes, ext_hint);

        // HDR 16-bit float path prefers WIC directly when requested on non-animated inputs.
        let skip_wic_hdr = matches!(format, ImageFormat::Gif | ImageFormat::Webp)
            || (format == ImageFormat::Png && apng::has_apng_actl(bytes));
        if options.request_hdr
            && !skip_wic_hdr
            && let Ok(img) = decode_via_wic(bytes, true, exif.clone(), wic)
        {
            return Ok(img);
        }

        let primary = match format {
            ImageFormat::Png => rust_decoders::decode_png(bytes, options.enable_icc, exif.clone()),
            ImageFormat::Jpeg => {
                rust_decoders::decode_jpeg(bytes, options.enable_icc, exif.clone())
            }
            ImageFormat::Webp => webp_ffi::decode_webp(bytes, options.enable_icc, exif.clone()),
            ImageFormat::Jxl => rust_decoders::decode_jxl(bytes, options.enable_icc, exif.clone()),
            ImageFormat::Gif => rust_decoders::decode_gif(bytes, exif.clone()),
            ImageFormat::WicNative => {
                return decode_via_wic(bytes, options.request_hdr, exif, wic);
            }
        };

        match primary {
            Ok(img) => Ok(img),
            Err(primary_err) => {
                decode_via_wic(bytes, options.request_hdr, exif, wic).or(Err(primary_err))
            }
        }
    }
}

fn decode_via_wic(
    bytes: &[u8],
    request_hdr: bool,
    exif: ExifSummary,
    wic: Option<&WicContext>,
) -> Result<DecodedImage, DecodeError> {
    if let Some(ctx) = wic {
        return ctx.decode_bytes(bytes, request_hdr, exif);
    }
    let ephemeral = WicContext::new_mta()?;
    ephemeral.decode_bytes(bytes, request_hdr, exif)
}

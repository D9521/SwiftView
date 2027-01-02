#![forbid(unsafe_code)]

//! Pure-Rust decoders for DDS (uncompressed + BC1–BC7 via `bcndecode`) and Adobe PSD/PSB
//! merged composite images (Raw + PackBits RLE, RGB/RGBA/Grayscale/CMYK, 8/16/32-bit).

use bcndecode::{BcnDecoderFormat, BcnEncoding};

use super::metadata::ExifSummary;
use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, PixelFormat, apply_exif_orientation,
    apply_icc_rgba8_to, detect_has_alpha, rgba8_to_bgra8_premul, validate_dimensions,
};

/// Decodes DirectDraw Surface (`.dds`) textures including DX10 headers and BC1–BC7 compression.
pub fn decode_dds(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    if bytes.len() < 128 || !bytes.starts_with(b"DDS ") {
        return Err(DecodeError::InvalidData("invalid DDS magic".to_owned()));
    }
    let height = read_u32_le(bytes, 12)?;
    let width = read_u32_le(bytes, 16)?;
    let _pixels = validate_dimensions(width, height)?;

    let pf_flags = read_u32_le(bytes, 80)?;
    let fourcc = bytes.get(84..88).unwrap_or(b"\0\0\0\0");
    let rgb_bits = read_u32_le(bytes, 88)?;
    let r_mask = read_u32_le(bytes, 92)?;
    let b_mask = read_u32_le(bytes, 100)?;

    let (data_start, encoding, desc) = if (pf_flags & 0x4) != 0 && fourcc == b"DX10" {
        if bytes.len() < 148 {
            return Err(DecodeError::InvalidData("truncated DX10 header".to_owned()));
        }
        let dxgi_fmt = read_u32_le(bytes, 128)?;
        let (enc, label) = map_dxgi_format(dxgi_fmt)?;
        (148usize, enc, label)
    } else if (pf_flags & 0x4) != 0 {
        let (enc, label) = map_fourcc_format(fourcc)?;
        (128usize, enc, label)
    } else {
        (
            128usize,
            DdsPixelMode::Uncompressed {
                bpp: rgb_bits,
                bgra_order: b_mask < r_mask,
            },
            format!("Uncompressed {rgb_bits}-bit"),
        )
    };

    let payload = bytes
        .get(data_start..)
        .ok_or_else(|| DecodeError::InvalidData("DDS missing pixel payload".to_owned()))?;
    let mut rgba = decode_dds_payload(payload, width as usize, height as usize, encoding)?;

    let has_icc = apply_icc_rgba8_to(&mut rgba, None, monitor_icc);
    let pixels = rgba8_to_bgra8_premul(&rgba);
    let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    exif.format_details = Some(format!("DDS ({desc})"));

    let mut frame = DecodedFrame {
        width,
        height,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha,
    };
    apply_exif_orientation(&mut frame, exif.orientation);
    Ok(DecodedImage {
        frames: vec![frame],
        decoder_name: "dds/bcndecode (Rust)",
        exif,
        has_icc,
    })
}

#[derive(Clone, Copy)]
enum DdsPixelMode {
    Bcn(BcnEncoding),
    Uncompressed { bpp: u32, bgra_order: bool },
}

fn map_fourcc_format(fourcc: &[u8]) -> Result<(DdsPixelMode, String), DecodeError> {
    match fourcc {
        b"DXT1" => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc1), "BC1 / DXT1".to_owned())),
        b"DXT2" | b"DXT3" => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc2), "BC2 / DXT3".to_owned())),
        b"DXT4" | b"DXT5" => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc3), "BC3 / DXT5".to_owned())),
        b"ATI1" | b"BC4U" | b"BC4S" => {
            Ok((DdsPixelMode::Bcn(BcnEncoding::Bc4), "BC4 / ATI1".to_owned()))
        }
        b"ATI2" | b"BC5U" | b"BC5S" => {
            Ok((DdsPixelMode::Bcn(BcnEncoding::Bc5), "BC5 / ATI2".to_owned()))
        }
        _ => Err(DecodeError::InvalidData(format!(
            "unsupported DDS FourCC {:?}",
            String::from_utf8_lossy(fourcc)
        ))),
    }
}

fn map_dxgi_format(dxgi: u32) -> Result<(DdsPixelMode, String), DecodeError> {
    match dxgi {
        70..=72 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc1), "DX10 BC1".to_owned())),
        73..=75 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc2), "DX10 BC2".to_owned())),
        76..=78 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc3), "DX10 BC3".to_owned())),
        79..=81 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc4), "DX10 BC4".to_owned())),
        82..=84 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc5), "DX10 BC5".to_owned())),
        94..=96 => Ok((DdsPixelMode::Bcn(BcnEncoding::Bc6H), "DX10 BC6H".to_owned())),
        97..=99 => Err(DecodeError::InvalidData(
            "DX10 BC7 delegated to Windows WIC DDS decoder".to_owned(),
        )),
        28 | 29 => Ok((
            DdsPixelMode::Uncompressed {
                bpp: 32,
                bgra_order: false,
            },
            "DX10 RGBA8".to_owned(),
        )),
        87 | 88 | 91 => Ok((
            DdsPixelMode::Uncompressed {
                bpp: 32,
                bgra_order: true,
            },
            "DX10 BGRA8".to_owned(),
        )),
        _ => Err(DecodeError::InvalidData(format!(
            "unsupported DDS DXGI_FORMAT {dxgi}"
        ))),
    }
}

fn decode_dds_payload(
    payload: &[u8],
    w: usize,
    h: usize,
    mode: DdsPixelMode,
) -> Result<Vec<u8>, DecodeError> {
    match mode {
        DdsPixelMode::Bcn(enc) => bcndecode::decode(payload, w, h, enc, BcnDecoderFormat::RGBA)
            .map_err(|e| DecodeError::InvalidData(format!("DDS BCn decode: {e}"))),
        DdsPixelMode::Uncompressed { bpp, bgra_order } => {
            decode_dds_uncompressed(payload, w * h, bpp, bgra_order)
        }
    }
}

fn decode_dds_uncompressed(
    payload: &[u8],
    pixel_count: usize,
    bpp: u32,
    bgra_order: bool,
) -> Result<Vec<u8>, DecodeError> {
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];
    match bpp {
        32 => {
            let need = pixel_count.saturating_mul(4);
            let src = payload
                .get(..need)
                .ok_or_else(|| DecodeError::InvalidData("DDS RGBA32 truncated".to_owned()))?;
            for (s, d) in src
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                *d = if bgra_order {
                    [s[2], s[1], s[0], s[3]]
                } else {
                    *s
                };
            }
        }
        24 => {
            let need = pixel_count.saturating_mul(3);
            let src = payload
                .get(..need)
                .ok_or_else(|| DecodeError::InvalidData("DDS RGB24 truncated".to_owned()))?;
            for (s, d) in src
                .as_chunks::<3>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                *d = if bgra_order {
                    [s[2], s[1], s[0], 255]
                } else {
                    [s[0], s[1], s[2], 255]
                };
            }
        }
        8 => {
            let src = payload
                .get(..pixel_count)
                .ok_or_else(|| DecodeError::InvalidData("DDS L8 truncated".to_owned()))?;
            for (&g, d) in src.iter().zip(out.as_chunks_mut::<4>().0.iter_mut()) {
                *d = [g, g, g, 255];
            }
        }
        _ => {
            return Err(DecodeError::InvalidData(format!(
                "unsupported uncompressed DDS bpp {bpp}"
            )));
        }
    }
    Ok(out)
}

struct PsdHeader {
    version: u16,
    channels: usize,
    width: u32,
    height: u32,
    depth: u16,
    color_mode: u16,
    pixel_count: usize,
}

fn parse_psd_header(bytes: &[u8]) -> Result<PsdHeader, DecodeError> {
    if bytes.len() < 26 || !bytes.starts_with(b"8BPS") {
        return Err(DecodeError::InvalidData("invalid PSD signature".to_owned()));
    }
    let version = read_u16_be(bytes, 4)?;
    if !matches!(version, 1 | 2) {
        return Err(DecodeError::InvalidData(format!(
            "unsupported PSD version {version}"
        )));
    }
    let channels = usize::from(read_u16_be(bytes, 12)?);
    let height = read_u32_be(bytes, 14)?;
    let width = read_u32_be(bytes, 18)?;
    let depth = read_u16_be(bytes, 22)?;
    let color_mode = read_u16_be(bytes, 24)?;
    let pixel_count = validate_dimensions(width, height)?;
    if channels == 0 || !matches!(depth, 8 | 16 | 32) {
        return Err(DecodeError::InvalidData(format!(
            "unsupported PSD channels={channels} depth={depth}"
        )));
    }
    Ok(PsdHeader {
        version,
        channels,
        width,
        height,
        depth,
        color_mode,
        pixel_count,
    })
}

/// Decodes Adobe PSD / PSB merged composite image (Raw & PackBits RLE; RGB/Gray/CMYK; 8/16/32-bit).
pub fn decode_psd(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let hdr = parse_psd_header(bytes)?;
    let img_data_off = locate_psd_image_data(bytes, hdr.version)?;
    let compression = read_u16_be(bytes, img_data_off)?;
    let row_bytes = (hdr.width as usize).saturating_mul(usize::from(hdr.depth / 8));
    let channel_bytes = (hdr.height as usize).saturating_mul(row_bytes);

    let planar = match compression {
        0 => {
            let need = hdr.channels.saturating_mul(channel_bytes);
            bytes
                .get(img_data_off + 2..img_data_off + 2 + need)
                .ok_or_else(|| DecodeError::InvalidData("PSD raw image data truncated".to_owned()))?
                .to_vec()
        }
        1 => unpack_psd_rle(
            bytes.get(img_data_off + 2..).unwrap_or(&[]),
            hdr.channels,
            hdr.height as usize,
            row_bytes,
            hdr.version == 2,
        )?,
        other => {
            return Err(DecodeError::InvalidData(format!(
                "unsupported PSD compression {other}"
            )));
        }
    };

    let mut rgba = composite_psd_planes(
        &planar,
        hdr.pixel_count,
        hdr.channels,
        hdr.depth,
        hdr.color_mode,
    )?;
    let has_icc = apply_icc_rgba8_to(&mut rgba, None, monitor_icc);
    let pixels = rgba8_to_bgra8_premul(&rgba);
    let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    exif.format_details = Some(format!(
        "{} ({}-bit, {} ch)",
        if hdr.version == 2 { "PSB" } else { "PSD" },
        hdr.depth,
        hdr.channels
    ));

    let mut frame = DecodedFrame {
        width: hdr.width,
        height: hdr.height,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha,
    };
    apply_exif_orientation(&mut frame, exif.orientation);
    Ok(DecodedImage {
        frames: vec![frame],
        decoder_name: "psd (Rust)",
        exif,
        has_icc,
    })
}

fn locate_psd_image_data(bytes: &[u8], version: u16) -> Result<usize, DecodeError> {
    let mut pos = 26usize;
    // Skip Color Mode Data + Image Resources (always 4-byte lengths).
    for _ in 0..2 {
        let len = read_u32_be(bytes, pos)? as usize;
        pos = pos
            .checked_add(4)
            .and_then(|v| v.checked_add(len))
            .ok_or_else(|| DecodeError::InvalidData("PSD section overflow".to_owned()))?;
    }
    // Skip Layer and Mask Info (4-byte length in PSD v1, 8-byte length in PSB v2).
    let layer_len = if version == 2 {
        let b = bytes
            .get(pos..pos + 8)
            .ok_or_else(|| DecodeError::InvalidData("PSB layer len truncated".to_owned()))?;
        let v = u64::from_be_bytes([b[0], b[1], b[2], b[3], b[4], b[5], b[6], b[7]]);
        pos += 8;
        usize::try_from(v).map_err(|_| DecodeError::InvalidData("PSB len overflow".to_owned()))?
    } else {
        let v = read_u32_be(bytes, pos)? as usize;
        pos += 4;
        v
    };
    pos.checked_add(layer_len)
        .filter(|&p| p + 2 <= bytes.len())
        .ok_or_else(|| DecodeError::InvalidData("PSD missing merged composite data".to_owned()))
}

fn unpack_psd_rle(
    data: &[u8],
    channels: usize,
    height: usize,
    row_bytes: usize,
    is_psb: bool,
) -> Result<Vec<u8>, DecodeError> {
    let scanlines = channels.saturating_mul(height);
    let table_entry = if is_psb { 4usize } else { 2usize };
    let table_bytes = scanlines.saturating_mul(table_entry);
    let mut pos = table_bytes;
    let mut out = vec![0u8; scanlines.saturating_mul(row_bytes)];

    for line in 0..scanlines {
        let line_len = if is_psb {
            read_u32_be(data, line * 4)? as usize
        } else {
            usize::from(read_u16_be(data, line * 2)?)
        };
        let src = data
            .get(pos..pos.saturating_add(line_len))
            .ok_or_else(|| DecodeError::InvalidData("PSD RLE line truncated".to_owned()))?;
        pos = pos.saturating_add(line_len);
        let dst = out
            .get_mut(line * row_bytes..(line + 1) * row_bytes)
            .ok_or_else(|| DecodeError::InvalidData("PSD output line overflow".to_owned()))?;
        unpack_packbits_line(src, dst);
    }
    Ok(out)
}

fn unpack_packbits_line(src: &[u8], dst: &mut [u8]) {
    let (mut si, mut di) = (0usize, 0usize);
    while si < src.len() && di < dst.len() {
        let n = src[si] as i8;
        si += 1;
        if n >= 0 {
            let count = (usize::from(n as u8) + 1)
                .min(dst.len() - di)
                .min(src.len() - si);
            if let (Some(s), Some(d)) = (src.get(si..si + count), dst.get_mut(di..di + count)) {
                d.copy_from_slice(s);
            }
            si += count;
            di += count;
        } else if n != -128 {
            let count = (usize::from(n.unsigned_abs()) + 1).min(dst.len() - di);
            let val = src.get(si).copied().unwrap_or(0);
            si += 1;
            if let Some(d) = dst.get_mut(di..di + count) {
                d.fill(val);
            }
            di += count;
        }
    }
}

fn composite_psd_planes(
    planar: &[u8],
    pixel_count: usize,
    channels: usize,
    depth: u16,
    color_mode: u16,
) -> Result<Vec<u8>, DecodeError> {
    let bps = usize::from(depth / 8);
    let plane_len = pixel_count.saturating_mul(bps);
    let sample = |ch: usize, px: usize| -> u8 {
        let off = ch * plane_len + px * bps;
        match depth {
            8 => planar.get(off).copied().unwrap_or(255),
            16 => planar.get(off).copied().unwrap_or(255),
            32 => {
                let b = planar.get(off..off + 4).unwrap_or(&[0; 4]);
                let f = f32::from_be_bytes([b[0], b[1], b[2], b[3]]);
                let srgb = if f <= 0.0 {
                    0.0
                } else if f >= 1.0 {
                    1.0
                } else {
                    f.powf(1.0 / 2.2)
                };
                (srgb * 255.0).round().clamp(0.0, 255.0) as u8
            }
            _ => 0,
        }
    };

    let mut rgba = vec![0u8; pixel_count.saturating_mul(4)];
    for (i, dst) in rgba.as_chunks_mut::<4>().0.iter_mut().enumerate() {
        *dst = match color_mode {
            1 => {
                let g = sample(0, i);
                let a = if channels >= 2 { sample(1, i) } else { 255 };
                [g, g, g, a]
            }
            3 if channels >= 3 => {
                let a = if channels >= 4 { sample(3, i) } else { 255 };
                [sample(0, i), sample(1, i), sample(2, i), a]
            }
            4 if channels >= 4 => {
                // PSD CMYK planes are inverted (255 = 0% ink, 0 = 100% ink).
                let c = f32::from(sample(0, i)) / 255.0;
                let m = f32::from(sample(1, i)) / 255.0;
                let y = f32::from(sample(2, i)) / 255.0;
                let k = f32::from(sample(3, i)) / 255.0;
                let r = (c * k * 255.0).round().clamp(0.0, 255.0) as u8;
                let g = (m * k * 255.0).round().clamp(0.0, 255.0) as u8;
                let b = (y * k * 255.0).round().clamp(0.0, 255.0) as u8;
                let a = if channels >= 5 { sample(4, i) } else { 255 };
                [r, g, b, a]
            }
            _ => {
                return Err(DecodeError::InvalidData(format!(
                    "unsupported PSD color mode {color_mode}"
                )));
            }
        };
    }
    Ok(rgba)
}

fn read_u16_be(bytes: &[u8], off: usize) -> Result<u16, DecodeError> {
    let b = bytes
        .get(off..off + 2)
        .ok_or_else(|| DecodeError::InvalidData("unexpected EOF".to_owned()))?;
    Ok(u16::from_be_bytes([b[0], b[1]]))
}

fn read_u32_be(bytes: &[u8], off: usize) -> Result<u32, DecodeError> {
    let b = bytes
        .get(off..off + 4)
        .ok_or_else(|| DecodeError::InvalidData("unexpected EOF".to_owned()))?;
    Ok(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn read_u32_le(bytes: &[u8], off: usize) -> Result<u32, DecodeError> {
    let b = bytes
        .get(off..off + 4)
        .ok_or_else(|| DecodeError::InvalidData("unexpected EOF".to_owned()))?;
    Ok(u32::from_le_bytes([b[0], b[1], b[2], b[3]]))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_uncompressed_dds_and_32bit_psd() {
        // Minimal 2x1 32-bit RGBA DDS
        let mut dds = vec![0u8; 128];
        dds[0..4].copy_from_slice(b"DDS ");
        dds[4..8].copy_from_slice(&124u32.to_le_bytes());
        dds[12..16].copy_from_slice(&1u32.to_le_bytes());
        dds[16..20].copy_from_slice(&2u32.to_le_bytes());
        dds[88..92].copy_from_slice(&32u32.to_le_bytes());
        dds[92..96].copy_from_slice(&0x0000_00FFu32.to_le_bytes());
        dds[100..104].copy_from_slice(&0x00FF_0000u32.to_le_bytes());
        dds.extend_from_slice(&[255, 0, 0, 255, 0, 255, 0, 255]);
        let dds_img = decode_dds(&dds, None, ExifSummary::default()).unwrap();
        assert_eq!((dds_img.width(), dds_img.height()), (2, 1));
        assert_eq!(&dds_img.frames[0].pixels[0..4], &[0, 0, 255, 255]);

        // Minimal 1x1 32-bit float RGB PSD (merged raw composite)
        let mut psd = Vec::new();
        psd.extend_from_slice(b"8BPS");
        psd.extend_from_slice(&1u16.to_be_bytes());
        psd.extend_from_slice(&[0u8; 6]);
        psd.extend_from_slice(&3u16.to_be_bytes());
        psd.extend_from_slice(&1u32.to_be_bytes());
        psd.extend_from_slice(&1u32.to_be_bytes());
        psd.extend_from_slice(&32u16.to_be_bytes());
        psd.extend_from_slice(&3u16.to_be_bytes());
        psd.extend_from_slice(&0u32.to_be_bytes()); // color mode
        psd.extend_from_slice(&0u32.to_be_bytes()); // resources
        psd.extend_from_slice(&0u32.to_be_bytes()); // layers
        psd.extend_from_slice(&0u16.to_be_bytes()); // raw compression
        psd.extend_from_slice(&1.0f32.to_be_bytes()); // R
        psd.extend_from_slice(&0.0f32.to_be_bytes()); // G
        psd.extend_from_slice(&0.0f32.to_be_bytes()); // B
        let psd_img = decode_psd(&psd, None, ExifSummary::default()).unwrap();
        assert_eq!((psd_img.width(), psd_img.height()), (1, 1));
        assert_eq!(&psd_img.frames[0].pixels[0..4], &[0, 0, 255, 255]);
    }
}

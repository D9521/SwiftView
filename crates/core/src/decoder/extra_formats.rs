#![forbid(unsafe_code)]

//! Pure-Rust decoders for QOI, TGA, and vector SVG/SVGZ (via lightweight `resvg`).

use super::metadata::ExifSummary;
use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, PixelFormat, apply_exif_orientation,
    apply_icc_rgba8_to, detect_has_alpha, rgba8_to_bgra8_premul, validate_dimensions,
};

const MAX_SVG_RENDER_DIM: u32 = 4096;
const MIN_SVG_CRISP_DIM: f32 = 1024.0;

/// Decodes a QOI (Quite OK Image) payload per the official QOI specification.
pub fn decode_qoi(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    if bytes.len() < 22 || !bytes.starts_with(b"qoif") {
        return Err(DecodeError::InvalidData("invalid QOI header".to_owned()));
    }
    let width = u32::from_be_bytes([bytes[4], bytes[5], bytes[6], bytes[7]]);
    let height = u32::from_be_bytes([bytes[8], bytes[9], bytes[10], bytes[11]]);
    let channels = bytes[12];
    if !matches!(channels, 3 | 4) {
        return Err(DecodeError::InvalidData(
            "invalid QOI channel count".to_owned(),
        ));
    }
    let pixel_count = validate_dimensions(width, height)?;
    let mut rgba = vec![0u8; pixel_count.saturating_mul(4)];
    decode_qoi_stream(bytes.get(14..bytes.len() - 8).unwrap_or(&[]), &mut rgba);

    let has_icc = apply_icc_rgba8_to(&mut rgba, None, monitor_icc);
    let pixels = rgba8_to_bgra8_premul(&rgba);
    let has_alpha = channels == 4 && detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    exif.format_details = Some(format!("QOI ({channels} ch)"));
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
        decoder_name: "qoi (Rust)",
        exif,
        has_icc,
    })
}

fn decode_qoi_stream(stream: &[u8], rgba: &mut [u8]) {
    let mut index = [[0u8; 4]; 64];
    let mut px = [0u8, 0u8, 0u8, 255u8];
    let mut pos = 0usize;
    let mut run = 0usize;

    for dst in rgba.as_chunks_mut::<4>().0 {
        if run > 0 {
            run -= 1;
            *dst = px;
            continue;
        }
        let Some(&b1) = stream.get(pos) else {
            *dst = px;
            continue;
        };
        pos += 1;
        if b1 == 0xFE {
            if let Some(rgb) = stream.get(pos..pos + 3) {
                px[0] = rgb[0];
                px[1] = rgb[1];
                px[2] = rgb[2];
                pos += 3;
            }
        } else if b1 == 0xFF {
            if let Some(c) = stream.get(pos..pos + 4) {
                px = [c[0], c[1], c[2], c[3]];
                pos += 4;
            }
        } else {
            match b1 & 0xC0 {
                0x00 => px = index[(b1 & 0x3F) as usize],
                0x40 => {
                    px[0] = px[0].wrapping_add(((b1 >> 4) & 3).wrapping_sub(2));
                    px[1] = px[1].wrapping_add(((b1 >> 2) & 3).wrapping_sub(2));
                    px[2] = px[2].wrapping_add((b1 & 3).wrapping_sub(2));
                }
                0x80 => {
                    if let Some(&b2) = stream.get(pos) {
                        pos += 1;
                        let vg = (b1 & 0x3F).wrapping_sub(32);
                        let dr = vg.wrapping_add(((b2 >> 4) & 0x0F).wrapping_sub(8));
                        let db = vg.wrapping_add((b2 & 0x0F).wrapping_sub(8));
                        px[0] = px[0].wrapping_add(dr);
                        px[1] = px[1].wrapping_add(vg);
                        px[2] = px[2].wrapping_add(db);
                    }
                }
                _ => run = (b1 & 0x3F) as usize,
            }
        }
        let hash = (usize::from(px[0]) * 3
            + usize::from(px[1]) * 5
            + usize::from(px[2]) * 7
            + usize::from(px[3]) * 11)
            & 63;
        index[hash] = px;
        *dst = px;
    }
}

struct TgaHeader {
    width: u32,
    height: u32,
    bpp: usize,
    bytes_per_px: usize,
    pixel_count: usize,
    is_rle: bool,
    base_type: u8,
    top_down: bool,
    cmap_start: usize,
    data_start: usize,
    cmap_entry_bytes: usize,
}

fn parse_tga_header(bytes: &[u8]) -> Result<TgaHeader, DecodeError> {
    if bytes.len() < 18 {
        return Err(DecodeError::InvalidData("TGA header too short".to_owned()));
    }
    let id_len = usize::from(bytes[0]);
    let color_map_type = bytes[1];
    let image_type = bytes[2];
    let cmap_len = usize::from(u16::from_le_bytes([bytes[5], bytes[6]]));
    let cmap_bpp = usize::from(bytes[7]);
    let width = u32::from(u16::from_le_bytes([bytes[12], bytes[13]]));
    let height = u32::from(u16::from_le_bytes([bytes[14], bytes[15]]));
    let bpp = usize::from(bytes[16]);
    let descriptor = bytes[17];

    let pixel_count = validate_dimensions(width, height)?;
    let bytes_per_px = match bpp {
        8 => 1,
        15 | 16 => 2,
        24 => 3,
        32 => 4,
        _ => {
            return Err(DecodeError::InvalidData(format!(
                "unsupported TGA bpp {bpp}"
            )));
        }
    };
    let is_rle = matches!(image_type, 9..=11);
    let base_type = if is_rle { image_type - 8 } else { image_type };
    if !matches!(base_type, 1..=3) {
        return Err(DecodeError::InvalidData(format!(
            "unsupported TGA image type {image_type}"
        )));
    }
    let cmap_entry_bytes = cmap_bpp.div_ceil(8);
    let cmap_start = 18usize.saturating_add(id_len);
    let cmap_bytes = if color_map_type == 1 {
        cmap_len.saturating_mul(cmap_entry_bytes)
    } else {
        0
    };
    Ok(TgaHeader {
        width,
        height,
        bpp,
        bytes_per_px,
        pixel_count,
        is_rle,
        base_type,
        top_down: (descriptor & 0x20) != 0,
        cmap_start,
        data_start: cmap_start.saturating_add(cmap_bytes),
        cmap_entry_bytes,
    })
}

/// Decodes Truevision TGA (uncompressed & RLE, TrueColor 24/32, Grayscale 8, Color-mapped).
pub fn decode_tga(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let hdr = parse_tga_header(bytes)?;
    let cmap_slice = bytes.get(hdr.cmap_start..hdr.data_start).unwrap_or(&[]);
    let data = bytes
        .get(hdr.data_start..)
        .ok_or_else(|| DecodeError::InvalidData("TGA truncated pixel data".to_owned()))?;

    let raw = if hdr.is_rle {
        unpack_tga_rle(data, hdr.pixel_count, hdr.bytes_per_px)?
    } else {
        let need = hdr.pixel_count.saturating_mul(hdr.bytes_per_px);
        data.get(..need)
            .ok_or_else(|| DecodeError::InvalidData("TGA raw data truncated".to_owned()))?
            .to_vec()
    };

    let mut rgba = tga_raw_to_rgba(
        &raw,
        hdr.width as usize,
        hdr.height as usize,
        TgaLayout {
            base_type: hdr.base_type,
            bytes_per_px: hdr.bytes_per_px,
            top_down: hdr.top_down,
            cmap: cmap_slice,
            cmap_entry_bytes: hdr.cmap_entry_bytes,
        },
    );

    let has_icc = apply_icc_rgba8_to(&mut rgba, None, monitor_icc);
    let pixels = rgba8_to_bgra8_premul(&rgba);
    let has_alpha = hdr.bpp == 32 && detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    exif.format_details = Some(format!(
        "TGA ({}-bit{})",
        hdr.bpp,
        if hdr.is_rle { ", RLE" } else { "" }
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
        decoder_name: "tga (Rust)",
        exif,
        has_icc,
    })
}

struct TgaLayout<'a> {
    base_type: u8,
    bytes_per_px: usize,
    top_down: bool,
    cmap: &'a [u8],
    cmap_entry_bytes: usize,
}

fn unpack_tga_rle(
    data: &[u8],
    pixel_count: usize,
    bytes_per_px: usize,
) -> Result<Vec<u8>, DecodeError> {
    let mut out = Vec::with_capacity(pixel_count.saturating_mul(bytes_per_px));
    let mut pos = 0usize;
    let mut decoded = 0usize;
    while decoded < pixel_count {
        let &hdr = data
            .get(pos)
            .ok_or_else(|| DecodeError::InvalidData("TGA RLE truncated".to_owned()))?;
        pos += 1;
        let run_len = usize::from(hdr & 0x7F) + 1;
        if (hdr & 0x80) != 0 {
            let px = data
                .get(pos..pos + bytes_per_px)
                .ok_or_else(|| DecodeError::InvalidData("TGA RLE packet truncated".to_owned()))?;
            pos += bytes_per_px;
            for _ in 0..run_len.min(pixel_count - decoded) {
                out.extend_from_slice(px);
                decoded += 1;
            }
        } else {
            let count = run_len.min(pixel_count - decoded);
            let byte_len = count.saturating_mul(bytes_per_px);
            let slice = data
                .get(pos..pos + byte_len)
                .ok_or_else(|| DecodeError::InvalidData("TGA RLE raw truncated".to_owned()))?;
            pos += run_len.saturating_mul(bytes_per_px);
            out.extend_from_slice(slice);
            decoded += count;
        }
    }
    Ok(out)
}

fn tga_raw_to_rgba(raw: &[u8], w: usize, h: usize, cfg: TgaLayout<'_>) -> Vec<u8> {
    let mut rgba = vec![0u8; w.saturating_mul(h).saturating_mul(4)];
    for sy in 0..h {
        let dy = if cfg.top_down { sy } else { h - 1 - sy };
        for x in 0..w {
            let s_off = (sy * w + x) * cfg.bytes_per_px;
            let px = raw.get(s_off..s_off + cfg.bytes_per_px).unwrap_or(&[]);
            let color = decode_tga_pixel(px, &cfg);
            let d_off = (dy * w + x) * 4;
            if let Some(dst) = rgba.get_mut(d_off..d_off + 4) {
                dst.copy_from_slice(&color);
            }
        }
    }
    rgba
}

fn decode_tga_pixel(px: &[u8], cfg: &TgaLayout<'_>) -> [u8; 4] {
    if cfg.base_type == 3 {
        let g = px.first().copied().unwrap_or(0);
        return [g, g, g, 255];
    }
    if cfg.base_type == 1 {
        let idx = usize::from(px.first().copied().unwrap_or(0));
        let off = idx.saturating_mul(cfg.cmap_entry_bytes);
        let entry = cfg.cmap.get(off..off + cfg.cmap_entry_bytes).unwrap_or(&[]);
        return tga_bgr_to_rgba(entry);
    }
    tga_bgr_to_rgba(px)
}

fn tga_bgr_to_rgba(px: &[u8]) -> [u8; 4] {
    match px.len() {
        4 => [px[2], px[1], px[0], px[3]],
        3 => [px[2], px[1], px[0], 255],
        2 => {
            let v = u16::from_le_bytes([px[0], px[1]]);
            let r = (((v >> 10) & 0x1F) * 255 / 31) as u8;
            let g = (((v >> 5) & 0x1F) * 255 / 31) as u8;
            let b = ((v & 0x1F) * 255 / 31) as u8;
            [r, g, b, 255]
        }
        1 => [px[0], px[0], px[0], 255],
        _ => [0, 0, 0, 255],
    }
}

/// Renders an SVG or SVGZ vector graphic to crisp BGRA8 pixels via lightweight `resvg`.
pub fn decode_svg(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let opts = resvg::usvg::Options::default();
    let resolvers = resvg::usvg::Resolvers::default();
    let tree = resvg::usvg::Tree::from_data(bytes, &opts, &resolvers)
        .map_err(|e| DecodeError::InvalidData(format!("SVG parse: {e}")))?;
    let size = tree.size();
    let src_w = size.width().max(1.0);
    let src_h = size.height().max(1.0);

    // Upscale tiny vector icons smoothly to crisp high-DPI size while clamping giant canvases.
    let max_side = src_w.max(src_h);
    let scale = if max_side < MIN_SVG_CRISP_DIM {
        (MIN_SVG_CRISP_DIM / max_side).min(8.0)
    } else if max_side > MAX_SVG_RENDER_DIM as f32 {
        (MAX_SVG_RENDER_DIM as f32) / max_side
    } else {
        1.0
    };

    let dst_w = ((src_w * scale).round() as u32).clamp(1, MAX_SVG_RENDER_DIM);
    let dst_h = ((src_h * scale).round() as u32).clamp(1, MAX_SVG_RENDER_DIM);
    let _pixels = validate_dimensions(dst_w, dst_h)?;

    let mut pixmap =
        resvg::tiny_skia::Pixmap::new(dst_w, dst_h).ok_or(DecodeError::DimensionsTooLarge {
            width: dst_w,
            height: dst_h,
        })?;
    let transform =
        resvg::tiny_skia::Transform::from_scale((dst_w as f32) / src_w, (dst_h as f32) / src_h);
    resvg::render(&tree, transform, &mut pixmap.as_mut());

    let (bgra, has_icc) = convert_premul_rgba_to_bgra(pixmap.data(), monitor_icc);
    let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &bgra);
    exif.format_details = Some(format!(
        "SVG 向量 ({:.0}×{:.0} → {dst_w}×{dst_h})",
        src_w, src_h
    ));

    Ok(DecodedImage {
        frames: vec![DecodedFrame {
            width: dst_w,
            height: dst_h,
            format: PixelFormat::Bgra8Premul,
            pixels: bgra,
            delay_ms: 0,
            has_alpha,
        }],
        decoder_name: "resvg (Rust)",
        exif,
        has_icc,
    })
}

fn convert_premul_rgba_to_bgra(
    raw_premul_rgba: &[u8],
    monitor_icc: Option<&[u8]>,
) -> (Vec<u8>, bool) {
    if let Some(mon_icc) = monitor_icc {
        let mut straight_rgba = unpremul_rgba(raw_premul_rgba);
        let applied = apply_icc_rgba8_to(&mut straight_rgba, None, Some(mon_icc));
        return (rgba8_to_bgra8_premul(&straight_rgba), applied);
    }
    let mut bgra = vec![0u8; raw_premul_rgba.len()];
    for (src, dst) in raw_premul_rgba
        .as_chunks::<4>()
        .0
        .iter()
        .zip(bgra.as_chunks_mut::<4>().0.iter_mut())
    {
        *dst = [src[2], src[1], src[0], src[3]];
    }
    (bgra, false)
}

fn unpremul_rgba(src: &[u8]) -> Vec<u8> {
    let mut out = vec![0u8; src.len()];
    for (s, d) in src
        .as_chunks::<4>()
        .0
        .iter()
        .zip(out.as_chunks_mut::<4>().0.iter_mut())
    {
        let a = s[3];
        if a == 0 || a == 255 {
            *d = *s;
        } else {
            let af = f32::from(a) / 255.0;
            d[0] = (f32::from(s[0]) / af).round().clamp(0.0, 255.0) as u8;
            d[1] = (f32::from(s[1]) / af).round().clamp(0.0, 255.0) as u8;
            d[2] = (f32::from(s[2]) / af).round().clamp(0.0, 255.0) as u8;
            d[3] = a;
        }
    }
    out
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_qoi_tga_and_svg_cleanly() {
        // Minimal 2x1 QOI: red pixel + blue pixel
        let mut qoi = Vec::new();
        qoi.extend_from_slice(b"qoif");
        qoi.extend_from_slice(&2u32.to_be_bytes());
        qoi.extend_from_slice(&1u32.to_be_bytes());
        qoi.push(4);
        qoi.push(0);
        qoi.extend_from_slice(&[0xFF, 255, 0, 0, 255, 0xFF, 0, 0, 255, 255]);
        qoi.extend_from_slice(&[0, 0, 0, 0, 0, 0, 0, 1]);
        let img = decode_qoi(&qoi, None, ExifSummary::default()).unwrap();
        assert_eq!((img.width(), img.height()), (2, 1));
        assert_eq!(&img.frames[0].pixels[0..4], &[0, 0, 255, 255]);

        // Minimal 2x1 uncompressed 24-bit top-down TGA
        let mut tga = vec![0u8; 18];
        tga[2] = 2;
        tga[12..14].copy_from_slice(&2u16.to_le_bytes());
        tga[14..16].copy_from_slice(&1u16.to_le_bytes());
        tga[16] = 24;
        tga[17] = 0x20;
        tga.extend_from_slice(&[0, 255, 0, 255, 0, 0]);
        let tga_img = decode_tga(&tga, None, ExifSummary::default()).unwrap();
        assert_eq!((tga_img.width(), tga_img.height()), (2, 1));
        assert_eq!(&tga_img.frames[0].pixels[0..4], &[0, 255, 0, 255]);

        // Minimal SVG vector
        let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="120" height="80"><rect width="120" height="80" fill="#ff0000"/></svg>"##;
        let svg_img = decode_svg(svg, None, ExifSummary::default()).unwrap();
        assert!(svg_img.width() >= 120);
        assert!(svg_img.height() >= 80);
    }
}

#![forbid(unsafe_code)]

use std::io::Cursor;

use png::{BlendOp, ColorType, DisposeOp, FrameControl, Reader};

use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, ExifSummary, MAX_ANIMATION_BYTES,
    MAX_ANIMATION_FRAMES, PixelFormat, apply_exif_orientation, apply_icc_rgb8_to,
    apply_icc_rgba8_to, detect_has_alpha, rgba8_to_bgra8_premul, validate_dimensions,
};

const PNG_SIG: &[u8; 8] = &[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A];

/// Lightweight pre-scan returning `true` when `bytes` is a multi-frame APNG (`acTL` with
/// `num_frames > 1` appearing before `IDAT`).
#[must_use]
pub fn has_apng_actl(bytes: &[u8]) -> bool {
    if !bytes.starts_with(PNG_SIG) {
        return false;
    }
    let mut offset = 8usize;
    while let Some(header) = bytes.get(offset..offset.saturating_add(8)) {
        let len = u32::from_be_bytes([header[0], header[1], header[2], header[3]]) as usize;
        let chunk_type = &header[4..8];
        let data_start = offset + 8;
        let Some(next_offset) = data_start.checked_add(len).and_then(|v| v.checked_add(4)) else {
            return false;
        };
        if chunk_type == b"acTL" && len == 8 {
            return bytes
                .get(data_start..data_start + 4)
                .is_some_and(|b| u32::from_be_bytes([b[0], b[1], b[2], b[3]]) > 1);
        }
        if chunk_type == b"IDAT" || chunk_type == b"IEND" {
            return false;
        }
        offset = next_offset;
    }
    false
}

#[derive(Clone, Copy)]
struct IccPair<'a> {
    src: Option<&'a [u8]>,
    dst: Option<&'a [u8]>,
}

/// Decodes and composites all frames of an Animated PNG (APNG) respecting sub-frame offsets,
/// `DisposeOp`, `BlendOp`, ICC color management, EXIF orientation, and hard memory/frame caps.
pub fn decode_apng(
    mut reader: Reader<Cursor<&[u8]>>,
    num_frames: u32,
    icc_profile: Option<&[u8]>,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let canvas_w = reader.info().width;
    let canvas_h = reader.info().height;
    let pixel_count = validate_dimensions(canvas_w, canvas_h)?;
    let canvas_bytes = pixel_count
        .checked_mul(4)
        .ok_or(DecodeError::DimensionsTooLarge {
            width: canvas_w,
            height: canvas_h,
        })?;

    // Per APNG spec, if no `fcTL` precedes `IDAT`, `IDAT` is a fallback static image not part
    // of the animation sequence; advance past it to the first animated `fcTL`.
    if reader.info().frame_control().is_none() {
        let _fc = reader
            .next_frame_info()
            .map_err(|e| DecodeError::InvalidData(format!("APNG first fcTL: {e}")))?;
    }

    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| DecodeError::InvalidData("APNG buffer size overflow".to_owned()))?;
    let mut raw = vec![0u8; buf_size];
    let mut canvas = vec![0u8; canvas_bytes];
    let max_frames = usize::try_from(num_frames)
        .unwrap_or(MAX_ANIMATION_FRAMES)
        .min(MAX_ANIMATION_FRAMES);

    let icc = IccPair {
        src: icc_profile,
        dst: monitor_icc,
    };
    let (frames, has_icc) = decode_apng_frames(
        &mut reader,
        &mut raw,
        &mut canvas,
        (canvas_w, canvas_h),
        max_frames,
        icc,
        exif.orientation,
    )?;

    Ok(DecodedImage {
        frames,
        decoder_name: "apng (Rust)",
        exif,
        has_icc,
    })
}

fn decode_apng_frames(
    reader: &mut Reader<Cursor<&[u8]>>,
    raw: &mut [u8],
    canvas: &mut [u8],
    (canvas_w, canvas_h): (u32, u32),
    max_frames: usize,
    icc: IccPair<'_>,
    orientation: u32,
) -> Result<(Vec<DecodedFrame>, bool), DecodeError> {
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;
    let mut has_icc = false;
    let canvas_dims = (canvas_w as usize, canvas_h as usize);

    for _ in 0..max_frames {
        let out_info = match reader.next_frame(raw) {
            Ok(info) => info,
            Err(_) if !frames.is_empty() => break,
            Err(e) => return Err(DecodeError::InvalidData(format!("APNG frame: {e}"))),
        };
        let fc = reader
            .info()
            .frame_control()
            .copied()
            .unwrap_or_else(|| default_frame_control(out_info.width, out_info.height));
        let (sub_rgba, applied_icc) =
            subframe_to_rgba8(&raw[..out_info.buffer_size()], out_info.color_type, icc)?;
        has_icc |= applied_icc;

        let saved_prev = (fc.dispose_op == DisposeOp::Previous).then(|| canvas.to_vec());
        composite_subframe(
            canvas,
            canvas_dims,
            &sub_rgba,
            &fc,
            (out_info.width as usize, out_info.height as usize),
        );

        let decoded = finalize_canvas_frame(canvas, canvas_w, canvas_h, &fc, orientation);
        total_bytes = total_bytes.saturating_add(decoded.byte_size());
        frames.push(decoded);

        apply_disposal(canvas, canvas_dims, &fc, saved_prev);
        if total_bytes >= MAX_ANIMATION_BYTES {
            break;
        }
    }

    if frames.is_empty() {
        return Err(DecodeError::InvalidData("APNG had zero frames".to_owned()));
    }
    Ok((frames, has_icc))
}

fn default_frame_control(width: u32, height: u32) -> FrameControl {
    FrameControl {
        width,
        height,
        delay_num: 1,
        delay_den: 10,
        ..FrameControl::default()
    }
}

fn finalize_canvas_frame(
    canvas_rgba: &[u8],
    canvas_w: u32,
    canvas_h: u32,
    fc: &FrameControl,
    orientation: u32,
) -> DecodedFrame {
    let pixels = rgba8_to_bgra8_premul(canvas_rgba);
    let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    let mut frame = DecodedFrame {
        width: canvas_w,
        height: canvas_h,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: compute_apng_delay_ms(fc.delay_num, fc.delay_den),
        has_alpha,
    };
    apply_exif_orientation(&mut frame, orientation);
    frame
}

#[must_use]
pub fn compute_apng_delay_ms(delay_num: u16, delay_den: u16) -> u32 {
    let den = if delay_den == 0 {
        100u32
    } else {
        u32::from(delay_den)
    };
    let raw_ms = (u32::from(delay_num)
        .saturating_mul(1000)
        .saturating_add(den / 2))
        / den;
    if raw_ms == 0 { 100 } else { raw_ms.max(10) }
}

fn subframe_to_rgba8(
    raw: &[u8],
    color_type: ColorType,
    icc: IccPair<'_>,
) -> Result<(Vec<u8>, bool), DecodeError> {
    match color_type {
        ColorType::Rgba => {
            let mut rgba = raw.to_vec();
            let applied = apply_icc_rgba8_to(&mut rgba, icc.src, icc.dst);
            Ok((rgba, applied))
        }
        ColorType::Rgb => {
            let mut rgb = raw.to_vec();
            let applied = apply_icc_rgb8_to(&mut rgb, icc.src, icc.dst);
            let mut rgba = Vec::with_capacity((rgb.len() / 3).saturating_mul(4));
            for px in rgb.as_chunks::<3>().0 {
                rgba.extend_from_slice(&[px[0], px[1], px[2], 255]);
            }
            Ok((rgba, applied))
        }
        ColorType::Grayscale => {
            let mut rgba = Vec::with_capacity(raw.len().saturating_mul(4));
            for &g in raw {
                rgba.extend_from_slice(&[g, g, g, 255]);
            }
            Ok((rgba, false))
        }
        ColorType::GrayscaleAlpha => {
            let mut rgba = Vec::with_capacity((raw.len() / 2).saturating_mul(4));
            for px in raw.as_chunks::<2>().0 {
                rgba.extend_from_slice(&[px[0], px[0], px[0], px[1]]);
            }
            Ok((rgba, false))
        }
        ColorType::Indexed => Err(DecodeError::InvalidData(
            "unexpected unexpanded indexed APNG".to_owned(),
        )),
    }
}

fn composite_subframe(
    canvas: &mut [u8],
    (canvas_w, canvas_h): (usize, usize),
    sub_rgba: &[u8],
    fc: &FrameControl,
    (out_w, out_h): (usize, usize),
) {
    let x_off = fc.x_offset as usize;
    let y_off = fc.y_offset as usize;
    let fw = (fc.width as usize).min(out_w);
    let fh = (fc.height as usize).min(out_h);

    for fy in 0..fh {
        let cy = y_off.saturating_add(fy);
        if cy >= canvas_h {
            break;
        }
        let max_fx = fw.min(canvas_w.saturating_sub(x_off));
        for fx in 0..max_fx {
            let src_off = (fy * out_w + fx) * 4;
            let dst_off = (cy * canvas_w + x_off + fx) * 4;
            let (Some(src), Some(dst)) = (
                sub_rgba.get(src_off..src_off + 4),
                canvas.get_mut(dst_off..dst_off + 4),
            ) else {
                continue;
            };
            blend_pixel(dst, src, fc.blend_op);
        }
    }
}

#[inline]
fn blend_pixel(dst: &mut [u8], src: &[u8], op: BlendOp) {
    if op == BlendOp::Source || src[3] == 255 || dst[3] == 0 {
        dst.copy_from_slice(src);
        return;
    }
    if src[3] == 0 {
        return;
    }
    let sa = f32::from(src[3]) / 255.0;
    let da = f32::from(dst[3]) / 255.0;
    let inv_sa = 1.0 - sa;
    let out_a = sa + da * inv_sa;
    if out_a <= 0.0 {
        dst.fill(0);
        return;
    }
    for ch in 0..3 {
        let sc = f32::from(src[ch]);
        let dc = f32::from(dst[ch]);
        dst[ch] = ((sc * sa + dc * da * inv_sa) / out_a + 0.5).clamp(0.0, 255.0) as u8;
    }
    dst[3] = (out_a * 255.0 + 0.5).clamp(0.0, 255.0) as u8;
}

fn apply_disposal(
    canvas: &mut [u8],
    (canvas_w, canvas_h): (usize, usize),
    fc: &FrameControl,
    saved_prev: Option<Vec<u8>>,
) {
    match fc.dispose_op {
        DisposeOp::None => {}
        DisposeOp::Previous => {
            if let Some(prev) = saved_prev {
                canvas.copy_from_slice(&prev);
            }
        }
        DisposeOp::Background => {
            let x_off = fc.x_offset as usize;
            let y_off = fc.y_offset as usize;
            let fw = fc.width as usize;
            let fh = fc.height as usize;
            for fy in 0..fh {
                let cy = y_off.saturating_add(fy);
                if cy >= canvas_h {
                    break;
                }
                let max_fx = fw.min(canvas_w.saturating_sub(x_off));
                let row_start = (cy * canvas_w + x_off) * 4;
                let row_end = row_start.saturating_add(max_fx * 4);
                if let Some(slice) = canvas.get_mut(row_start..row_end) {
                    slice.fill(0);
                }
            }
        }
    }
}

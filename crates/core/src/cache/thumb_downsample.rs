#![forbid(unsafe_code)]

use crate::decoder::{DecodedFrame, PixelFormat};

/// Compact premultiplied BGRA8 thumbnail image stored independently from `PageCache`.
#[derive(Debug, Clone)]
pub struct ThumbnailFrame {
    pub width: u32,
    pub height: u32,
    pub pixels: Vec<u8>,
    pub has_alpha: bool,
}

impl ThumbnailFrame {
    #[must_use]
    pub fn byte_size(&self) -> usize {
        self.pixels.len()
    }
}

/// Computes aspect-ratio-preserving thumbnail dimensions fitting within `max_edge`.
/// Never upscales small images and always returns at least `1x1` for valid inputs.
#[must_use]
pub fn compute_thumb_dimensions(src_w: u32, src_h: u32, max_edge: u32) -> Option<(u32, u32)> {
    if src_w == 0 || src_h == 0 || max_edge == 0 {
        return None;
    }
    if src_w <= max_edge && src_h <= max_edge {
        return Some((src_w, src_h));
    }
    let sw = u64::from(src_w);
    let sh = u64::from(src_h);
    let limit = u64::from(max_edge);
    if sw >= sh {
        let dst_h = ((sh.saturating_mul(limit).saturating_add(sw / 2)) / sw)
            .max(1)
            .min(limit) as u32;
        Some((max_edge, dst_h))
    } else {
        let dst_w = ((sw.saturating_mul(limit).saturating_add(sh / 2)) / sh)
            .max(1)
            .min(limit) as u32;
        Some((dst_w, max_edge))
    }
}

/// Downsamples a decoded frame into a premultiplied BGRA8 thumbnail using an exact
/// separable area-average (box) filter that prevents moiré on manga screentones.
#[must_use]
pub fn downsample_frame_to_thumbnail(
    frame: &DecodedFrame,
    max_edge: u32,
) -> Option<ThumbnailFrame> {
    let (dst_w, dst_h) = compute_thumb_dimensions(frame.width, frame.height, max_edge)?;
    let src_w = frame.width as usize;
    let src_h = frame.height as usize;
    let expected = src_w
        .checked_mul(src_h)?
        .checked_mul(frame.format.bytes_per_pixel())?;
    if frame.pixels.len() < expected {
        return None;
    }

    if dst_w == frame.width && dst_h == frame.height {
        return convert_same_size(frame, expected);
    }

    let pixels = box_downsample_streaming(frame, src_w, src_h, dst_w as usize, dst_h as usize);
    let has_alpha = frame.has_alpha && pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    Some(ThumbnailFrame {
        width: dst_w,
        height: dst_h,
        pixels,
        has_alpha,
    })
}

fn convert_same_size(frame: &DecodedFrame, byte_len: usize) -> Option<ThumbnailFrame> {
    let pixels = match frame.format {
        PixelFormat::Bgra8Premul => frame.pixels.get(..byte_len)?.to_vec(),
        PixelFormat::Rgba16F => {
            let src = frame.pixels.get(..byte_len)?;
            let pixel_count = byte_len / 8;
            let mut out = vec![0u8; pixel_count.saturating_mul(4)];
            for (src_px, dst_px) in src
                .as_chunks::<8>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                let bgra = rgba16f_pixel_to_bgra8_f32(src_px);
                write_clamped_bgra8(bgra, 1.0, dst_px);
            }
            out
        }
    };
    let has_alpha = frame.has_alpha && pixels.as_chunks::<4>().0.iter().any(|px| px[3] < 255);
    Some(ThumbnailFrame {
        width: frame.width,
        height: frame.height,
        pixels,
        has_alpha,
    })
}

#[derive(Clone, Copy)]
struct AxisSpan {
    start: usize,
    end: usize,
    first_w: f32,
    last_w: f32,
    inv_span: f32,
}

fn build_axis_spans(src_len: usize, dst_len: usize) -> Vec<AxisSpan> {
    let scale = src_len as f64 / dst_len as f64;
    let mut spans = Vec::with_capacity(dst_len);
    for dst_i in 0..dst_len {
        let s0 = dst_i as f64 * scale;
        let s1 = ((dst_i + 1) as f64 * scale).min(src_len as f64);
        let start = (s0.floor() as usize).min(src_len.saturating_sub(1));
        let end = (s1.ceil() as usize).clamp(start + 1, src_len);
        let span = (s1 - s0).max(1e-6);
        let first_w = (((start + 1) as f64).min(s1) - s0).max(0.0) as f32;
        let last_w = if end > start + 1 {
            (s1 - (end - 1) as f64).max(0.0) as f32
        } else {
            first_w
        };
        spans.push(AxisSpan {
            start,
            end,
            first_w,
            last_w,
            inv_span: (1.0 / span) as f32,
        });
    }
    spans
}

fn box_downsample_streaming(
    frame: &DecodedFrame,
    src_w: usize,
    src_h: usize,
    dst_w: usize,
    dst_h: usize,
) -> Vec<u8> {
    let x_spans = build_axis_spans(src_w, dst_w);
    let y_spans = build_axis_spans(src_h, dst_h);

    let mut out = vec![0u8; dst_w.saturating_mul(dst_h).saturating_mul(4)];
    let mut h_row = vec![0.0f32; dst_w.saturating_mul(4)];
    let mut v_acc = vec![0.0f32; dst_w.saturating_mul(4)];
    let mut cached_sy: Option<usize> = None;

    for (dy, y_span) in y_spans.iter().enumerate() {
        v_acc.fill(0.0);
        for sy in y_span.start..y_span.end {
            let wy = row_weight(sy, *y_span);
            if wy <= 0.0 {
                continue;
            }
            if cached_sy != Some(sy) {
                downsample_row_horizontal(frame, src_w, sy, &x_spans, &mut h_row);
                cached_sy = Some(sy);
            }
            for (acc, &val) in v_acc.iter_mut().zip(h_row.iter()) {
                *acc += val * wy;
            }
        }

        let dst_off = dy.saturating_mul(dst_w).saturating_mul(4);
        if let Some(dst_row) = out.get_mut(dst_off..dst_off + dst_w * 4) {
            for (src_px, dst_px) in v_acc
                .as_chunks::<4>()
                .0
                .iter()
                .zip(dst_row.as_chunks_mut::<4>().0.iter_mut())
            {
                write_clamped_bgra8(*src_px, y_span.inv_span, dst_px);
            }
        }
    }
    out
}

#[inline]
fn row_weight(sy: usize, span: AxisSpan) -> f32 {
    if sy == span.start {
        span.first_w
    } else if sy + 1 == span.end {
        span.last_w
    } else {
        1.0
    }
}

fn downsample_row_horizontal(
    frame: &DecodedFrame,
    src_w: usize,
    sy: usize,
    x_spans: &[AxisSpan],
    h_row: &mut [f32],
) {
    let bpp = frame.format.bytes_per_pixel();
    let row_bytes = src_w.saturating_mul(bpp);
    let row_start = sy.saturating_mul(row_bytes);
    let Some(row) = frame.pixels.get(row_start..row_start + row_bytes) else {
        h_row.fill(0.0);
        return;
    };

    for (span, dst) in x_spans.iter().zip(h_row.as_chunks_mut::<4>().0.iter_mut()) {
        let mut acc = [0.0f32; 4];
        for sx in span.start..span.end {
            let wx = row_weight(sx, *span);
            let px = read_pixel_bgra_f32(row, sx, frame.format);
            acc[0] += px[0] * wx;
            acc[1] += px[1] * wx;
            acc[2] += px[2] * wx;
            acc[3] += px[3] * wx;
        }
        dst[0] = acc[0] * span.inv_span;
        dst[1] = acc[1] * span.inv_span;
        dst[2] = acc[2] * span.inv_span;
        dst[3] = acc[3] * span.inv_span;
    }
}

#[inline]
fn read_pixel_bgra_f32(row: &[u8], sx: usize, format: PixelFormat) -> [f32; 4] {
    match format {
        PixelFormat::Bgra8Premul => {
            let off = sx.saturating_mul(4);
            let Some(px) = row.get(off..off + 4) else {
                return [0.0; 4];
            };
            [
                f32::from(px[0]),
                f32::from(px[1]),
                f32::from(px[2]),
                f32::from(px[3]),
            ]
        }
        PixelFormat::Rgba16F => {
            let off = sx.saturating_mul(8);
            let Some(px) = row.get(off..off + 8) else {
                return [0.0; 4];
            };
            let arr = [px[0], px[1], px[2], px[3], px[4], px[5], px[6], px[7]];
            rgba16f_pixel_to_bgra8_f32(&arr)
        }
    }
}

#[inline]
fn rgba16f_pixel_to_bgra8_f32(px: &[u8; 8]) -> [f32; 4] {
    let r_lin = f16_to_f32(u16::from_le_bytes([px[0], px[1]])).clamp(0.0, 1.0);
    let g_lin = f16_to_f32(u16::from_le_bytes([px[2], px[3]])).clamp(0.0, 1.0);
    let b_lin = f16_to_f32(u16::from_le_bytes([px[4], px[5]])).clamp(0.0, 1.0);
    let a = f16_to_f32(u16::from_le_bytes([px[6], px[7]])).clamp(0.0, 1.0);
    if a <= 0.0 {
        return [0.0; 4];
    }
    let inv_a = 1.0 / a;
    let r = linear_to_srgb((r_lin * inv_a).clamp(0.0, 1.0)) * a * 255.0;
    let g = linear_to_srgb((g_lin * inv_a).clamp(0.0, 1.0)) * a * 255.0;
    let b = linear_to_srgb((b_lin * inv_a).clamp(0.0, 1.0)) * a * 255.0;
    [b, g, r, a * 255.0]
}

#[inline]
fn linear_to_srgb(v: f32) -> f32 {
    if v <= 0.003_130_8 {
        v * 12.92
    } else {
        1.055 * v.powf(1.0 / 2.4) - 0.055
    }
}

#[inline]
fn f16_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits & 0x8000) << 16;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x03FF);
    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        let val = (frac as f32) * (1.0 / 16_777_216.0);
        return if sign != 0 { -val } else { val };
    }
    if exp == 31 {
        return 0.0;
    }
    let f32_exp = (exp + 112) << 23;
    let f32_frac = frac << 13;
    f32::from_bits(sign | f32_exp | f32_frac)
}

#[inline]
fn write_clamped_bgra8(bgra: [f32; 4], scale: f32, dst: &mut [u8; 4]) {
    let a = (bgra[3] * scale).round().clamp(0.0, 255.0) as u8;
    // Enforce Direct2D premultiplied invariant: every RGB channel must be <= alpha.
    let max_c = f32::from(a);
    dst[0] = (bgra[0] * scale).round().clamp(0.0, max_c) as u8;
    dst[1] = (bgra[1] * scale).round().clamp(0.0, max_c) as u8;
    dst[2] = (bgra[2] * scale).round().clamp(0.0, max_c) as u8;
    dst[3] = a;
}

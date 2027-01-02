#![forbid(unsafe_code)]

//! Pure-Rust pixel transformation (rotation, flip, bilinear scaling, HDR->SDR conversion)
//! and PNG encoding for single-image Save-As (`Ctrl+Alt+S`), displayed-view clipboard copy,
//! and ICC-converted wallpaper output.

use crate::decoder::{DecodedFrame, PixelFormat};
use crate::viewport::{FlipState, Rotation};

/// Hard pixel dimension cap when scaling displayed view for clipboard copy (prevents OOM at 3200% zoom).
pub const MAX_EXPORT_DIM: u32 = 8192;

/// Converts any `DecodedFrame` (`Bgra8Premul` or `Rgba16Float`) into straight-alpha `BGRA8` pixels
/// (un-premultiplying premultiplied alpha cleanly for accurate PNG/JPEG/DIB export).
#[must_use]
pub fn frame_to_straight_bgra8(frame: &DecodedFrame) -> Vec<u8> {
    let pixel_count = (frame.width as usize).saturating_mul(frame.height as usize);
    let mut out = vec![0u8; pixel_count.saturating_mul(4)];

    match frame.format {
        PixelFormat::Bgra8Premul => {
            for (src, dst) in frame
                .pixels
                .as_chunks::<4>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                let a = src[3];
                if a == 0 {
                    *dst = [0, 0, 0, 0];
                } else if a == 255 {
                    *dst = *src;
                } else {
                    let af = f32::from(a) / 255.0;
                    dst[0] = (f32::from(src[0]) / af).round().clamp(0.0, 255.0) as u8;
                    dst[1] = (f32::from(src[1]) / af).round().clamp(0.0, 255.0) as u8;
                    dst[2] = (f32::from(src[2]) / af).round().clamp(0.0, 255.0) as u8;
                    dst[3] = a;
                }
            }
        }
        PixelFormat::Rgba16F => {
            for (src, dst) in frame
                .pixels
                .as_chunks::<8>()
                .0
                .iter()
                .zip(out.as_chunks_mut::<4>().0.iter_mut())
            {
                let r = linear_to_srgb_u8(f16_bits_to_f32(u16::from_le_bytes([src[0], src[1]])));
                let g = linear_to_srgb_u8(f16_bits_to_f32(u16::from_le_bytes([src[2], src[3]])));
                let b = linear_to_srgb_u8(f16_bits_to_f32(u16::from_le_bytes([src[4], src[5]])));
                let a = (f16_bits_to_f32(u16::from_le_bytes([src[6], src[7]])).clamp(0.0, 1.0)
                    * 255.0)
                    .round() as u8;
                *dst = [b, g, r, a];
            }
        }
    }
    out
}

/// Applies `rot` and `flip` to `frame`, producing a new premultiplied `Bgra8Premul` `DecodedFrame`.
#[must_use]
pub fn transform_frame_bgra8(frame: &DecodedFrame, rot: Rotation, flip: FlipState) -> DecodedFrame {
    let straight = frame_to_straight_bgra8(frame);
    let (sw, sh) = (frame.width as usize, frame.height as usize);
    let (dw, dh) = if rot.swaps_axes() { (sh, sw) } else { (sw, sh) };
    let mut dst = vec![0u8; dw.saturating_mul(dh).saturating_mul(4)];

    for dy in 0..dh {
        for dx in 0..dw {
            // Map destination pixel back through flip then inverse rotation to source coordinates.
            let fx = if flip.horizontal { dw - 1 - dx } else { dx };
            let fy = if flip.vertical { dh - 1 - dy } else { dy };
            let (sx, sy) = match rot {
                Rotation::Deg0 => (fx, fy),
                Rotation::Deg90 => (fy, sh.saturating_sub(1).saturating_sub(fx)),
                Rotation::Deg180 => (
                    sw.saturating_sub(1).saturating_sub(fx),
                    sh.saturating_sub(1).saturating_sub(fy),
                ),
                Rotation::Deg270 => (sw.saturating_sub(1).saturating_sub(fy), fx),
            };
            let s_off = (sy * sw + sx) * 4;
            let d_off = (dy * dw + dx) * 4;
            if let (Some(sp), Some(dp)) = (
                straight.get(s_off..s_off + 4),
                dst.get_mut(d_off..d_off + 4),
            ) {
                dp.copy_from_slice(sp);
            }
        }
    }

    // Re-premultiply so returned `DecodedFrame` obeys the `Bgra8Premul` invariant everywhere.
    premultiply_bgra_in_place(&mut dst);
    DecodedFrame {
        width: dw as u32,
        height: dh as u32,
        format: PixelFormat::Bgra8Premul,
        pixels: dst,
        delay_ms: frame.delay_ms,
        has_alpha: frame.has_alpha,
    }
}

/// Bilinearly resamples `frame` to `(target_w, target_h)` clamped within `1..=MAX_EXPORT_DIM`.
#[must_use]
pub fn scale_frame_bgra8(frame: &DecodedFrame, target_w: u32, target_h: u32) -> DecodedFrame {
    let dw = target_w.clamp(1, MAX_EXPORT_DIM) as usize;
    let dh = target_h.clamp(1, MAX_EXPORT_DIM) as usize;
    let sw = frame.width as usize;
    let sh = frame.height as usize;
    if sw == 0 || sh == 0 || (sw == dw && sh == dh && frame.format == PixelFormat::Bgra8Premul) {
        return frame.clone();
    }

    let straight = frame_to_straight_bgra8(frame);
    let mut out = vec![0u8; dw.saturating_mul(dh).saturating_mul(4)];
    let scale_x = (sw as f32) / (dw as f32);
    let scale_y = (sh as f32) / (dh as f32);

    for dy in 0..dh {
        let sy_f = ((dy as f32 + 0.5) * scale_y - 0.5).clamp(0.0, (sh - 1) as f32);
        let y0 = sy_f.floor() as usize;
        let y1 = (y0 + 1).min(sh - 1);
        let wy = sy_f - y0 as f32;

        for dx in 0..dw {
            let sx_f = ((dx as f32 + 0.5) * scale_x - 0.5).clamp(0.0, (sw - 1) as f32);
            let x0 = sx_f.floor() as usize;
            let x1 = (x0 + 1).min(sw - 1);
            let wx = sx_f - x0 as f32;

            let px = sample_bilinear_bgra(
                &straight,
                sw,
                BilinearSample {
                    x0,
                    y0,
                    x1,
                    y1,
                    wx,
                    wy,
                },
            );
            let d_off = (dy * dw + dx) * 4;
            if let Some(dp) = out.get_mut(d_off..d_off + 4) {
                dp.copy_from_slice(&px);
            }
        }
    }

    premultiply_bgra_in_place(&mut out);
    DecodedFrame {
        width: dw as u32,
        height: dh as u32,
        format: PixelFormat::Bgra8Premul,
        pixels: out,
        delay_ms: frame.delay_ms,
        has_alpha: frame.has_alpha,
    }
}

/// Encodes `frame` into a lossless PNG byte buffer (preserving alpha when `frame.has_alpha`).
pub fn encode_frame_as_png(frame: &DecodedFrame) -> Result<Vec<u8>, String> {
    if frame.width == 0 || frame.height == 0 {
        return Err("無法匯出空影像".to_owned());
    }
    let straight_bgra = frame_to_straight_bgra8(frame);
    let mut buf = Vec::new();
    let mut encoder = png::Encoder::new(&mut buf, frame.width, frame.height);
    encoder.set_depth(png::BitDepth::Eight);

    if frame.has_alpha {
        encoder.set_color(png::ColorType::Rgba);
        let mut rgba = Vec::with_capacity(straight_bgra.len());
        for p in straight_bgra.as_chunks::<4>().0 {
            rgba.extend_from_slice(&[p[2], p[1], p[0], p[3]]);
        }
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgba).map_err(|e| e.to_string())?;
    } else {
        encoder.set_color(png::ColorType::Rgb);
        let mut rgb = Vec::with_capacity((frame.width as usize) * (frame.height as usize) * 3);
        for p in straight_bgra.as_chunks::<4>().0 {
            rgb.extend_from_slice(&[p[2], p[1], p[0]]);
        }
        let mut writer = encoder.write_header().map_err(|e| e.to_string())?;
        writer.write_image_data(&rgb).map_err(|e| e.to_string())?;
    }
    Ok(buf)
}

struct BilinearSample {
    x0: usize,
    y0: usize,
    x1: usize,
    y1: usize,
    wx: f32,
    wy: f32,
}

fn sample_bilinear_bgra(src: &[u8], sw: usize, s: BilinearSample) -> [u8; 4] {
    let p00 = pixel_at(src, sw, s.x0, s.y0);
    let p10 = pixel_at(src, sw, s.x1, s.y0);
    let p01 = pixel_at(src, sw, s.x0, s.y1);
    let p11 = pixel_at(src, sw, s.x1, s.y1);
    let mut res = [0u8; 4];
    for c in 0..4 {
        let top = f32::from(p00[c]) * (1.0 - s.wx) + f32::from(p10[c]) * s.wx;
        let bot = f32::from(p01[c]) * (1.0 - s.wx) + f32::from(p11[c]) * s.wx;
        res[c] = (top * (1.0 - s.wy) + bot * s.wy).round().clamp(0.0, 255.0) as u8;
    }
    res
}

fn pixel_at(src: &[u8], sw: usize, x: usize, y: usize) -> [u8; 4] {
    let off = (y * sw + x) * 4;
    match src.get(off..off + 4) {
        Some(s) => [s[0], s[1], s[2], s[3]],
        None => [0, 0, 0, 0],
    }
}

fn premultiply_bgra_in_place(pixels: &mut [u8]) {
    for p in pixels.as_chunks_mut::<4>().0 {
        let a = u16::from(p[3]);
        if a == 255 {
            continue;
        }
        p[0] = ((u16::from(p[0]) * a + 127) / 255) as u8;
        p[1] = ((u16::from(p[1]) * a + 127) / 255) as u8;
        p[2] = ((u16::from(p[2]) * a + 127) / 255) as u8;
    }
}

fn linear_to_srgb_u8(v: f32) -> u8 {
    let c = v.clamp(0.0, 1.0);
    let srgb = if c <= 0.003_130_8 {
        c * 12.92
    } else {
        1.055 * c.powf(1.0 / 2.4) - 0.055
    };
    (srgb * 255.0).round().clamp(0.0, 255.0) as u8
}

fn f16_bits_to_f32(bits: u16) -> f32 {
    let sign = u32::from(bits >> 15) << 31;
    let exp = u32::from((bits >> 10) & 0x1F);
    let frac = u32::from(bits & 0x3FF);
    if exp == 0 {
        if frac == 0 {
            return f32::from_bits(sign);
        }
        let val = (frac as f32) * 2.0f32.powi(-24);
        return if sign != 0 { -val } else { val };
    }
    if exp == 31 {
        return f32::from_bits(sign | 0x7F80_0000 | (frac << 13));
    }
    let f32_exp = (exp + 112) << 23;
    f32::from_bits(sign | f32_exp | (frac << 13))
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::decoder::{DecodeOptions, HybridDecoder, ImageDecoder};

    fn sample_2x1_frame() -> DecodedFrame {
        // Left pixel = Red (BGRA: 0,0,255,255), Right pixel = Blue (BGRA: 255,0,0,255)
        DecodedFrame {
            width: 2,
            height: 1,
            format: PixelFormat::Bgra8Premul,
            pixels: vec![0, 0, 255, 255, 255, 0, 0, 255],
            delay_ms: 0,
            has_alpha: false,
        }
    }

    #[test]
    fn rotate_90_cw_and_flip_h_transform_dimensions_and_pixels() {
        let f = sample_2x1_frame();
        let rot = transform_frame_bgra8(&f, Rotation::Deg90, FlipState::default());
        assert_eq!((rot.width, rot.height), (1, 2));
        // Top pixel is old left (Red), bottom pixel is old right (Blue).
        assert_eq!(&rot.pixels[0..4], &[0, 0, 255, 255]);
        assert_eq!(&rot.pixels[4..8], &[255, 0, 0, 255]);

        let flipped = transform_frame_bgra8(
            &f,
            Rotation::Deg0,
            FlipState {
                horizontal: true,
                vertical: false,
            },
        );
        assert_eq!(&flipped.pixels[0..4], &[255, 0, 0, 255]);
        assert_eq!(&flipped.pixels[4..8], &[0, 0, 255, 255]);
    }

    #[test]
    fn encode_png_and_scale_round_trip_cleanly() {
        let f = sample_2x1_frame();
        let scaled = scale_frame_bgra8(&f, 4, 2);
        assert_eq!((scaled.width, scaled.height), (4, 2));

        let png_bytes = encode_frame_as_png(&scaled).unwrap();
        let decoded = HybridDecoder
            .decode(&png_bytes, Some("png"), DecodeOptions::default(), None)
            .unwrap();
        assert_eq!((decoded.width(), decoded.height()), (4, 2));
    }
}

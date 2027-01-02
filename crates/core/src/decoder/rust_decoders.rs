#![forbid(unsafe_code)]

use std::io::Cursor;

use gif::{ColorOutput, DecodeOptions as GifDecodeOptions, DisposalMethod};
use jxl_oxide::JxlImage;
use png::{ColorType, Decoder as PngDecoder, Transformations};
use zune_jpeg::JpegDecoder;
use zune_jpeg::zune_core::colorspace::ColorSpace;

use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, ExifSummary, MAX_ANIMATION_BYTES,
    MAX_ANIMATION_FRAMES, PixelFormat, apply_exif_orientation, apply_icc_rgb8_to,
    apply_icc_rgba8_to, detect_has_alpha, gray_alpha8_to_bgra8_premul, gray8_to_bgra8_premul,
    rgb8_to_bgra8_premul, rgba8_to_bgra8_premul, validate_dimensions,
};

pub fn decode_png(
    bytes: &[u8],
    enable_icc: bool,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let mut decoder = PngDecoder::new(Cursor::new(bytes));
    decoder.set_transformations(Transformations::EXPAND | Transformations::STRIP_16);
    let mut reader = decoder
        .read_info()
        .map_err(|e| DecodeError::InvalidData(format!("PNG header: {e}")))?;

    let info = reader.info();
    let icc_profile = if enable_icc {
        info.icc_profile.as_ref().map(|cow| cow.to_vec())
    } else {
        None
    };

    let width = info.width;
    let height = info.height;
    let anim_frames = info.animation_control().map_or(0, |ac| ac.num_frames);
    let _pixels = validate_dimensions(width, height)?;

    if anim_frames > 1 {
        return super::apng::decode_apng(
            reader,
            anim_frames,
            icc_profile.as_deref(),
            monitor_icc,
            exif,
        );
    }

    let buf_size = reader
        .output_buffer_size()
        .ok_or_else(|| DecodeError::InvalidData("PNG buffer size overflow".to_owned()))?;
    let mut raw = vec![0u8; buf_size];
    let out_info = reader
        .next_frame(&mut raw)
        .map_err(|e| DecodeError::InvalidData(format!("PNG frame: {e}")))?;
    raw.truncate(out_info.buffer_size());

    let (pixels, has_icc, has_alpha) = convert_png_pixels(
        &mut raw,
        out_info.color_type,
        icc_profile.as_deref(),
        monitor_icc,
    )?;

    let mut frame = DecodedFrame {
        width: out_info.width,
        height: out_info.height,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha,
    };
    apply_exif_orientation(&mut frame, exif.orientation);

    Ok(DecodedImage {
        frames: vec![frame],
        decoder_name: "png (Rust)",
        exif,
        has_icc,
    })
}

fn convert_png_pixels(
    raw: &mut [u8],
    color_type: ColorType,
    icc_profile: Option<&[u8]>,
    monitor_icc: Option<&[u8]>,
) -> Result<(Vec<u8>, bool, bool), DecodeError> {
    let mut has_icc = false;
    let (pixels, may_have_alpha) = match color_type {
        ColorType::Rgba => {
            has_icc = apply_icc_rgba8_to(raw, icc_profile, monitor_icc);
            (rgba8_to_bgra8_premul(raw), true)
        }
        ColorType::Rgb => {
            has_icc = apply_icc_rgb8_to(raw, icc_profile, monitor_icc);
            (rgb8_to_bgra8_premul(raw), false)
        }
        ColorType::Grayscale => (gray8_to_bgra8_premul(raw), false),
        ColorType::GrayscaleAlpha => (gray_alpha8_to_bgra8_premul(raw), true),
        ColorType::Indexed => {
            return Err(DecodeError::InvalidData(
                "unexpected unexpanded indexed PNG".to_owned(),
            ));
        }
    };
    let has_alpha = may_have_alpha && detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    Ok((pixels, has_icc, has_alpha))
}

pub fn decode_jpeg(
    bytes: &[u8],
    enable_icc: bool,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let mut decoder = JpegDecoder::new(Cursor::new(bytes));
    decoder
        .decode_headers()
        .map_err(|e| DecodeError::InvalidData(format!("JPEG header: {e}")))?;

    let info = decoder
        .info()
        .ok_or_else(|| DecodeError::InvalidData("JPEG missing info".to_owned()))?;
    let width = u32::from(info.width);
    let height = u32::from(info.height);
    let _pixels = validate_dimensions(width, height)?;

    let icc_profile = if enable_icc {
        decoder.icc_profile()
    } else {
        None
    };

    let mut raw = decoder
        .decode()
        .map_err(|e| DecodeError::InvalidData(format!("JPEG decode: {e}")))?;
    let cs = decoder.output_colorspace().unwrap_or(ColorSpace::RGB);

    let mut has_icc = false;
    let (pixels, may_have_alpha) = match cs {
        ColorSpace::RGB => {
            has_icc = apply_icc_rgb8_to(&mut raw, icc_profile.as_deref(), monitor_icc);
            (rgb8_to_bgra8_premul(&raw), false)
        }
        ColorSpace::RGBA => {
            has_icc = apply_icc_rgba8_to(&mut raw, icc_profile.as_deref(), monitor_icc);
            (rgba8_to_bgra8_premul(&raw), true)
        }
        ColorSpace::Luma => (gray8_to_bgra8_premul(&raw), false),
        ColorSpace::LumaA => (gray_alpha8_to_bgra8_premul(&raw), true),
        other => {
            return Err(DecodeError::InvalidData(format!(
                "unsupported JPEG colorspace {other:?}, fallback to WIC"
            )));
        }
    };
    let has_alpha = may_have_alpha && detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);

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
        decoder_name: "zune-jpeg (SIMD)",
        exif,
        has_icc,
    })
}

pub fn decode_jxl(
    bytes: &[u8],
    enable_icc: bool,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let image = JxlImage::builder()
        .read(Cursor::new(bytes))
        .map_err(|e| DecodeError::InvalidData(format!("JXL header: {e}")))?;

    let width = image.width();
    let height = image.height();
    let _pixels = validate_dimensions(width, height)?;

    let render = image
        .render_frame(0)
        .map_err(|e| DecodeError::InvalidData(format!("JXL frame: {e}")))?;
    let fb = render.image_all_channels();
    let channels = fb.channels();
    let samples = fb.buf();

    let mut rgba = f32_samples_to_rgba8(samples, channels)?;
    let icc = if enable_icc {
        let raw_icc = image.rendered_icc();
        (!raw_icc.is_empty()).then_some(raw_icc)
    } else {
        None
    };
    let has_icc = apply_icc_rgba8_to(&mut rgba, icc.as_deref(), monitor_icc);

    let pixels = rgba8_to_bgra8_premul(&rgba);
    let has_alpha =
        !matches!(channels, 1 | 3) && detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
    let mut frame = DecodedFrame {
        width: u32::try_from(fb.width()).unwrap_or(width),
        height: u32::try_from(fb.height()).unwrap_or(height),
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha,
    };
    apply_exif_orientation(&mut frame, exif.orientation);

    Ok(DecodedImage {
        frames: vec![frame],
        decoder_name: "jxl-oxide (Rust)",
        exif,
        has_icc,
    })
}

fn f32_samples_to_rgba8(samples: &[f32], channels: usize) -> Result<Vec<u8>, DecodeError> {
    if channels == 0 || !samples.len().is_multiple_of(channels) {
        return Err(DecodeError::InvalidData(
            "invalid JXL channel layout".to_owned(),
        ));
    }
    let pixel_count = samples.len() / channels;
    let mut rgba = vec![0u8; pixel_count.saturating_mul(4)];
    let to_u8 = |v: f32| -> u8 { (v.clamp(0.0, 1.0) * 255.0 + 0.5) as u8 };

    for (src, dst) in samples
        .chunks_exact(channels)
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
    {
        match channels {
            1 => {
                let g = to_u8(src[0]);
                dst[0] = g;
                dst[1] = g;
                dst[2] = g;
                dst[3] = 255;
            }
            2 => {
                let g = to_u8(src[0]);
                dst[0] = g;
                dst[1] = g;
                dst[2] = g;
                dst[3] = to_u8(src[1]);
            }
            3 => {
                dst[0] = to_u8(src[0]);
                dst[1] = to_u8(src[1]);
                dst[2] = to_u8(src[2]);
                dst[3] = 255;
            }
            _ => {
                dst[0] = to_u8(src[0]);
                dst[1] = to_u8(src[1]);
                dst[2] = to_u8(src[2]);
                dst[3] = to_u8(src[3]);
            }
        }
    }
    Ok(rgba)
}

pub fn decode_gif(
    bytes: &[u8],
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let mut opts = GifDecodeOptions::new();
    opts.set_color_output(ColorOutput::RGBA);
    let mut decoder = opts
        .read_info(Cursor::new(bytes))
        .map_err(|e| DecodeError::InvalidData(format!("GIF header: {e}")))?;

    let canvas_w = u32::from(decoder.width());
    let canvas_h = u32::from(decoder.height());
    let pixel_count = validate_dimensions(canvas_w, canvas_h)?;
    let canvas_bytes = pixel_count
        .checked_mul(4)
        .ok_or(DecodeError::DimensionsTooLarge {
            width: canvas_w,
            height: canvas_h,
        })?;

    let mut canvas = vec![0u8; canvas_bytes];
    let (frames, has_icc) =
        decode_gif_frames(&mut decoder, &mut canvas, canvas_w, canvas_h, monitor_icc)?;

    Ok(DecodedImage {
        frames,
        decoder_name: "gif (Rust)",
        exif,
        has_icc,
    })
}

fn decode_gif_frames(
    decoder: &mut gif::Decoder<Cursor<&[u8]>>,
    canvas: &mut [u8],
    canvas_w: u32,
    canvas_h: u32,
    monitor_icc: Option<&[u8]>,
) -> Result<(Vec<DecodedFrame>, bool), DecodeError> {
    let mut frames = Vec::new();
    let mut total_bytes = 0usize;
    let mut has_icc = false;

    while frames.len() < MAX_ANIMATION_FRAMES {
        let Some(frame) = decoder
            .read_next_frame()
            .map_err(|e| DecodeError::InvalidData(format!("GIF frame: {e}")))?
        else {
            break;
        };

        let saved_prev = (frame.dispose == DisposalMethod::Previous).then(|| canvas.to_vec());
        blend_gif_frame(canvas, canvas_w as usize, canvas_h as usize, frame);

        let delay_ms = u32::from(frame.delay).saturating_mul(10);
        let pixels = if let Some(mon) = monitor_icc {
            let mut copy = canvas.to_vec();
            has_icc |= apply_icc_rgba8_to(&mut copy, None, Some(mon));
            rgba8_to_bgra8_premul(&copy)
        } else {
            rgba8_to_bgra8_premul(canvas)
        };
        let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
        let decoded = DecodedFrame {
            width: canvas_w,
            height: canvas_h,
            format: PixelFormat::Bgra8Premul,
            pixels,
            delay_ms: if delay_ms == 0 { 100 } else { delay_ms },
            has_alpha,
        };
        total_bytes = total_bytes.saturating_add(decoded.byte_size());
        frames.push(decoded);

        apply_gif_disposal(
            canvas,
            canvas_w as usize,
            canvas_h as usize,
            frame,
            saved_prev,
        );

        if total_bytes >= MAX_ANIMATION_BYTES {
            break;
        }
    }

    if frames.is_empty() {
        return Err(DecodeError::InvalidData("GIF had zero frames".to_owned()));
    }
    Ok((frames, has_icc))
}

fn blend_gif_frame(canvas: &mut [u8], canvas_w: usize, canvas_h: usize, frame: &gif::Frame<'_>) {
    let left = usize::from(frame.left);
    let top = usize::from(frame.top);
    let fw = usize::from(frame.width);
    let fh = usize::from(frame.height);

    for fy in 0..fh {
        let cy = top.saturating_add(fy);
        if cy >= canvas_h {
            break;
        }
        for fx in 0..fw {
            let cx = left.saturating_add(fx);
            if cx >= canvas_w {
                break;
            }
            let src_off = (fy * fw + fx) * 4;
            let dst_off = (cy * canvas_w + cx) * 4;
            let Some(src) = frame.buffer.get(src_off..src_off + 4) else {
                continue;
            };
            if src[3] == 0 {
                continue;
            }
            if let Some(dst) = canvas.get_mut(dst_off..dst_off + 4) {
                dst.copy_from_slice(src);
            }
        }
    }
}

fn apply_gif_disposal(
    canvas: &mut [u8],
    canvas_w: usize,
    canvas_h: usize,
    frame: &gif::Frame<'_>,
    saved_prev: Option<Vec<u8>>,
) {
    match frame.dispose {
        DisposalMethod::Background => {
            let left = usize::from(frame.left);
            let top = usize::from(frame.top);
            let fw = usize::from(frame.width);
            let fh = usize::from(frame.height);
            for fy in 0..fh {
                let cy = top.saturating_add(fy);
                if cy >= canvas_h {
                    break;
                }
                for fx in 0..fw {
                    let cx = left.saturating_add(fx);
                    if cx >= canvas_w {
                        break;
                    }
                    let off = (cy * canvas_w + cx) * 4;
                    if let Some(px) = canvas.get_mut(off..off + 4) {
                        px.fill(0);
                    }
                }
            }
        }
        DisposalMethod::Previous => {
            if let Some(prev) = saved_prev {
                canvas.copy_from_slice(&prev);
            }
        }
        DisposalMethod::Any | DisposalMethod::Keep => {}
    }
}

//! Isolated C FFI decoder for static and animated WebP using `libwebp-sys2`.

use std::ffi::c_int;

use libwebp_sys::{
    MODE_bgrA, WebPAnimDecoder, WebPAnimDecoderDelete, WebPAnimDecoderGetDemuxer,
    WebPAnimDecoderGetInfo, WebPAnimDecoderGetNext, WebPAnimDecoderHasMoreFrames,
    WebPAnimDecoderNew, WebPAnimDecoderOptions, WebPAnimDecoderOptionsInit, WebPAnimInfo,
    WebPChunkIterator, WebPData, WebPDemuxGetChunk, WebPDemuxReleaseChunkIterator,
};

use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, ExifSummary, MAX_ANIMATION_BYTES,
    MAX_ANIMATION_FRAMES, PixelFormat, apply_exif_orientation, apply_icc_rgba8_to,
    detect_has_alpha, rgba8_to_bgra8_premul, validate_dimensions,
};

struct AnimDecoderGuard(*mut WebPAnimDecoder);

impl Drop for AnimDecoderGuard {
    fn drop(&mut self) {
        if !self.0.is_null() {
            // SAFETY: Non-null pointer allocated by `WebPAnimDecoderNew`.
            unsafe { WebPAnimDecoderDelete(self.0) };
        }
    }
}

pub fn decode_webp(
    bytes: &[u8],
    enable_icc: bool,
    monitor_icc: Option<&[u8]>,
    exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    if bytes.is_empty() {
        return Err(DecodeError::EmptyInput);
    }

    let (dec, info, frame_bytes) = create_anim_decoder(bytes)?;
    let icc = if enable_icc {
        extract_webp_icc(dec.0)
    } else {
        None
    };

    let (frames, icc_applied) = decode_webp_frames(
        dec.0,
        &info,
        frame_bytes,
        (icc.as_deref(), monitor_icc),
        &exif,
    );
    if frames.is_empty() {
        return Err(DecodeError::WebpFailed("no frames decoded".to_owned()));
    }

    Ok(DecodedImage {
        frames,
        decoder_name: "libwebp (C FFI)",
        exif,
        has_icc: icc_applied,
    })
}

fn create_anim_decoder(
    bytes: &[u8],
) -> Result<(AnimDecoderGuard, WebPAnimInfo, usize), DecodeError> {
    let webp_data = WebPData {
        bytes: bytes.as_ptr(),
        size: bytes.len(),
    };

    // SAFETY: `WebPAnimDecoderOptions` is a C POD struct initialized by `WebPAnimDecoderOptionsInit`.
    let mut options: WebPAnimDecoderOptions = unsafe { std::mem::zeroed() };
    // SAFETY: Valid mutable pointer passed to libwebp init function.
    if unsafe { WebPAnimDecoderOptionsInit(&mut options) } == 0 {
        return Err(DecodeError::WebpFailed(
            "WebPAnimDecoderOptionsInit failed".to_owned(),
        ));
    }
    options.color_mode = MODE_bgrA;
    options.use_threads = 1;

    // SAFETY: `webp_data` points to `bytes` which stays alive for the lifetime of `dec`.
    let dec_ptr = unsafe { WebPAnimDecoderNew(&webp_data, &options) };
    if dec_ptr.is_null() {
        return Err(DecodeError::WebpFailed(
            "WebPAnimDecoderNew failed".to_owned(),
        ));
    }
    let dec = AnimDecoderGuard(dec_ptr);

    // SAFETY: `WebPAnimInfo` is a C POD struct populated by `WebPAnimDecoderGetInfo`.
    let mut info: WebPAnimInfo = unsafe { std::mem::zeroed() };
    // SAFETY: `dec.0` is a valid non-null decoder pointer.
    if unsafe { WebPAnimDecoderGetInfo(dec.0, &mut info) } == 0 {
        return Err(DecodeError::WebpFailed(
            "WebPAnimDecoderGetInfo failed".to_owned(),
        ));
    }

    let pixel_count = validate_dimensions(info.canvas_width, info.canvas_height)?;
    let frame_bytes = pixel_count
        .checked_mul(4)
        .ok_or(DecodeError::DimensionsTooLarge {
            width: info.canvas_width,
            height: info.canvas_height,
        })?;
    Ok((dec, info, frame_bytes))
}

fn decode_webp_frames(
    dec: *mut WebPAnimDecoder,
    info: &WebPAnimInfo,
    frame_bytes: usize,
    icc_pair: (Option<&[u8]>, Option<&[u8]>),
    exif: &ExifSummary,
) -> (Vec<DecodedFrame>, bool) {
    let mut frames = Vec::new();
    let mut prev_ts: c_int = 0;
    let mut total_bytes = 0usize;
    let mut icc_applied = false;

    while frames.len() < MAX_ANIMATION_FRAMES {
        // SAFETY: Valid decoder handle.
        if unsafe { WebPAnimDecoderHasMoreFrames(dec) } == 0 {
            break;
        }
        let mut buf_ptr: *mut u8 = std::ptr::null_mut();
        let mut timestamp: c_int = 0;
        // SAFETY: `buf_ptr` is populated with libwebp's internal frame buffer of `frame_bytes`.
        let ok = unsafe { WebPAnimDecoderGetNext(dec, &mut buf_ptr, &mut timestamp) };
        if ok == 0 || buf_ptr.is_null() {
            break;
        }
        // SAFETY: libwebp guarantees `buf_ptr` points to `canvas_width * canvas_height * 4` bytes.
        let mut pixels = unsafe { std::slice::from_raw_parts(buf_ptr, frame_bytes) }.to_vec();

        if (icc_pair.0.is_some() || icc_pair.1.is_some())
            && let Some(converted) = apply_icc_to_bgra_premul(&pixels, icc_pair.0, icc_pair.1)
        {
            pixels = converted;
            icc_applied = true;
        }

        let raw_delay = u32::try_from(timestamp.saturating_sub(prev_ts).max(0)).unwrap_or(0);
        let delay_ms = if info.frame_count > 1 && raw_delay == 0 {
            100
        } else {
            raw_delay
        };
        prev_ts = timestamp;

        let has_alpha = detect_has_alpha(PixelFormat::Bgra8Premul, &pixels);
        let mut frame = DecodedFrame {
            width: info.canvas_width,
            height: info.canvas_height,
            format: PixelFormat::Bgra8Premul,
            pixels,
            delay_ms,
            has_alpha,
        };
        if info.frame_count <= 1 {
            apply_exif_orientation(&mut frame, exif.orientation);
        }

        total_bytes = total_bytes.saturating_add(frame.byte_size());
        frames.push(frame);
        if total_bytes >= MAX_ANIMATION_BYTES {
            break;
        }
    }
    (frames, icc_applied)
}

fn extract_webp_icc(dec: *mut WebPAnimDecoder) -> Option<Vec<u8>> {
    // SAFETY: `dec` is a valid non-null `WebPAnimDecoder`.
    let demuxer = unsafe { WebPAnimDecoderGetDemuxer(dec) };
    if demuxer.is_null() {
        return None;
    }
    // SAFETY: C POD struct zero-initialized before call.
    let mut iter: WebPChunkIterator = unsafe { std::mem::zeroed() };
    let fourcc = c"ICCP";
    // SAFETY: `demuxer` is valid and `fourcc` is NUL-terminated.
    let found = unsafe { WebPDemuxGetChunk(demuxer, fourcc.as_ptr(), 1, &mut iter) };
    if found == 0 || iter.chunk.bytes.is_null() || iter.chunk.size == 0 {
        return None;
    }
    // SAFETY: `iter.chunk` slice is valid until `WebPDemuxReleaseChunkIterator`.
    let data = unsafe { std::slice::from_raw_parts(iter.chunk.bytes, iter.chunk.size) }.to_vec();
    // SAFETY: Releases demuxer iterator state.
    unsafe { WebPDemuxReleaseChunkIterator(&mut iter) };
    Some(data)
}

fn apply_icc_to_bgra_premul(
    bgra: &[u8],
    src_icc: Option<&[u8]>,
    dst_icc: Option<&[u8]>,
) -> Option<Vec<u8>> {
    let mut rgba = vec![0u8; bgra.len()];
    for (src, dst) in bgra
        .as_chunks::<4>()
        .0
        .iter()
        .zip(rgba.as_chunks_mut::<4>().0.iter_mut())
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
            let a_u16 = u16::from(a);
            dst[0] = ((u16::from(src[2]) * 255) / a_u16).min(255) as u8;
            dst[1] = ((u16::from(src[1]) * 255) / a_u16).min(255) as u8;
            dst[2] = ((u16::from(src[0]) * 255) / a_u16).min(255) as u8;
            dst[3] = a;
        }
    }
    if !apply_icc_rgba8_to(&mut rgba, src_icc, dst_icc) {
        return None;
    }
    Some(rgba8_to_bgra8_premul(&rgba))
}

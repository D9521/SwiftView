//! Isolated MTA COM + Windows Imaging Component (WIC) decoder.
//!
//! Each background decoder thread constructs its own `WicContext` initialized with
//! `COINIT_MULTITHREADED`, strictly isolated from the UI thread's STA / OLE apartment.

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_ContainerFormatIco, GUID_WICPixelFormat32bppPBGRA,
    GUID_WICPixelFormat64bppPRGBAHalf, IWICBitmapFrameDecode, IWICImagingFactory,
    WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom, WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, ExifSummary, MAX_ANIMATION_BYTES,
    MAX_MULTIPAGE_FRAMES, PixelFormat, apply_exif_orientation, detect_has_alpha,
    validate_dimensions,
};

/// RAII guard for MTA COM apartment. Placed AFTER COM interface fields in `WicContext` so
/// Rust's deterministic field-drop order releases `IWICImagingFactory` BEFORE `CoUninitialize`.
struct ComMtaGuard(bool);

impl Drop for ComMtaGuard {
    fn drop(&mut self) {
        if self.0 {
            // SAFETY: Balances the `CoInitializeEx` call made in `WicContext::new_mta` after all
            // COM interface fields declared earlier in `WicContext` have been released.
            unsafe { CoUninitialize() };
        }
    }
}

/// Thread-affine MTA COM + `IWICImagingFactory` owner.
pub struct WicContext {
    factory: IWICImagingFactory,
    _com_guard: ComMtaGuard,
}

impl WicContext {
    /// Initializes COM with `COINIT_MULTITHREADED` on the current thread and creates a
    /// thread-private `IWICImagingFactory`.
    pub fn new_mta() -> Result<Self, DecodeError> {
        // SAFETY: `CoInitializeEx` is safe per-thread; we track `owns_com` so `Drop` only
        // calls `CoUninitialize` when this call actually initialized COM.
        let hr = unsafe { CoInitializeEx(None, COINIT_MULTITHREADED) };
        let owns_com = if hr.is_ok() {
            true
        } else if hr == RPC_E_CHANGED_MODE {
            // Thread already initialized COM in another apartment (e.g., test harness).
            false
        } else {
            return Err(DecodeError::WicFailed(format!(
                "CoInitializeEx(MTA) failed: {hr:?}"
            )));
        };

        let com_guard = ComMtaGuard(owns_com);

        // SAFETY: Standard in-proc WIC factory creation after COM initialization.
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| {
                    DecodeError::WicFailed(format!("Create IWICImagingFactory failed: {e}"))
                })?;

        Ok(Self {
            factory,
            _com_guard: com_guard,
        })
    }

    pub fn decode_bytes(
        &self,
        bytes: &[u8],
        request_hdr: bool,
        exif: ExifSummary,
    ) -> Result<DecodedImage, DecodeError> {
        if bytes.is_empty() {
            return Err(DecodeError::EmptyInput);
        }

        // SAFETY: `SHCreateMemStream` copies `bytes` into an internal COM memory stream.
        let stream = unsafe { SHCreateMemStream(Some(bytes)) }
            .ok_or_else(|| DecodeError::WicFailed("SHCreateMemStream returned null".to_owned()))?;

        // SAFETY: `self.factory` and `stream` are valid COM interfaces on this thread.
        let decoder = unsafe {
            self.factory.CreateDecoderFromStream(
                &stream,
                std::ptr::null(),
                WICDecodeMetadataCacheOnDemand,
            )
        }
        .map_err(|e| DecodeError::WicFailed(format!("CreateDecoderFromStream: {e}")))?;

        // SAFETY: Querying container format and frame count on valid WIC decoder.
        let is_ico = unsafe { decoder.GetContainerFormat() }
            .is_ok_and(|guid| guid == GUID_ContainerFormatIco);
        let raw_count = unsafe { decoder.GetFrameCount() }.unwrap_or(1).max(1);
        let max_frames = if is_ico {
            1
        } else {
            usize::try_from(raw_count)
                .unwrap_or(MAX_MULTIPAGE_FRAMES)
                .min(MAX_MULTIPAGE_FRAMES)
        };

        let mut frames = Vec::with_capacity(max_frames.min(16));
        let mut total_bytes = 0usize;

        for idx in 0..max_frames {
            // SAFETY: `idx < raw_count` for this valid WIC bitmap decoder.
            let frame = match unsafe { decoder.GetFrame(idx as u32) } {
                Ok(f) => f,
                Err(_) if !frames.is_empty() => break,
                Err(e) => return Err(DecodeError::WicFailed(format!("GetFrame({idx}): {e}"))),
            };
            let mut decoded_frame = match convert_wic_frame(&self.factory, &frame, request_hdr) {
                Ok(f) => f,
                Err(_) if !frames.is_empty() => break,
                Err(e) => return Err(e),
            };
            if idx == 0 {
                apply_exif_orientation(&mut decoded_frame, exif.orientation);
            }
            total_bytes = total_bytes.saturating_add(decoded_frame.byte_size());
            frames.push(decoded_frame);
            if total_bytes >= MAX_ANIMATION_BYTES {
                break;
            }
        }

        let decoder_name = if frames.len() > 1 {
            "WIC (Multi-page)"
        } else {
            "WIC"
        };

        Ok(DecodedImage {
            frames,
            decoder_name,
            exif,
            has_icc: false,
        })
    }
}

fn convert_wic_frame(
    factory: &IWICImagingFactory,
    frame: &IWICBitmapFrameDecode,
    request_hdr: bool,
) -> Result<DecodedFrame, DecodeError> {
    let mut width = 0u32;
    let mut height = 0u32;
    // SAFETY: `frame` is a valid COM object; outputs are stack integers.
    unsafe { frame.GetSize(&mut width, &mut height) }
        .map_err(|e| DecodeError::WicFailed(format!("GetSize: {e}")))?;

    let pixel_count = validate_dimensions(width, height)?;
    let (target_guid, pixel_format) = if request_hdr {
        (GUID_WICPixelFormat64bppPRGBAHalf, PixelFormat::Rgba16F)
    } else {
        (GUID_WICPixelFormat32bppPBGRA, PixelFormat::Bgra8Premul)
    };

    // SAFETY: Creating standard WIC format converter.
    let converter = unsafe { factory.CreateFormatConverter() }
        .map_err(|e| DecodeError::WicFailed(format!("CreateFormatConverter: {e}")))?;

    // SAFETY: Initializing format converter from decoded frame to target premultiplied format.
    unsafe {
        converter.Initialize(
            frame,
            &target_guid,
            WICBitmapDitherTypeNone,
            None,
            0.0,
            WICBitmapPaletteTypeCustom,
        )
    }
    .map_err(|e| DecodeError::WicFailed(format!("FormatConverter::Initialize: {e}")))?;

    let bpp = pixel_format.bytes_per_pixel();
    let stride_usize = usize::try_from(width)
        .ok()
        .and_then(|w| w.checked_mul(bpp))
        .ok_or(DecodeError::DimensionsTooLarge { width, height })?;
    let stride = u32::try_from(stride_usize)
        .map_err(|_| DecodeError::DimensionsTooLarge { width, height })?;
    let total_bytes = pixel_count
        .checked_mul(bpp)
        .ok_or(DecodeError::DimensionsTooLarge { width, height })?;

    let mut pixels = vec![0u8; total_bytes];
    // SAFETY: `pixels` length equals `stride * height` and `converter` outputs that exact size.
    unsafe { converter.CopyPixels(std::ptr::null(), stride, &mut pixels) }
        .map_err(|e| DecodeError::WicFailed(format!("CopyPixels: {e}")))?;

    let has_alpha = detect_has_alpha(pixel_format, &pixels);
    Ok(DecodedFrame {
        width,
        height,
        format: pixel_format,
        pixels,
        delay_ms: 0,
        has_alpha,
    })
}

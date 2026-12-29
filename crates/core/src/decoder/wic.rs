//! Isolated MTA COM + Windows Imaging Component (WIC) decoder.
//!
//! Each background decoder thread constructs its own `WicContext` initialized with
//! `COINIT_MULTITHREADED`, strictly isolated from the UI thread's STA / OLE apartment.

use windows::Win32::Foundation::RPC_E_CHANGED_MODE;
use windows::Win32::Graphics::Imaging::{
    CLSID_WICImagingFactory, GUID_WICPixelFormat32bppPBGRA, GUID_WICPixelFormat64bppPRGBAHalf,
    IWICBitmapFrameDecode, IWICImagingFactory, WICBitmapDitherTypeNone, WICBitmapPaletteTypeCustom,
    WICDecodeMetadataCacheOnDemand,
};
use windows::Win32::System::Com::{
    CLSCTX_INPROC_SERVER, COINIT_MULTITHREADED, CoCreateInstance, CoInitializeEx, CoUninitialize,
};
use windows::Win32::UI::Shell::SHCreateMemStream;

use super::pixel::{
    DecodeError, DecodedFrame, DecodedImage, ExifSummary, PixelFormat, apply_exif_orientation,
    validate_dimensions,
};

/// Thread-affine MTA COM + `IWICImagingFactory` owner.
pub struct WicContext {
    factory: IWICImagingFactory,
    owns_com: bool,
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

        // SAFETY: Standard in-proc WIC factory creation after COM initialization.
        let factory: IWICImagingFactory =
            unsafe { CoCreateInstance(&CLSID_WICImagingFactory, None, CLSCTX_INPROC_SERVER) }
                .map_err(|e| {
                    if owns_com {
                        // SAFETY: Balances successful `CoInitializeEx` on early error.
                        unsafe { CoUninitialize() };
                    }
                    DecodeError::WicFailed(format!("Create IWICImagingFactory failed: {e}"))
                })?;

        Ok(Self { factory, owns_com })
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

        // SAFETY: Frame 0 exists for any valid decoded image container.
        let frame = unsafe { decoder.GetFrame(0) }
            .map_err(|e| DecodeError::WicFailed(format!("GetFrame(0): {e}")))?;

        let mut decoded_frame = convert_wic_frame(&self.factory, &frame, request_hdr)?;
        apply_exif_orientation(&mut decoded_frame, exif.orientation);

        Ok(DecodedImage {
            frames: vec![decoded_frame],
            decoder_name: "WIC",
            exif,
            has_icc: false,
        })
    }
}

impl Drop for WicContext {
    fn drop(&mut self) {
        if self.owns_com {
            // SAFETY: Balances the `CoInitializeEx` call made in `new_mta`.
            unsafe { CoUninitialize() };
        }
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

    Ok(DecodedFrame {
        width,
        height,
        format: pixel_format,
        pixels,
        delay_ms: 0,
    })
}

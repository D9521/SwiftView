//! Shared Direct3D11 / DXGI / Direct2D 1.1 / DirectWrite device manager and per-window
//! Flip-Model SwapChain targets.

use windows::Win32::Foundation::{D2DERR_RECREATE_TARGET, HMODULE, HWND, RECT};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_CANNOT_DRAW, D2D1_BITMAP_OPTIONS_TARGET, D2D1_BITMAP_PROPERTIES1,
    D2D1_DEVICE_CONTEXT_OPTIONS_NONE, D2D1_FACTORY_TYPE_SINGLE_THREADED, D2D1CreateFactory,
    ID2D1Bitmap1, ID2D1Device, ID2D1DeviceContext, ID2D1Factory1,
};
use windows::Win32::Graphics::Direct3D::{
    D3D_DRIVER_TYPE, D3D_DRIVER_TYPE_HARDWARE, D3D_DRIVER_TYPE_UNKNOWN, D3D_DRIVER_TYPE_WARP,
    D3D_FEATURE_LEVEL_10_0, D3D_FEATURE_LEVEL_10_1, D3D_FEATURE_LEVEL_11_0, D3D_FEATURE_LEVEL_11_1,
};
use windows::Win32::Graphics::Direct3D11::{
    D3D11_CREATE_DEVICE_BGRA_SUPPORT, D3D11_SDK_VERSION, D3D11CreateDevice, ID3D11Device,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory, IDWriteFactory,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_ALPHA_MODE_IGNORE, DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709,
    DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020, DXGI_FORMAT, DXGI_FORMAT_B8G8R8A8_UNORM,
    DXGI_FORMAT_R16G16B16A16_FLOAT, DXGI_SAMPLE_DESC,
};
use windows::Win32::Graphics::Dxgi::{
    CreateDXGIFactory2, DXGI_CREATE_FACTORY_FLAGS, DXGI_ERROR_DEVICE_REMOVED,
    DXGI_ERROR_DEVICE_RESET, DXGI_GPU_PREFERENCE_MINIMUM_POWER, DXGI_MWA_NO_ALT_ENTER,
    DXGI_PRESENT, DXGI_SCALING_NONE, DXGI_SWAP_CHAIN_DESC1, DXGI_SWAP_EFFECT_FLIP_DISCARD,
    DXGI_USAGE_RENDER_TARGET_OUTPUT, IDXGIAdapter, IDXGIAdapter1, IDXGIDevice, IDXGIFactory2,
    IDXGIFactory6, IDXGIOutput6, IDXGISurface, IDXGISwapChain1, IDXGISwapChain3,
};
use windows::Win32::Graphics::Gdi::{MONITOR_DEFAULTTONEAREST, MonitorFromWindow};
use windows::Win32::UI::WindowsAndMessaging::GetClientRect;
use windows::core::{Error as WinError, Interface, Result as WinResult};

/// Hard cap for a single Direct2D GPU bitmap tile dimension (Requirement #5).
pub const MAX_TILE_EDGE_PX: u32 = 8192;

/// Returns `true` if a Direct2D / DXGI error requires full GPU device recreation.
#[must_use]
pub fn is_device_lost(err: &WinError) -> bool {
    let code = err.code();
    code == D2DERR_RECREATE_TARGET
        || code == DXGI_ERROR_DEVICE_REMOVED
        || code == DXGI_ERROR_DEVICE_RESET
}

/// Process-wide shared Direct2D / DirectWrite / D3D11 / DXGI factories and GPU device.
pub struct GraphicsContext {
    pub d2d_factory: ID2D1Factory1,
    pub dwrite_factory: IDWriteFactory,
    pub d3d_device: ID3D11Device,
    pub dxgi_factory: IDXGIFactory2,
    pub d2d_device: ID2D1Device,
    pub max_tile_size: u32,
}

impl GraphicsContext {
    pub fn new() -> WinResult<Self> {
        // SAFETY: Single-threaded D2D1 factory used strictly on the main UI thread.
        let d2d_factory: ID2D1Factory1 =
            unsafe { D2D1CreateFactory(D2D1_FACTORY_TYPE_SINGLE_THREADED, None)? };
        // SAFETY: Shared DirectWrite factory for crisp UI typography.
        let dwrite_factory: IDWriteFactory =
            unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED)? };

        let (d3d_device, dxgi_factory, d2d_device, max_tile_size) =
            create_gpu_device_bundle(&d2d_factory)?;

        Ok(Self {
            d2d_factory,
            dwrite_factory,
            d3d_device,
            dxgi_factory,
            d2d_device,
            max_tile_size,
        })
    }

    /// Rebuilds the device-dependent D3D11/DXGI/D2D1 device after `D2DERR_RECREATE_TARGET`.
    pub fn recreate_device(&mut self) -> WinResult<()> {
        let (d3d_device, dxgi_factory, d2d_device, max_tile_size) =
            create_gpu_device_bundle(&self.d2d_factory)?;
        self.d3d_device = d3d_device;
        self.dxgi_factory = dxgi_factory;
        self.d2d_device = d2d_device;
        self.max_tile_size = max_tile_size;
        Ok(())
    }

    /// Flushes D3D11/D2D1 deferred destruction queues immediately so a closed secondary window
    /// (such as `F5` settings) releases its SwapChain and GDI/USER resources without leaking.
    pub fn flush_deferred_releases(&self) {
        // SAFETY: Flushing immediate context and clearing idle D2D caches on the UI thread.
        unsafe {
            self.d2d_device.ClearResources(0);
            if let Ok(ctx) = self.d3d_device.GetImmediateContext() {
                ctx.ClearState();
                ctx.Flush();
            }
        }
    }

    /// Updates `max_tile_size` from a live `ID2D1DeviceContext` without allocating a probe context.
    pub fn sync_max_tile_size(&mut self, dc: &ID2D1DeviceContext) {
        // SAFETY: Valid Direct2D DeviceContext query.
        let hw_max = unsafe { dc.GetMaximumBitmapSize() };
        self.max_tile_size = hw_max.clamp(2048, MAX_TILE_EDGE_PX);
    }

    /// Detects whether the monitor currently hosting `hwnd` has Windows HDR (BT.2020 PQ) active.
    #[must_use]
    pub fn is_hdr_supported_for_hwnd(&self, hwnd: HWND) -> bool {
        // SAFETY: `MonitorFromWindow` accepts any valid HWND.
        let target_mon = unsafe { MonitorFromWindow(hwnd, MONITOR_DEFAULTTONEAREST) };
        let Ok(dxgi_dev) = self.d3d_device.cast::<IDXGIDevice>() else {
            return false;
        };
        // SAFETY: Standard DXGI adapter enumeration.
        let Ok(adapter) = (unsafe { dxgi_dev.GetAdapter() }) else {
            return false;
        };

        for idx in 0..8u32 {
            // SAFETY: Enumerating adapter outputs until `DXGI_ERROR_NOT_FOUND`.
            let Ok(output) = (unsafe { adapter.EnumOutputs(idx) }) else {
                break;
            };
            let Ok(output6) = output.cast::<IDXGIOutput6>() else {
                continue;
            };
            // SAFETY: `GetDesc1` reads monitor handle and active DXGI color space.
            let Ok(desc) = (unsafe { output6.GetDesc1() }) else {
                continue;
            };
            if desc.Monitor == target_mon {
                return desc.ColorSpace == DXGI_COLOR_SPACE_RGB_FULL_G2084_NONE_P2020;
            }
        }
        false
    }
}

fn create_gpu_device_bundle(
    d2d_factory: &ID2D1Factory1,
) -> WinResult<(ID3D11Device, IDXGIFactory2, ID2D1Device, u32)> {
    // SAFETY: Creating DXGI factory to prefer the already-awake low-power iGPU on hybrid laptops.
    let dxgi_factory: IDXGIFactory2 = unsafe { CreateDXGIFactory2(DXGI_CREATE_FACTORY_FLAGS(0))? };
    let d3d_device = create_d3d11_device(&dxgi_factory)?;
    let dxgi_device: IDXGIDevice = d3d_device.cast()?;
    // SAFETY: Creating Direct2D 1.1 device bound to the D3D11 DXGI device.
    let d2d_device = unsafe { d2d_factory.CreateDevice(&dxgi_device)? };

    Ok((d3d_device, dxgi_factory, d2d_device, MAX_TILE_EDGE_PX))
}

fn create_d3d11_device(dxgi_factory: &IDXGIFactory2) -> WinResult<ID3D11Device> {
    // Prefer the minimum-power integrated GPU so hybrid laptops don't cold-wake a sleeping dGPU.
    if let Ok(factory6) = dxgi_factory.cast::<IDXGIFactory6>()
        && let Ok(adapter1) =
            // SAFETY: Standard DXGI 1.6 GPU preference enumeration.
            unsafe {
                factory6.EnumAdapterByGpuPreference::<IDXGIAdapter1>(
                    0,
                    DXGI_GPU_PREFERENCE_MINIMUM_POWER,
                )
            }
        && let Ok(adapter) = adapter1.cast::<IDXGIAdapter>()
        && let Ok(dev) = try_create_d3d11(Some(&adapter), D3D_DRIVER_TYPE_UNKNOWN)
    {
        return Ok(dev);
    }

    if let Ok(dev) = try_create_d3d11(None, D3D_DRIVER_TYPE_HARDWARE) {
        return Ok(dev);
    }
    try_create_d3d11(None, D3D_DRIVER_TYPE_WARP)
}

fn try_create_d3d11(
    adapter: Option<&IDXGIAdapter>,
    driver: D3D_DRIVER_TYPE,
) -> WinResult<ID3D11Device> {
    let levels = [
        D3D_FEATURE_LEVEL_11_1,
        D3D_FEATURE_LEVEL_11_0,
        D3D_FEATURE_LEVEL_10_1,
        D3D_FEATURE_LEVEL_10_0,
    ];
    let mut device: Option<ID3D11Device> = None;
    // SAFETY: Standard D3D11 device creation with BGRA support for Direct2D interop.
    unsafe {
        D3D11CreateDevice(
            adapter,
            driver,
            HMODULE::default(),
            D3D11_CREATE_DEVICE_BGRA_SUPPORT,
            Some(&levels),
            D3D11_SDK_VERSION,
            Some(&mut device),
            None,
            None,
        )?;
    }
    device.ok_or_else(WinError::from_thread)
}

/// Per-window DXGI Flip-Model SwapChain + Direct2D DeviceContext target.
///
/// Explicitly detaches its backbuffer target on `Drop` so closing the `F5` settings window
/// releases 100% of its SwapChain / DeviceContext resources immediately.
pub struct WindowSwapTarget {
    pub swap_chain: IDXGISwapChain1,
    pub dc: ID2D1DeviceContext,
    back_buffer: Option<ID2D1Bitmap1>,
    pub width_px: u32,
    pub height_px: u32,
    pub dpi: f32,
    pub is_hdr: bool,
}

impl WindowSwapTarget {
    pub fn create(
        gfx: &GraphicsContext,
        hwnd: HWND,
        dpi: f32,
        enable_hdr: bool,
    ) -> WinResult<Self> {
        let (width_px, height_px) = client_size_px(hwnd);
        let format = if enable_hdr {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        };

        let desc = DXGI_SWAP_CHAIN_DESC1 {
            Width: width_px,
            Height: height_px,
            Format: format,
            Stereo: false.into(),
            SampleDesc: DXGI_SAMPLE_DESC {
                Count: 1,
                Quality: 0,
            },
            BufferUsage: DXGI_USAGE_RENDER_TARGET_OUTPUT,
            BufferCount: 2,
            Scaling: DXGI_SCALING_NONE,
            SwapEffect: DXGI_SWAP_EFFECT_FLIP_DISCARD,
            AlphaMode: DXGI_ALPHA_MODE_IGNORE,
            Flags: 0,
        };

        // SAFETY: Valid HWND, D3D11 device, and Flip-Model swap chain description.
        let swap_chain = unsafe {
            gfx.dxgi_factory
                .CreateSwapChainForHwnd(&gfx.d3d_device, hwnd, &desc, None, None)?
        };
        // SAFETY: Suppress DXGI's automatic Alt+Enter fullscreen takeover.
        let _mwa = unsafe {
            gfx.dxgi_factory
                .MakeWindowAssociation(hwnd, DXGI_MWA_NO_ALT_ENTER)
        };

        if enable_hdr && let Ok(sc3) = swap_chain.cast::<IDXGISwapChain3>() {
            // SAFETY: scRGB linear float16 color space for HDR swap chains.
            let _cs = unsafe { sc3.SetColorSpace1(DXGI_COLOR_SPACE_RGB_FULL_G10_NONE_P709) };
        }

        // SAFETY: Creating per-window Direct2D DeviceContext from shared `ID2D1Device`.
        let dc = unsafe {
            gfx.d2d_device
                .CreateDeviceContext(D2D1_DEVICE_CONTEXT_OPTIONS_NONE)?
        };
        let safe_dpi = dpi.max(96.0);

        let mut target = Self {
            swap_chain,
            dc,
            back_buffer: None,
            width_px,
            height_px,
            dpi: safe_dpi,
            is_hdr: enable_hdr,
        };
        target.bind_back_buffer(format)?;
        Ok(target)
    }

    #[must_use]
    pub fn size_dip(&self) -> (f32, f32) {
        let scale = self.dpi / 96.0;
        (self.width_px as f32 / scale, self.height_px as f32 / scale)
    }

    pub fn resize(
        &mut self,
        gfx: &GraphicsContext,
        width_px: u32,
        height_px: u32,
        dpi: f32,
    ) -> WinResult<()> {
        let w = width_px.max(1);
        let h = height_px.max(1);
        let safe_dpi = dpi.max(96.0);
        if w == self.width_px && h == self.height_px && (safe_dpi - self.dpi).abs() < 0.1 {
            return Ok(());
        }

        // Release all references to swap chain buffers and flush deferred GPU work before `ResizeBuffers`.
        // SAFETY: Detaching target before releasing `ID2D1Bitmap1`.
        unsafe { self.dc.SetTarget(None) };
        self.back_buffer = None;
        gfx.flush_deferred_releases();

        let format = if self.is_hdr {
            DXGI_FORMAT_R16G16B16A16_FLOAT
        } else {
            DXGI_FORMAT_B8G8R8A8_UNORM
        };

        // SAFETY: All outstanding backbuffer COM references have been released and flushed above.
        unsafe {
            self.swap_chain.ResizeBuffers(
                0,
                w,
                h,
                format,
                windows::Win32::Graphics::Dxgi::DXGI_SWAP_CHAIN_FLAG(0),
            )?;
        }

        self.width_px = w;
        self.height_px = h;
        self.dpi = safe_dpi;
        self.bind_back_buffer(format)
    }

    pub fn present(&self) -> WinResult<()> {
        // SAFETY: Presenting swap chain with VSync interval 1.
        unsafe { self.swap_chain.Present(1, DXGI_PRESENT(0)).ok() }
    }

    fn bind_back_buffer(&mut self, format: DXGI_FORMAT) -> WinResult<()> {
        // SAFETY: Buffer 0 is the Flip-Model backbuffer surface.
        let surface: IDXGISurface = unsafe { self.swap_chain.GetBuffer(0)? };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: self.dpi,
            dpiY: self.dpi,
            bitmapOptions: D2D1_BITMAP_OPTIONS_TARGET | D2D1_BITMAP_OPTIONS_CANNOT_DRAW,
            ..D2D1_BITMAP_PROPERTIES1::default()
        };

        // SAFETY: Creating D2D target bitmap wrapping the DXGI swap chain backbuffer.
        let bmp = unsafe {
            self.dc
                .CreateBitmapFromDxgiSurface(&surface, Some(&props))?
        };
        // SAFETY: Binding target bitmap and synchronizing HiDPI scale on the context.
        unsafe {
            self.dc.SetTarget(&bmp);
            self.dc.SetDpi(self.dpi, self.dpi);
        }
        self.back_buffer = Some(bmp);
        Ok(())
    }
}

impl Drop for WindowSwapTarget {
    fn drop(&mut self) {
        // Detach target before releasing backbuffer and swap chain to guarantee zero GPU leaks.
        // SAFETY: `self.dc` is valid during Drop.
        unsafe { self.dc.SetTarget(None) };
        self.back_buffer = None;
    }
}

#[must_use]
pub fn client_size_px_raw(hwnd: HWND) -> (u32, u32) {
    let mut rc = RECT::default();
    // SAFETY: Standard Win32 client rect query.
    let _ok = unsafe { GetClientRect(hwnd, &mut rc) };
    let w = (rc.right - rc.left).max(0) as u32;
    let h = (rc.bottom - rc.top).max(0) as u32;
    (w, h)
}

#[must_use]
pub fn client_size_px(hwnd: HWND) -> (u32, u32) {
    let (w, h) = client_size_px_raw(hwnd);
    (w.max(1), h.max(1))
}

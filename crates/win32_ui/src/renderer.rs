//! Direct2D tiled GPU bitmap upload, viewport culling, and pixel-aligned high-quality drawing.

use std::collections::HashMap;

use swiftview_core::decoder::{DecodedFrame, PixelFormat};
use swiftview_core::viewport::{ContentRect, FlipState, Rotation};
use windows::Win32::Graphics::Direct2D::Common::{
    D2D_RECT_F, D2D_SIZE_U, D2D1_ALPHA_MODE_PREMULTIPLIED, D2D1_PIXEL_FORMAT,
};
use windows::Win32::Graphics::Direct2D::{
    D2D1_BITMAP_OPTIONS_NONE, D2D1_BITMAP_PROPERTIES1, D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC,
    D2D1_INTERPOLATION_MODE_LINEAR, ID2D1Bitmap1, ID2D1DeviceContext,
};
use windows::Win32::Graphics::Dxgi::Common::{
    DXGI_FORMAT_B8G8R8A8_UNORM, DXGI_FORMAT_R16G16B16A16_FLOAT,
};
use windows::core::Result as WinResult;
use windows_numerics::Matrix3x2;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TileRect {
    pub x: u32,
    pub y: u32,
    pub width: u32,
    pub height: u32,
}

/// Computes deterministic non-overlapping tile regions covering `width x height`,
/// guaranteeing each tile edge is `<= max_tile_edge` (Requirement #5).
#[must_use]
pub fn compute_tile_grid(width: u32, height: u32, max_tile_edge: u32) -> Vec<TileRect> {
    if width == 0 || height == 0 {
        return Vec::new();
    }
    let limit = max_tile_edge.max(256);
    let mut tiles = Vec::new();
    let mut y = 0u32;
    while y < height {
        let th = (height - y).min(limit);
        let mut x = 0u32;
        while x < width {
            let tw = (width - x).min(limit);
            tiles.push(TileRect {
                x,
                y,
                width: tw,
                height: th,
            });
            x = x.saturating_add(tw);
        }
        y = y.saturating_add(th);
    }
    tiles
}

pub struct GpuTile {
    pub rect: TileRect,
    pub bitmap: ID2D1Bitmap1,
}

/// One uploaded image frame split into 1 or more GPU bitmaps (tiling for >8192px webtoons).
pub struct TiledGpuImage {
    pub width: u32,
    pub height: u32,
    pub gpu_bytes: usize,
    pub tiles: Vec<GpuTile>,
}

#[derive(Debug, Clone, Copy)]
pub struct DrawImageParams {
    pub dest_px: ContentRect,
    pub viewport_px: (f32, f32),
    pub dpi: f32,
    pub rotation: Rotation,
    pub flip: FlipState,
    pub high_quality: bool,
}

impl TiledGpuImage {
    pub fn upload(
        dc: &ID2D1DeviceContext,
        frame: &DecodedFrame,
        max_tile_edge: u32,
    ) -> WinResult<Self> {
        let bpp = frame.format.bytes_per_pixel();
        let dxgi_format = match frame.format {
            PixelFormat::Bgra8Premul => DXGI_FORMAT_B8G8R8A8_UNORM,
            PixelFormat::Rgba16F => DXGI_FORMAT_R16G16B16A16_FLOAT,
        };
        let props = D2D1_BITMAP_PROPERTIES1 {
            pixelFormat: D2D1_PIXEL_FORMAT {
                format: dxgi_format,
                alphaMode: D2D1_ALPHA_MODE_PREMULTIPLIED,
            },
            dpiX: 96.0,
            dpiY: 96.0,
            bitmapOptions: D2D1_BITMAP_OPTIONS_NONE,
            ..D2D1_BITMAP_PROPERTIES1::default()
        };

        let full_stride = (frame.width as usize).saturating_mul(bpp);
        let grid = compute_tile_grid(frame.width, frame.height, max_tile_edge);
        let mut tiles = Vec::with_capacity(grid.len());
        let mut gpu_bytes = 0usize;

        for tile in grid {
            let bmp = upload_single_tile(dc, frame, tile, bpp, full_stride, &props)?;
            gpu_bytes = gpu_bytes.saturating_add(
                (tile.width as usize)
                    .saturating_mul(tile.height as usize)
                    .saturating_mul(bpp),
            );
            tiles.push(GpuTile {
                rect: tile,
                bitmap: bmp,
            });
        }

        Ok(Self {
            width: frame.width,
            height: frame.height,
            gpu_bytes,
            tiles,
        })
    }

    /// Draws only tiles intersecting the physical viewport `[0..vp_w_px, 0..vp_h_px]`,
    /// aligned to physical pixels with optional rotation/flip transform.
    pub fn draw(&self, dc: &ID2D1DeviceContext, params: DrawImageParams) {
        let dest = params.dest_px;
        if self.width == 0 || self.height == 0 || dest.width <= 0.0 || dest.height <= 0.0 {
            return;
        }

        let inv_scale = 1.0 / (params.dpi / 96.0).max(0.5);
        let interp = if params.high_quality {
            D2D1_INTERPOLATION_MODE_HIGH_QUALITY_CUBIC
        } else {
            D2D1_INTERPOLATION_MODE_LINEAR
        };

        let has_transform =
            params.rotation != Rotation::Deg0 || params.flip.horizontal || params.flip.vertical;
        if has_transform {
            let cx = (dest.x + dest.width * 0.5) * inv_scale;
            let cy = (dest.y + dest.height * 0.5) * inv_scale;
            let xform = build_center_transform(cx, cy, params.rotation, params.flip);
            // SAFETY: Setting affine transform on active Direct2D DeviceContext.
            unsafe { dc.SetTransform(&xform) };
        }

        let (draw_w, draw_h) = if params.rotation.swaps_axes() {
            (dest.height, dest.width)
        } else {
            (dest.width, dest.height)
        };
        let ox = dest.x + (dest.width - draw_w) * 0.5;
        let oy = dest.y + (dest.height - draw_h) * 0.5;
        let sx = draw_w / self.width as f32;
        let sy = draw_h / self.height as f32;

        for tile in &self.tiles {
            let l = (ox + tile.rect.x as f32 * sx).floor();
            let t = (oy + tile.rect.y as f32 * sy).floor();
            let r = (ox + (tile.rect.x + tile.rect.width) as f32 * sx).ceil();
            let b = (oy + (tile.rect.y + tile.rect.height) as f32 * sy).ceil();
            if !has_transform
                && (r < 0.0 || b < 0.0 || l > params.viewport_px.0 || t > params.viewport_px.1)
            {
                continue;
            }
            let dst_rect = D2D_RECT_F {
                left: l * inv_scale,
                top: t * inv_scale,
                right: r * inv_scale,
                bottom: b * inv_scale,
            };
            // SAFETY: Drawing valid GPU tile bitmap into snapped DIP coordinates.
            unsafe { dc.DrawBitmap(&tile.bitmap, Some(&dst_rect), 1.0, interp, None, None) };
        }

        if has_transform {
            let identity = Matrix3x2::identity();
            // SAFETY: Restoring identity transform for subsequent UI overlay rendering.
            unsafe { dc.SetTransform(&identity) };
        }
    }
}

fn upload_single_tile(
    dc: &ID2D1DeviceContext,
    frame: &DecodedFrame,
    tile: TileRect,
    bpp: usize,
    full_stride: usize,
    props: &D2D1_BITMAP_PROPERTIES1,
) -> WinResult<ID2D1Bitmap1> {
    let size = D2D_SIZE_U {
        width: tile.width,
        height: tile.height,
    };
    if tile.x == 0 && tile.width == frame.width {
        let start = (tile.y as usize).saturating_mul(full_stride);
        let ptr = frame.pixels.as_ptr().wrapping_add(start);
        // SAFETY: `tile` spans full width; `start + tile.height * full_stride <= frame.pixels.len()`.
        return unsafe { dc.CreateBitmap(size, Some(ptr.cast()), full_stride as u32, props) };
    }

    let tile_stride = (tile.width as usize).saturating_mul(bpp);
    let mut sub = Vec::with_capacity(tile_stride.saturating_mul(tile.height as usize));
    for row in 0..tile.height as usize {
        let off = (tile.y as usize + row)
            .saturating_mul(full_stride)
            .saturating_add((tile.x as usize).saturating_mul(bpp));
        if let Some(slice) = frame.pixels.get(off..off + tile_stride) {
            sub.extend_from_slice(slice);
        }
    }
    // SAFETY: `sub` has exact size `tile.height * tile_stride`.
    unsafe { dc.CreateBitmap(size, Some(sub.as_ptr().cast()), tile_stride as u32, props) }
}

fn build_center_transform(cx: f32, cy: f32, rotation: Rotation, flip: FlipState) -> Matrix3x2 {
    let sx = if flip.horizontal { -1.0 } else { 1.0 };
    let sy = if flip.vertical { -1.0 } else { 1.0 };
    let (cos_a, sin_a) = match rotation {
        Rotation::Deg0 => (1.0f32, 0.0f32),
        Rotation::Deg90 => (0.0, 1.0),
        Rotation::Deg180 => (-1.0, 0.0),
        Rotation::Deg270 => (0.0, -1.0),
    };

    // Compose T(-c) * Scale(sx, sy) * Rot(a) * T(+c)
    let m11 = sx * cos_a;
    let m12 = sx * sin_a;
    let m21 = -sy * sin_a;
    let m22 = sy * cos_a;
    let m31 = cx - cx * m11 - cy * m21;
    let m32 = cy - cx * m12 - cy * m22;

    Matrix3x2 {
        m11,
        m12,
        m21,
        m22,
        m31,
        m32,
    }
}

/// Bounded GPU texture cache keyed by `(source_id, page_index, frame_index)` enforcing
/// BOTH an entry-count cap AND a hard VRAM byte ceiling so gigapixel images never blow VRAM.
pub struct GpuTextureCache {
    max_entries: usize,
    max_bytes: usize,
    current_bytes: usize,
    tick: u64,
    items: HashMap<(u64, usize, usize), (TiledGpuImage, u64)>,
}

impl GpuTextureCache {
    #[must_use]
    pub fn new(max_entries: usize, max_bytes: usize) -> Self {
        Self {
            max_entries: max_entries.max(4),
            max_bytes: max_bytes.max(64 * 1024 * 1024),
            current_bytes: 0,
            tick: 0,
            items: HashMap::new(),
        }
    }

    pub fn set_max_bytes(&mut self, max_bytes: usize) {
        self.max_bytes = max_bytes.max(64 * 1024 * 1024);
        self.evict_to_limits(None);
    }

    pub fn clear(&mut self) {
        self.items.clear();
        self.current_bytes = 0;
    }

    pub fn remove_source(&mut self, source_id: u64) {
        self.items.retain(|&(sid, _, _), _| sid != source_id);
        self.current_bytes = self.items.values().map(|(img, _)| img.gpu_bytes).sum();
    }

    pub fn get_or_upload(
        &mut self,
        key: (u64, usize, usize),
        dc: &ID2D1DeviceContext,
        frame: &DecodedFrame,
        max_tile_edge: u32,
    ) -> WinResult<&TiledGpuImage> {
        self.tick = self.tick.saturating_add(1);
        let now_tick = self.tick;

        if !self.items.contains_key(&key) {
            let uploaded = TiledGpuImage::upload(dc, frame, max_tile_edge)?;
            self.current_bytes = self.current_bytes.saturating_add(uploaded.gpu_bytes);
            self.items.insert(key, (uploaded, now_tick));
            self.evict_to_limits(Some(key));
        } else if let Some((_, ts)) = self.items.get_mut(&key) {
            *ts = now_tick;
        }

        // Key was just verified/inserted above.
        match self.items.get(&key) {
            Some((img, _)) => Ok(img),
            None => Err(windows::core::Error::from_thread()),
        }
    }

    fn evict_to_limits(&mut self, keep_key: Option<(u64, usize, usize)>) {
        while self.items.len() > self.max_entries || self.current_bytes > self.max_bytes {
            let victim = self
                .items
                .iter()
                .filter(|&(&k, _)| Some(k) != keep_key)
                .min_by_key(|(_, (_, ts))| *ts)
                .map(|(&k, _)| k);
            let Some(k) = victim else {
                break;
            };
            if let Some((img, _)) = self.items.remove(&k) {
                self.current_bytes = self.current_bytes.saturating_sub(img.gpu_bytes);
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn texture_tiling_splits_ultra_tall_webtoon_within_limit() {
        let tiles = compute_tile_grid(1200, 19_500, 8192);
        assert_eq!(tiles.len(), 3);
        assert_eq!(
            tiles[0],
            TileRect {
                x: 0,
                y: 0,
                width: 1200,
                height: 8192
            }
        );
        assert_eq!(
            tiles[1],
            TileRect {
                x: 0,
                y: 8192,
                width: 1200,
                height: 8192
            }
        );
        assert_eq!(
            tiles[2],
            TileRect {
                x: 0,
                y: 16_384,
                width: 1200,
                height: 3116
            }
        );
        for t in &tiles {
            assert!(t.width <= 8192 && t.height <= 8192);
        }
    }

    #[test]
    fn texture_tiling_splits_both_axes_for_gigapixel_canvas() {
        let tiles = compute_tile_grid(10_000, 10_000, 8192);
        assert_eq!(tiles.len(), 4);
        let covered: u64 = tiles
            .iter()
            .map(|t| u64::from(t.width) * u64::from(t.height))
            .sum();
        assert_eq!(covered, 100_000_000);
    }
}

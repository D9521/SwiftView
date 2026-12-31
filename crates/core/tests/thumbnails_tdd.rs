use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftview_core::cache::{
    DEFAULT_THUMB_MAX_EDGE, PageCache, ThumbnailCache, ThumbnailFrame, ThumbnailPool,
    ThumbnailScheduleRequest, ThumbnailState, compute_thumb_dimensions,
    downsample_frame_to_thumbnail,
};
use swiftview_core::decoder::{
    DecodeOptions, DecodedFrame, DecodedImage, ExifSummary, PixelFormat,
};
use swiftview_core::source::{ImageSource, open_source};

struct TempDirGuard(PathBuf);

impl TempDirGuard {
    fn new(prefix: &str) -> std::io::Result<Self> {
        let unique = format!(
            "{prefix}_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap_or_default()
                .as_nanos()
        );
        let dir = std::env::temp_dir().join(unique);
        fs::create_dir_all(&dir)?;
        Ok(Self(dir))
    }

    fn path(&self) -> &Path {
        &self.0
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        drop(fs::remove_dir_all(&self.0));
    }
}

fn make_png_bytes(width: u32, height: u32, rgba: [u8; 4]) -> Result<Vec<u8>, png::EncodingError> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, width, height);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        let mut writer = encoder.write_header()?;
        let mut data = Vec::with_capacity((width * height * 4) as usize);
        for _ in 0..(width * height) {
            data.extend_from_slice(&rgba);
        }
        writer.write_image_data(&data)?;
    }
    Ok(buf)
}

fn make_solid_frame(w: u32, h: u32, bgra: [u8; 4], has_alpha: bool) -> DecodedFrame {
    let mut pixels = Vec::with_capacity((w * h * 4) as usize);
    for _ in 0..(w * h) {
        pixels.extend_from_slice(&bgra);
    }
    DecodedFrame {
        width: w,
        height: h,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha,
    }
}

fn make_thumb_frame(w: u32, h: u32, fill: u8) -> Arc<ThumbnailFrame> {
    Arc::new(ThumbnailFrame {
        width: w,
        height: h,
        pixels: vec![fill; (w as usize) * (h as usize) * 4],
        has_alpha: false,
    })
}

fn drain_pool_into_cache(
    pool: &mut ThumbnailPool,
    thumb_cache: &mut ThumbnailCache,
    expected_len: usize,
    timeout: Duration,
) {
    let deadline = Instant::now() + timeout;
    while Instant::now() < deadline && thumb_cache.len() < expected_len {
        for res in pool.poll_results() {
            match res.outcome {
                Ok(frame) => thumb_cache.insert_ready(res.source_id, res.index, frame, &[]),
                Err(_) => thumb_cache.insert_failed(res.source_id, res.index, &[]),
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
}

#[test]
fn thumbnail_downsample_preserves_aspect_ratio_and_handles_extreme_dimensions() {
    assert_eq!(compute_thumb_dimensions(0, 100, 224), None);
    assert_eq!(compute_thumb_dimensions(100, 0, 224), None);
    assert_eq!(compute_thumb_dimensions(100, 100, 0), None);

    // Small images are never upscaled.
    assert_eq!(compute_thumb_dimensions(80, 60, 224), Some((80, 60)));
    assert_eq!(compute_thumb_dimensions(224, 150, 224), Some((224, 150)));

    // Standard landscape, portrait, ultra-tall webtoon, and ultra-wide panorama.
    assert_eq!(compute_thumb_dimensions(1600, 800, 224), Some((224, 112)));
    assert_eq!(compute_thumb_dimensions(1000, 2000, 224), Some((112, 224)));
    assert_eq!(compute_thumb_dimensions(800, 30_000, 224), Some((6, 224)));
    assert_eq!(compute_thumb_dimensions(24_000, 400, 224), Some((224, 4)));
    assert_eq!(compute_thumb_dimensions(10, 50_000, 224), Some((1, 224)));

    let tall = make_solid_frame(40, 2000, [30, 90, 210, 255], false);
    let thumb = downsample_frame_to_thumbnail(&tall, 200).unwrap();
    assert_eq!((thumb.width, thumb.height), (4, 200));
    assert_eq!(thumb.pixels.len(), 4 * 200 * 4);
    assert_eq!(&thumb.pixels[0..4], &[30, 90, 210, 255]);

    let broken = DecodedFrame {
        width: 64,
        height: 64,
        format: PixelFormat::Bgra8Premul,
        pixels: vec![0; 16],
        delay_ms: 0,
        has_alpha: false,
    };
    assert!(downsample_frame_to_thumbnail(&broken, 32).is_none());
}

#[test]
fn thumbnail_box_filter_eliminates_manga_screentone_moire() {
    let (src_w, src_h) = (256u32, 256u32);
    let mut pixels = Vec::with_capacity((src_w * src_h * 4) as usize);
    for y in 0..src_h {
        for x in 0..src_w {
            let v = if (x + y) % 2 == 0 { 255u8 } else { 0u8 };
            pixels.extend_from_slice(&[v, v, v, 255]);
        }
    }
    let screentone = DecodedFrame {
        width: src_w,
        height: src_h,
        format: PixelFormat::Bgra8Premul,
        pixels,
        delay_ms: 0,
        has_alpha: false,
    };
    let thumb = downsample_frame_to_thumbnail(&screentone, 97).unwrap();
    assert_eq!((thumb.width, thumb.height), (97, 97));
    assert!(!thumb.has_alpha);
    for px in thumb.pixels.as_chunks::<4>().0 {
        let mid_gray = (116..=139).contains(&px[0]) && px[0] == px[1] && px[1] == px[2];
        assert!(mid_gray && px[3] == 255, "drifted pixel: {px:?}");
    }
}

#[test]
fn thumbnail_downsample_preserves_transparent_premul_and_hdr_frames() {
    let mut alpha_pixels = Vec::with_capacity(64 * 64 * 4);
    for y in 0..64u32 {
        let px = if y < 32 {
            [0, 0, 0, 0]
        } else {
            [100, 40, 20, 128]
        };
        for _ in 0..64u32 {
            alpha_pixels.extend_from_slice(&px);
        }
    }
    let alpha_frame = DecodedFrame {
        width: 64,
        height: 64,
        format: PixelFormat::Bgra8Premul,
        pixels: alpha_pixels,
        delay_ms: 0,
        has_alpha: true,
    };
    let alpha_thumb = downsample_frame_to_thumbnail(&alpha_frame, 16).unwrap();
    assert!(alpha_thumb.has_alpha);
    assert!(
        alpha_thumb
            .pixels
            .as_chunks::<4>()
            .0
            .iter()
            .all(|px| px[0] <= px[3] && px[1] <= px[3] && px[2] <= px[3])
    );

    let f16_one = 0x3C00u16.to_le_bytes();
    let mut hdr_pixels = Vec::with_capacity(16 * 16 * 8);
    for _ in 0..(16 * 16 * 4) {
        hdr_pixels.extend_from_slice(&f16_one);
    }
    let hdr_frame = DecodedFrame {
        width: 16,
        height: 16,
        format: PixelFormat::Rgba16F,
        pixels: hdr_pixels,
        delay_ms: 0,
        has_alpha: false,
    };
    let hdr_thumb = downsample_frame_to_thumbnail(&hdr_frame, 8).unwrap();
    assert_eq!((hdr_thumb.width, hdr_thumb.height), (8, 8));
    assert_eq!(&hdr_thumb.pixels[0..4], &[255, 255, 255, 255]);
}

#[test]
fn thumbnail_cache_enforces_entry_and_byte_caps_with_lru() {
    let mut cache = ThumbnailCache::new(3, 10_000);
    let f = make_thumb_frame(10, 10, 0xAA); // 400 bytes each
    for idx in 0..3 {
        cache.insert_ready(1, idx, Arc::clone(&f), &[(1, 0)]);
    }
    assert_eq!((cache.len(), cache.current_bytes()), (3, 1200));

    assert!(matches!(cache.get(1, 1), Some(ThumbnailState::Ready(_))));
    cache.insert_ready(1, 3, Arc::clone(&f), &[(1, 0)]);
    assert_eq!(cache.len(), 3);
    assert!(cache.contains(1, 0) && cache.contains(1, 1) && cache.contains(1, 3));
    assert!(!cache.contains(1, 2));

    let mut byte_cache = ThumbnailCache::new(16, 2200);
    let big = make_thumb_frame(25, 10, 0x55); // 1000 bytes
    for idx in 0..3 {
        byte_cache.insert_ready(1, idx, Arc::clone(&big), &[(1, 0)]);
    }
    assert!(byte_cache.current_bytes() <= 2200);
    assert!(byte_cache.contains(1, 0) && !byte_cache.contains(1, 1) && byte_cache.contains(1, 2));

    byte_cache.insert_failed(1, 9, &[(1, 0)]);
    assert!(matches!(byte_cache.get(1, 9), Some(ThumbnailState::Failed)));

    byte_cache.remove_source(1);
    assert!(byte_cache.is_empty() && byte_cache.current_bytes() == 0);
}

#[test]
fn thumbnail_pool_reuses_page_cache_and_degrades_corrupt_files() {
    let temp = TempDirGuard::new("sv_thumb_reuse").unwrap();
    let valid_png = make_png_bytes(160, 120, [220, 80, 40, 255]).unwrap();
    fs::write(temp.path().join("000.png"), b"\x89PNG\r\n\x1a\ncorrupt").unwrap();
    fs::write(temp.path().join("001.png"), b"\x89PNG\r\n\x1a\ncorrupt2").unwrap();
    for i in 2..4usize {
        fs::write(temp.path().join(format!("{i:03}.png")), &valid_png).unwrap();
    }

    let (boxed_src, _) = open_source(temp.path(), true).unwrap();
    let arc_src: Arc<dyn ImageSource> = Arc::from(boxed_src);

    let mut page_cache = PageCache::new(8 * 1024 * 1024);
    let cached_img = Arc::new(DecodedImage {
        frames: vec![make_solid_frame(120, 80, [10, 200, 30, 255], false)],
        decoder_name: "cached",
        exif: ExifSummary::default(),
        has_icc: false,
    });
    page_cache.insert(1, 0, cached_img, &[(1, 0)]);

    let mut thumb_cache = ThumbnailCache::new(64, 8 * 1024 * 1024);
    let mut pool = ThumbnailPool::new(2, None);
    let req = ThumbnailScheduleRequest {
        source_id: 1,
        source: &arc_src,
        visible_range: 0..4,
        focus_index: 0,
        overscan: 0,
        max_edge: 64,
        options: DecodeOptions::default(),
    };
    pool.schedule_window(&req, &page_cache, &thumb_cache);
    drain_pool_into_cache(&mut pool, &mut thumb_cache, 4, Duration::from_secs(5));

    let Some(ThumbnailState::Ready(frame0)) = thumb_cache.get(1, 0) else {
        panic!("expected Ready thumbnail from PageCache reuse");
    };
    assert_eq!((frame0.width, frame0.height), (64, 43));
    assert_eq!(&frame0.pixels[0..4], &[10, 200, 30, 255]);
    assert!(matches!(
        thumb_cache.get(1, 1),
        Some(ThumbnailState::Failed)
    ));
    assert!(matches!(
        thumb_cache.get(1, 2),
        Some(ThumbnailState::Ready(_))
    ));

    // Re-scheduling the same window must not retry Failed index 1.
    let completed_before = pool.completed_count();
    pool.schedule_window(&req, &page_cache, &thumb_cache);
    std::thread::sleep(Duration::from_millis(30));
    assert!(pool.poll_results().is_empty());
    assert_eq!(pool.completed_count(), completed_before);
}

#[test]
fn thumbnail_pool_generation_cancels_stale_jobs() {
    let temp = TempDirGuard::new("sv_thumb_cancel").unwrap();
    let png = make_png_bytes(160, 160, [50, 180, 90, 255]).unwrap();
    for i in 0..24usize {
        fs::write(temp.path().join(format!("{i:03}.png")), &png).unwrap();
    }
    let (boxed_src, _) = open_source(temp.path(), true).unwrap();
    let arc_src: Arc<dyn ImageSource> = Arc::from(boxed_src);

    let mut pool = ThumbnailPool::new(2, None);
    for i in 0..20usize {
        let _q = pool.enqueue_from_source(
            1,
            i,
            Arc::clone(&arc_src),
            DEFAULT_THUMB_MAX_EDGE,
            DecodeOptions::default(),
        );
    }
    let gen2 = pool.cancel_all();
    assert_eq!(gen2, 2);
    assert!(pool.enqueue_from_source(1, 23, Arc::clone(&arc_src), 64, DecodeOptions::default(),));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got_23 = false;
    while Instant::now() < deadline && !got_23 {
        for res in pool.poll_results() {
            assert_eq!(res.generation, gen2);
            if res.index == 23 {
                assert!(res.outcome.is_ok());
                got_23 = true;
            }
        }
        std::thread::sleep(Duration::from_millis(5));
    }
    assert!(got_23);
    assert!(pool.cancelled_count() > 0);
}

#[test]
fn thumbnail_pool_decodes_from_cbz_archive_source() {
    let temp = TempDirGuard::new("sv_thumb_cbz").unwrap();
    let cbz_path = temp.path().join("manga.cbz");
    let png = make_png_bytes(120, 180, [40, 120, 240, 255]).unwrap();
    {
        let file = File::create(&cbz_path).unwrap();
        let mut zip_w = zip::ZipWriter::new(file);
        let opts = zip::write::SimpleFileOptions::default();
        for name in ["01.png", "02.png", "03.png"] {
            zip_w.start_file(name, opts).unwrap();
            zip_w.write_all(&png).unwrap();
        }
        zip_w.finish().unwrap();
    }

    let (boxed_src, _) = open_source(&cbz_path, true).unwrap();
    let arc_src: Arc<dyn ImageSource> = Arc::from(boxed_src);
    let page_cache = PageCache::new(1024 * 1024);
    let mut thumb_cache = ThumbnailCache::new(16, 1024 * 1024);
    let mut pool = ThumbnailPool::new(1, None);

    let req = ThumbnailScheduleRequest {
        source_id: 7,
        source: &arc_src,
        visible_range: 0..3,
        focus_index: 1,
        overscan: 2,
        max_edge: 96,
        options: DecodeOptions::default(),
    };
    pool.schedule_window(&req, &page_cache, &thumb_cache);
    drain_pool_into_cache(&mut pool, &mut thumb_cache, 3, Duration::from_secs(5));

    assert_eq!(thumb_cache.len(), 3);
    for idx in 0..3 {
        let Some(ThumbnailState::Ready(frame)) = thumb_cache.get(7, idx) else {
            panic!("expected ready CBZ thumbnail at {idx}");
        };
        assert_eq!((frame.width, frame.height), (64, 96));
    }
}

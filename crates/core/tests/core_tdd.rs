use std::fs::{self, File};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::time::{Duration, Instant};

use swiftview_core::cache::{PageCache, PreloadPool};
use swiftview_core::config::{EdgeTurnDebounce, MouseConfig, WheelBehavior};
use swiftview_core::decoder::pixel::detect_has_alpha;
use swiftview_core::decoder::{
    DecodeOptions, DecodedFrame, DecodedImage, ExifSummary, HybridDecoder, ImageDecoder,
    PixelFormat, WicContext,
};
use swiftview_core::source::{
    ImageSource, SourceError, SourceKind, find_adjacent_source, open_source,
};
use swiftview_core::viewport::{
    AlignOnOpen, EdgeLatch, StripLayout, ViewMode, ViewportAction, ViewportController, WHEEL_DELTA,
    ZoomMode, align_anchor_for_cover_toggle, compute_spread, step_page, step_single_page,
};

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

fn make_bmp_bytes(width: u32, height: u32, bgr: [u8; 3]) -> Vec<u8> {
    let row_raw = width * 3;
    let row_stride = (row_raw + 3) & !3;
    let pixel_bytes = row_stride * height;
    let file_size = 54 + pixel_bytes;

    let mut out = Vec::with_capacity(file_size as usize);
    out.extend_from_slice(b"BM");
    out.extend_from_slice(&file_size.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&54u32.to_le_bytes());

    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(width as i32).to_le_bytes());
    out.extend_from_slice(&(height as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&24u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&pixel_bytes.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&2835u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let pad = (row_stride - row_raw) as usize;
    for _ in 0..height {
        for _ in 0..width {
            out.extend_from_slice(&bgr);
        }
        out.extend(std::iter::repeat_n(0u8, pad));
    }
    out
}

fn make_animated_gif_bytes() -> Result<Vec<u8>, gif::EncodingError> {
    let palette = &[0xFF, 0x00, 0x00, 0x00, 0xFF, 0x00];
    let mut out = Vec::new();
    {
        let mut encoder = gif::Encoder::new(&mut out, 4, 4, palette)?;
        let f1 = gif::Frame {
            width: 4,
            height: 4,
            delay: 5,
            buffer: std::borrow::Cow::Owned(vec![0u8; 16]),
            ..gif::Frame::default()
        };
        encoder.write_frame(&f1)?;

        let f2 = gif::Frame {
            width: 4,
            height: 4,
            delay: 8,
            buffer: std::borrow::Cow::Owned(vec![1u8; 16]),
            ..gif::Frame::default()
        };
        encoder.write_frame(&f2)?;
    }
    Ok(out)
}

fn make_synthetic_image(w: u32, h: u32) -> Arc<DecodedImage> {
    let bytes = (w as usize) * (h as usize) * 4;
    Arc::new(DecodedImage {
        frames: vec![DecodedFrame {
            width: w,
            height: h,
            format: PixelFormat::Bgra8Premul,
            pixels: vec![0x80; bytes],
            delay_ms: 0,
            has_alpha: false,
        }],
        decoder_name: "synthetic",
        exif: ExifSummary::default(),
        has_icc: false,
    })
}

const MIN_WEBP_1X1: &[u8] = &[
    b'R', b'I', b'F', b'F', 0x1A, 0x00, 0x00, 0x00, b'W', b'E', b'B', b'P', b'V', b'P', b'8', b'L',
    0x0D, 0x00, 0x00, 0x00, 0x2F, 0x00, 0x00, 0x00, 0x00, 0x07, 0x10, 0x11, 0x11, 0x88, 0x88, 0xFE,
    0x07, 0x00,
];

const MIN_JPEG_1X1: &[u8] = &[
    0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x10, b'J', b'F', b'I', b'F', 0x00, 0x01, 0x01, 0x00, 0x00, 0x01,
    0x00, 0x01, 0x00, 0x00, 0xFF, 0xDB, 0x00, 0x43, 0x00, 0x03, 0x02, 0x02, 0x03, 0x02, 0x02, 0x03,
    0x03, 0x03, 0x03, 0x04, 0x03, 0x03, 0x04, 0x05, 0x08, 0x05, 0x05, 0x04, 0x04, 0x05, 0x0A, 0x07,
    0x07, 0x06, 0x08, 0x0C, 0x0A, 0x0C, 0x0C, 0x0B, 0x0A, 0x0B, 0x0B, 0x0D, 0x0E, 0x12, 0x10, 0x0D,
    0x0E, 0x11, 0x0E, 0x0B, 0x0B, 0x10, 0x16, 0x10, 0x11, 0x13, 0x14, 0x15, 0x15, 0x15, 0x0C, 0x0F,
    0x17, 0x18, 0x16, 0x14, 0x18, 0x12, 0x14, 0x15, 0x14, 0xFF, 0xC0, 0x00, 0x0B, 0x08, 0x00, 0x01,
    0x00, 0x01, 0x01, 0x01, 0x11, 0x00, 0xFF, 0xC4, 0x00, 0x14, 0x00, 0x01, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x09, 0xFF, 0xC4, 0x00, 0x14,
    0x10, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0xFF, 0xDA, 0x00, 0x08, 0x01, 0x01, 0x00, 0x00, 0x3F, 0x00, 0xD2, 0xCF, 0x20, 0xFF,
    0xD9,
];

#[test]
fn folder_and_zip_natural_sort_cjk_and_macos_filter() {
    let temp = TempDirGuard::new("sv_src").unwrap();
    let cjk_dir = temp.path().join("日本語フォルダ_漫畫");
    fs::create_dir_all(&cjk_dir).unwrap();

    let png = make_png_bytes(8, 6, [10, 20, 30, 255]).unwrap();
    for name in [
        "10.png",
        "2.png",
        "1.png",
        "第10頁.png",
        "第2頁.png",
        "readme.txt",
    ] {
        fs::write(cjk_dir.join(name), &png).unwrap();
    }

    let (src, focus) = open_source(&cjk_dir.join("2.png"), true).unwrap();
    assert_eq!(src.kind(), SourceKind::Folder);
    let names: Vec<&str> = src
        .entries()
        .iter()
        .map(|e| e.display_name.as_str())
        .collect();
    assert_eq!(
        names,
        vec!["1.png", "2.png", "10.png", "第2頁.png", "第10頁.png"]
    );
    assert_eq!(focus, 1);

    let cbz_path = temp.path().join("測試漫畫_01.cbz");
    let file = File::create(&cbz_path).unwrap();
    let mut zip_w = zip::ZipWriter::new(file);
    let opts = zip::write::SimpleFileOptions::default();
    for entry_name in [
        "__MACOSX/._1.png",
        "comic/.DS_Store",
        "comic/Thumbs.db",
        "comic/10.png",
        "comic/2.png",
        "comic/1.png",
    ] {
        zip_w.start_file(entry_name, opts).unwrap();
        zip_w.write_all(&png).unwrap();
    }
    zip_w.finish().unwrap();

    let (zip_src, zip_focus) = open_source(&cbz_path, true).unwrap();
    assert_eq!(zip_src.kind(), SourceKind::Zip);
    assert_eq!(zip_focus, 0);
    let zip_names: Vec<&str> = zip_src
        .entries()
        .iter()
        .map(|e| e.display_name.as_str())
        .collect();
    assert_eq!(zip_names, vec!["1.png", "2.png", "10.png"]);
    assert_eq!(zip_src.read_bytes(1).unwrap(), png);
}

#[test]
fn multi_format_decoders_succeed_on_valid_images() {
    let decoder = HybridDecoder;
    let wic = WicContext::new_mta().unwrap();
    let opts = DecodeOptions::default();

    let png_bytes = make_png_bytes(12, 10, [200, 100, 50, 255]).unwrap();
    let png_img = decoder
        .decode(&png_bytes, Some("png"), opts.clone(), Some(&wic))
        .unwrap();
    assert_eq!((png_img.width(), png_img.height()), (12, 10));
    assert_eq!(png_img.decoder_name, "png (Rust)");
    assert_eq!(
        &png_img.primary_frame().unwrap().pixels[0..4],
        &[50, 100, 200, 255]
    );

    let bmp_bytes = make_bmp_bytes(16, 8, [40, 80, 120]);
    let bmp_img = decoder
        .decode(&bmp_bytes, Some("bmp"), opts.clone(), Some(&wic))
        .unwrap();
    assert_eq!((bmp_img.width(), bmp_img.height()), (16, 8));
    assert_eq!(bmp_img.decoder_name, "WIC");

    let gif_bytes = make_animated_gif_bytes().unwrap();
    let gif_img = decoder
        .decode(&gif_bytes, Some("gif"), opts.clone(), Some(&wic))
        .unwrap();
    assert!(gif_img.is_animated());
    assert_eq!(gif_img.frames.len(), 2);
    assert_eq!(gif_img.decoder_name, "gif (Rust)");

    let webp_img = decoder
        .decode(MIN_WEBP_1X1, Some("webp"), opts.clone(), Some(&wic))
        .unwrap();
    assert_eq!((webp_img.width(), webp_img.height()), (1, 1));
    assert_eq!(webp_img.decoder_name, "libwebp (C FFI)");

    let jpg_img = decoder
        .decode(MIN_JPEG_1X1, Some("jpg"), opts, Some(&wic))
        .unwrap();
    assert_eq!((jpg_img.width(), jpg_img.height()), (1, 1));
    assert_eq!(jpg_img.decoder_name, "zune-jpeg (SIMD)");
}

#[test]
fn corrupt_images_and_missing_rar_dll_degrade_gracefully() {
    let decoder = HybridDecoder;
    let wic = WicContext::new_mta().unwrap();
    let opts = DecodeOptions::default();

    assert!(
        decoder
            .decode(&[], Some("png"), opts.clone(), Some(&wic))
            .is_err()
    );
    assert!(
        decoder
            .decode(
                b"\x89PNG\r\n\x1a\ncorrupt_garbage",
                Some("png"),
                opts.clone(),
                Some(&wic)
            )
            .is_err()
    );
    assert!(
        decoder
            .decode(
                b"\xFF\xD8\xFFtruncated_jpeg",
                Some("jpg"),
                opts.clone(),
                Some(&wic)
            )
            .is_err()
    );
    assert!(
        decoder
            .decode(
                b"RIFF\x10\x00\x00\x00WEBPbad",
                Some("webp"),
                opts,
                Some(&wic)
            )
            .is_err()
    );

    let temp = TempDirGuard::new("sv_rar").unwrap();
    let fake_rar = temp.path().join("test.cbr");
    fs::write(&fake_rar, b"Rar!\x1a\x07\x00").unwrap();
    let rar_res = open_source(&fake_rar, true);
    assert!(matches!(
        rar_res,
        Err(SourceError::UnrarDllMissing | SourceError::Archive { .. })
    ));
}

#[test]
fn viewport_small_image_turns_page_on_single_wheel_notch() {
    let mut vp = ViewportController::new(1280.0, 720.0);
    vp.set_content(800.0, 600.0, AlignOnOpen::Top, 0);
    let mouse = MouseConfig::default();

    let next = vp.on_wheel(-WHEEL_DELTA, 640.0, 360.0, false, &mouse, 100);
    assert_eq!(
        next,
        ViewportAction::NavigatePage {
            delta: 1,
            align: AlignOnOpen::Top,
        }
    );

    let prev = vp.on_wheel(WHEEL_DELTA, 640.0, 360.0, false, &mouse, 110);
    assert_eq!(
        prev,
        ViewportAction::NavigatePage {
            delta: -1,
            align: AlignOnOpen::Bottom,
        }
    );
}

#[test]
fn viewport_tall_image_bottom_edge_latch_and_non_refreshing_cooldown() {
    let mut vp = ViewportController::new(1000.0, 800.0);
    vp.set_zoom_mode(ZoomMode::Original100, 0);
    vp.set_content(800.0, 1000.0, AlignOnOpen::Top, 0);

    let mouse = MouseConfig {
        wheel_behavior: WheelBehavior::SmartScrollAndTurn,
        edge_turn_debounce: EdgeTurnDebounce::Fast60ms,
        wheel_scroll_step_px: 150,
        ..MouseConfig::default()
    };

    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &mouse, 1000),
        ViewportAction::Redraw
    );
    assert_eq!(vp.edge_latch(), EdgeLatch::None);

    // Hit bottom: clamps, records reached_at_ms=1010, clears residual.
    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &mouse, 1010),
        ViewportAction::Redraw
    );
    assert_eq!(
        vp.edge_latch(),
        EdgeLatch::AtBottom {
            reached_at_ms: 1010
        }
    );

    // Subsequent scroll during cooldown MUST NOT refresh reached_at_ms.
    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &mouse, 1040),
        ViewportAction::None
    );
    assert_eq!(
        vp.edge_latch(),
        EdgeLatch::AtBottom {
            reached_at_ms: 1010
        }
    );

    // Once cooldown expires (1070 - 1010 = 60ms), next single notch turns immediately.
    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &mouse, 1070),
        ViewportAction::NavigatePage {
            delta: 1,
            align: AlignOnOpen::Top,
        }
    );
}

#[test]
fn viewport_tall_image_top_edge_symmetry_and_zero_ms_instant_turn() {
    let mut vp = ViewportController::new(1000.0, 800.0);
    vp.set_zoom_mode(ZoomMode::Original100, 0);
    vp.set_content(800.0, 1000.0, AlignOnOpen::Bottom, 2000);
    assert!((vp.content_rect().y - (-200.0)).abs() < 0.01);

    let mouse = MouseConfig {
        wheel_behavior: WheelBehavior::SmartScrollAndTurn,
        edge_turn_debounce: EdgeTurnDebounce::Fast60ms,
        wheel_scroll_step_px: 150,
        ..MouseConfig::default()
    };

    assert_eq!(
        vp.on_wheel(WHEEL_DELTA, 500.0, 400.0, false, &mouse, 2010),
        ViewportAction::Redraw
    );
    assert_eq!(
        vp.on_wheel(WHEEL_DELTA, 500.0, 400.0, false, &mouse, 2020),
        ViewportAction::Redraw
    );
    assert_eq!(
        vp.edge_latch(),
        EdgeLatch::AtTop {
            reached_at_ms: 2020
        }
    );
    assert_eq!(
        vp.on_wheel(WHEEL_DELTA, 500.0, 400.0, false, &mouse, 2080),
        ViewportAction::NavigatePage {
            delta: -1,
            align: AlignOnOpen::Bottom,
        }
    );

    // Instant 0ms debounce: hitting bottom clears residual, very next notch turns immediately.
    let instant_mouse = MouseConfig {
        edge_turn_debounce: EdgeTurnDebounce::Instant0ms,
        wheel_scroll_step_px: 300,
        ..mouse
    };
    vp.set_content(800.0, 1000.0, AlignOnOpen::Top, 3000);
    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &instant_mouse, 3000),
        ViewportAction::Redraw
    );
    assert_eq!(
        vp.on_wheel(-WHEEL_DELTA, 500.0, 400.0, false, &instant_mouse, 3001),
        ViewportAction::NavigatePage {
            delta: 1,
            align: AlignOnOpen::Top,
        }
    );
}

#[test]
fn viewport_ctrl_wheel_zoom_to_cursor_precision_under_half_pixel() {
    let mut vp = ViewportController::new(1200.0, 800.0);
    vp.set_zoom_mode(ZoomMode::Original100, 0);
    vp.set_content(2400.0, 1800.0, AlignOnOpen::Center, 0);

    let mouse = MouseConfig::default();
    let test_points = [
        (315.5, 227.25),
        (890.0, 610.5),
        (600.0, 400.0),
        (140.0, 720.0),
    ];

    for (cx, cy) in test_points {
        for delta in [WHEEL_DELTA, WHEEL_DELTA * 2, -WHEEL_DELTA] {
            let (img_before_x, img_before_y) = vp.screen_to_image(cx, cy);
            assert_eq!(
                vp.on_wheel(delta, cx, cy, true, &mouse, 500),
                ViewportAction::Redraw
            );
            let rect = vp.content_rect();
            let (scr_after_x, scr_after_y) = vp.image_to_screen(img_before_x, img_before_y);
            if rect.x < -1.0 && rect.x + rect.width > 1201.0 {
                assert!((scr_after_x - cx).abs() < 0.5);
            }
            if rect.y < -1.0 && rect.y + rect.height > 801.0 {
                assert!((scr_after_y - cy).abs() < 0.5);
            }
        }
    }
}

#[test]
fn viewport_drag_clamping_and_alt_free_pan() {
    let mut vp = ViewportController::new(1000.0, 800.0);
    vp.set_zoom_mode(ZoomMode::Original100, 0);
    vp.set_content(1600.0, 1200.0, AlignOnOpen::Top, 0);

    assert!(vp.on_mouse_down(500.0, 400.0, false));
    assert_eq!(vp.on_mouse_move(1500.0, 1400.0, 10), ViewportAction::Redraw);
    let r = vp.content_rect();
    assert!((r.x - 0.0).abs() < 0.01 && (r.y - 0.0).abs() < 0.01);

    assert_eq!(
        vp.on_mouse_move(-1000.0, -1000.0, 20),
        ViewportAction::Redraw
    );
    let r2 = vp.content_rect();
    assert!((r2.x - (-600.0)).abs() < 0.01 && (r2.y - (-400.0)).abs() < 0.01);
    vp.on_mouse_up();

    vp.set_content(400.0, 300.0, AlignOnOpen::Center, 30);
    assert!(!vp.on_mouse_down(500.0, 400.0, false));
    assert!(vp.on_mouse_down(500.0, 400.0, true));
    let before_x = vp.content_rect().x;
    assert_eq!(vp.on_mouse_move(580.0, 440.0, 40), ViewportAction::Redraw);
    assert!((vp.content_rect().x - (before_x + 80.0)).abs() < 0.01);
    vp.on_mouse_up();
}

#[test]
fn double_page_spread_and_strip_culling() {
    let dims = |idx: usize| -> Option<(u32, u32)> {
        match idx {
            3 => Some((2400, 1600)),
            _ => Some((1000, 1400)),
        }
    };

    let rtl = ViewMode::DoubleRtl { cover_alone: true };
    let s0 = compute_spread(rtl, 0, 6, dims).unwrap();
    assert_eq!((s0.page_span, s0.left, s0.right), (1, 0, None));

    let s1 = compute_spread(rtl, 1, 6, dims).unwrap();
    assert_eq!((s1.page_span, s1.left, s1.right), (2, 2, Some(1)));

    let s3 = compute_spread(rtl, 3, 6, dims).unwrap();
    assert_eq!(s3.page_span, 1);
    assert_eq!(step_page(rtl, 1, 1, 6, false, dims), 3);

    let strip = StripLayout::new(100, 800.0, 8.0);
    let visible = strip.visible_range(15_000.0, 900.0, 1).unwrap();
    assert!(*visible.start() > 5 && *visible.end() < 25);
}

#[test]
fn page_cache_strict_byte_budget_eviction() {
    let mut cache = PageCache::new(100_000);
    cache.insert(1, 0, make_synthetic_image(100, 100), &[(1, 0)]);
    cache.insert(1, 1, make_synthetic_image(100, 100), &[(1, 0)]);
    assert_eq!(cache.current_bytes(), 80_000);

    cache.insert(1, 2, make_synthetic_image(100, 100), &[(1, 0)]);
    assert!(cache.current_bytes() <= 100_000);
    assert!(cache.contains(1, 0));
    assert!(!cache.contains(1, 1));
    assert!(cache.contains(1, 2));
}

#[test]
fn preload_pool_generation_cancels_stale_jobs() {
    let temp = TempDirGuard::new("sv_pool").unwrap();
    let png = make_png_bytes(128, 128, [10, 200, 50, 255]).unwrap();
    for i in 0..24 {
        fs::write(temp.path().join(format!("{i:03}.png")), &png).unwrap();
    }
    let (boxed_src, _) = open_source(temp.path(), true).unwrap();
    let arc_src: Arc<dyn ImageSource> = Arc::from(boxed_src);

    let mut pool = PreloadPool::new(2, None);
    let opts = DecodeOptions::default();

    for i in 0..20 {
        let _queued = pool.enqueue(1, Arc::clone(&arc_src), i, opts.clone());
    }
    let gen2 = pool.advance_generation();
    assert_eq!(gen2, 2);
    assert!(pool.enqueue(1, Arc::clone(&arc_src), 23, opts));

    let deadline = Instant::now() + Duration::from_secs(5);
    let mut got_page_23 = false;
    while Instant::now() < deadline {
        for res in pool.poll_results() {
            assert_eq!(res.generation, gen2);
            if res.index == 23 {
                assert!(res.outcome.is_ok());
                got_page_23 = true;
            }
        }
        if got_page_23 {
            break;
        }
        std::thread::sleep(Duration::from_millis(5));
    }

    assert!(got_page_23);
    assert!(pool.cancelled_count() > 0);
}

#[test]
fn adjacent_source_natural_sort_skips_empty_and_hidden() {
    let temp = TempDirGuard::new("sv_adj").unwrap();
    let root = temp.path();
    let png = make_png_bytes(4, 4, [10, 20, 30, 255]).unwrap();

    // Folders: ch1 (valid), ch2_empty (no images), .hidden (ignored), ch10 (valid).
    let ch1 = root.join("ch1");
    let ch2_empty = root.join("ch2_empty");
    let hidden = root.join(".hidden_ch");
    let ch10 = root.join("ch10");
    for d in [&ch1, &ch2_empty, &hidden, &ch10] {
        fs::create_dir_all(d).unwrap();
    }
    fs::write(ch1.join("01.png"), &png).unwrap();
    fs::write(ch2_empty.join("notes.txt"), b"no images here").unwrap();
    fs::write(hidden.join("01.png"), &png).unwrap();
    fs::write(ch10.join("01.png"), &png).unwrap();

    // Valid CBZ archive sorted naturally between ch1 and ch10: ch3.cbz.
    let ch3_cbz = root.join("ch3.cbz");
    {
        let file = File::create(&ch3_cbz).unwrap();
        let mut zip_w = zip::ZipWriter::new(file);
        zip_w
            .start_file("01.png", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip_w.write_all(&png).unwrap();
        zip_w.finish().unwrap();
    }

    // Empty CBZ archive between ch3 and ch10 should be skipped.
    let ch4_empty_cbz = root.join("ch4_empty.cbz");
    {
        let file = File::create(&ch4_empty_cbz).unwrap();
        let mut zip_w = zip::ZipWriter::new(file);
        zip_w
            .start_file("readme.txt", zip::write::SimpleFileOptions::default())
            .unwrap();
        zip_w.write_all(b"empty").unwrap();
        zip_w.finish().unwrap();
    }

    // Forward from ch1 -> skips ch2_empty -> lands on ch3.cbz.
    assert_eq!(find_adjacent_source(&ch1, 1, true), Some(ch3_cbz.clone()));
    // Forward from ch3.cbz -> skips ch4_empty.cbz -> lands on ch10.
    assert_eq!(find_adjacent_source(&ch3_cbz, 1, true), Some(ch10.clone()));
    // Forward past ch10 -> None.
    assert_eq!(find_adjacent_source(&ch10, 1, true), None);
    // Backward from ch10 -> skips ch4_empty.cbz -> lands on ch3.cbz.
    assert_eq!(find_adjacent_source(&ch10, -1, true), Some(ch3_cbz.clone()));
    // Backward from ch3.cbz -> skips ch2_empty -> lands on ch1.
    assert_eq!(find_adjacent_source(&ch3_cbz, -1, true), Some(ch1.clone()));
    // Backward before ch1 -> None (must not land on .hidden_ch).
    assert_eq!(find_adjacent_source(&ch1, -1, true), None);

    // Archives disabled: ch1 -> ch10 directly.
    assert_eq!(find_adjacent_source(&ch1, 1, false), Some(ch10.clone()));
    assert_eq!(find_adjacent_source(&ch10, -1, false), Some(ch1.clone()));
    // Delta 0 -> None.
    assert_eq!(find_adjacent_source(&ch1, 0, true), None);
}

#[test]
fn double_page_swap_cover_toggle_and_single_offset() {
    let portrait = |_idx: usize| Some((1000u32, 1400u32));

    let rtl = ViewMode::DoubleRtl { cover_alone: true };
    let ltr = rtl.swap_double_sides();
    assert_eq!(ltr, ViewMode::DoubleLtr { cover_alone: true });
    assert_eq!(ltr.swap_double_sides(), rtl);

    let rtl_s = compute_spread(rtl, 1, 6, portrait).unwrap();
    let ltr_s = compute_spread(ltr, 1, 6, portrait).unwrap();
    assert_eq!((rtl_s.left, rtl_s.right), (2, Some(1)));
    assert_eq!((ltr_s.left, ltr_s.right), (1, Some(2)));

    let no_cover = rtl.toggle_cover_alone();
    assert_eq!(no_cover, ViewMode::DoubleRtl { cover_alone: false });
    assert_eq!(align_anchor_for_cover_toggle(no_cover, 1, 6), 0);
    assert_eq!(align_anchor_for_cover_toggle(rtl, 2, 6), 1);
    assert_eq!(align_anchor_for_cover_toggle(no_cover, 0, 6), 0);

    assert_eq!(step_single_page(1, 1, 6, false), 2);
    assert_eq!(step_single_page(2, -1, 6, false), 1);
    assert_eq!(step_single_page(5, 1, 6, false), 5);
    assert_eq!(step_single_page(5, 1, 6, true), 0);
    assert_eq!(step_single_page(0, -1, 6, true), 5);
}

#[test]
fn double_page_loop_traversal_with_wide_spreads() {
    let portrait = |_idx: usize| Some((1000u32, 1400u32));
    let rtl = ViewMode::DoubleRtl { cover_alone: true };
    let no_cover = ViewMode::DoubleRtl { cover_alone: false };
    let dims_with_wide = |idx: usize| -> Option<(u32, u32)> {
        if idx == 3 {
            Some((2400, 1600))
        } else {
            Some((1000, 1400))
        }
    };

    let mut cur = 0usize;
    let mut visited_fwd = vec![cur];
    for _ in 0..8 {
        cur = step_page(rtl, cur, 1, 6, true, dims_with_wide);
        visited_fwd.push(cur);
        if cur == 0 {
            break;
        }
    }
    assert_eq!(visited_fwd, vec![0, 1, 3, 4, 0]);
    assert_eq!(step_page(no_cover, 0, -1, 6, true, portrait), 4);
    assert_eq!(step_page(no_cover, 4, 1, 6, true, portrait), 0);
    assert_eq!(step_page(rtl, 0, -1, 4, true, portrait), 3);
    assert_eq!(step_page(rtl, 0, -1, 5, true, portrait), 3);
}

#[test]
fn viewport_stretch_small_images_bounds_fit_modes_without_blocking_custom_zoom() {
    let mut vp = ViewportController::new(1280.0, 720.0);
    assert!(!vp.stretch_small_images());

    // Small image (400x300) in 1280x720 stays capped at 100% when stretch_small_images == false.
    vp.set_content(400.0, 300.0, AlignOnOpen::Center, 0);
    assert!((vp.zoom() - 1.0).abs() < 1e-5);

    vp.set_zoom_mode(ZoomMode::FitWidth, 10);
    assert!((vp.zoom() - 1.0).abs() < 1e-5);

    vp.set_zoom_mode(ZoomMode::FitHeight, 20);
    assert!((vp.zoom() - 1.0).abs() < 1e-5);

    // Manual custom zoom still upscales past 100% even when stretch_small_images == false.
    vp.set_zoom_mode(ZoomMode::Custom(2.5), 30);
    assert!((vp.zoom() - 2.5).abs() < 1e-5);

    // Enabling stretch_small_images upscales small images to fit window/width/height.
    vp.set_zoom_mode(ZoomMode::FitWindow, 40);
    vp.set_stretch_small_images(true, 50);
    assert!((vp.zoom() - 2.4).abs() < 1e-4);

    vp.set_zoom_mode(ZoomMode::FitWidth, 60);
    assert!((vp.zoom() - 3.2).abs() < 1e-4);

    vp.set_zoom_mode(ZoomMode::FitHeight, 70);
    assert!((vp.zoom() - 2.4).abs() < 1e-4);

    // Large image (2560x1440) downscales identically regardless of stretch_small_images.
    vp.set_stretch_small_images(false, 80);
    vp.set_zoom_mode(ZoomMode::FitWindow, 90);
    vp.set_content(2560.0, 1440.0, AlignOnOpen::Center, 100);
    assert!((vp.zoom() - 0.5).abs() < 1e-4);
}

#[test]
fn alpha_detection_distinguishes_opaque_and_transparent_images() {
    let decoder = HybridDecoder;
    let wic = WicContext::new_mta().unwrap();
    let opts = DecodeOptions::default();

    let opaque_png = make_png_bytes(8, 8, [100, 150, 200, 255]).unwrap();
    let opaque_img = decoder
        .decode(&opaque_png, Some("png"), opts.clone(), Some(&wic))
        .unwrap();
    assert!(!opaque_img.has_alpha());
    assert!(!opaque_img.primary_frame().unwrap().has_alpha);

    let semi_png = make_png_bytes(8, 8, [100, 150, 200, 128]).unwrap();
    let semi_img = decoder
        .decode(&semi_png, Some("png"), opts.clone(), Some(&wic))
        .unwrap();
    assert!(semi_img.has_alpha());
    assert!(semi_img.primary_frame().unwrap().has_alpha);

    let jpg_img = decoder
        .decode(MIN_JPEG_1X1, Some("jpg"), opts.clone(), Some(&wic))
        .unwrap();
    assert!(!jpg_img.has_alpha());

    let bmp_bytes = make_bmp_bytes(4, 4, [20, 40, 60]);
    let bmp_img = decoder
        .decode(&bmp_bytes, Some("bmp"), opts, Some(&wic))
        .unwrap();
    assert!(!bmp_img.has_alpha());

    // RGBA16F half-float alpha check: 0x3C00 == 1.0 (opaque), 0x3800 == 0.5 (translucent).
    let opaque_f16 = [0x00, 0x3C, 0x00, 0x3C, 0x00, 0x3C, 0x00, 0x3C];
    let semi_f16 = [0x00, 0x38, 0x00, 0x38, 0x00, 0x38, 0x00, 0x38];
    assert!(!detect_has_alpha(PixelFormat::Rgba16F, &opaque_f16));
    assert!(detect_has_alpha(PixelFormat::Rgba16F, &semi_f16));
}

fn make_test_apng_bytes(sep_def_img: bool) -> Result<Vec<u8>, png::EncodingError> {
    let mut buf = Vec::new();
    {
        let mut encoder = png::Encoder::new(&mut buf, 4, 4);
        encoder.set_color(png::ColorType::Rgba);
        encoder.set_depth(png::BitDepth::Eight);
        encoder.set_animated(3, 0)?;
        if sep_def_img {
            encoder.set_sep_def_img(true)?;
        }
        let mut writer = encoder.write_header()?;

        if sep_def_img {
            // Static fallback image (black) — not part of animation frames.
            let fallback: Vec<u8> = [0u8, 0, 0, 255].repeat(16);
            writer.write_image_data(&fallback)?;
        }

        // Frame 0: full 4x4 opaque red, 50ms, DisposeOp::None.
        writer.set_frame_delay(5, 100)?;
        writer.set_dispose_op(png::DisposeOp::None)?;
        writer.set_blend_op(png::BlendOp::Source)?;
        let frame0: Vec<u8> = [255u8, 0, 0, 255].repeat(16);
        writer.write_image_data(&frame0)?;

        // Frame 1: 2x2 opaque green subframe at (2, 2), 0-delay -> clamped to 100ms, DisposeOp::Previous.
        writer.set_frame_dimension(2, 2)?;
        writer.set_frame_position(2, 2)?;
        writer.set_frame_delay(0, 100)?;
        writer.set_dispose_op(png::DisposeOp::Previous)?;
        writer.set_blend_op(png::BlendOp::Over)?;
        let frame1: Vec<u8> = [0u8, 255, 0, 255].repeat(4);
        writer.write_image_data(&frame1)?;

        // Frame 2: 2x2 50%-alpha blue subframe at (0, 0), 200ms, BlendOp::Over over restored red canvas.
        writer.set_frame_position(0, 0)?;
        writer.set_frame_dimension(2, 2)?;
        writer.set_frame_delay(1, 5)?;
        writer.set_dispose_op(png::DisposeOp::Background)?;
        writer.set_blend_op(png::BlendOp::Over)?;
        let frame2: Vec<u8> = [0u8, 0, 255, 128].repeat(4);
        writer.write_image_data(&frame2)?;
    }
    Ok(buf)
}

fn assert_apng_composite_frames(img: &DecodedImage) {
    assert_eq!(img.decoder_name, "apng (Rust)");
    assert!(img.is_animated());
    assert_eq!(img.frames.len(), 3);
    assert_eq!(img.frames[0].delay_ms, 50);
    assert_eq!(img.frames[1].delay_ms, 100);
    assert_eq!(img.frames[2].delay_ms, 200);

    let px = |frame_idx: usize, x: usize, y: usize| -> [u8; 4] {
        let off = (y * 4 + x) * 4;
        let s = &img.frames[frame_idx].pixels[off..off + 4];
        [s[0], s[1], s[2], s[3]]
    };

    assert_eq!(px(0, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(0, 2, 2), [0, 0, 255, 255]);
    assert_eq!(px(1, 0, 0), [0, 0, 255, 255]);
    assert_eq!(px(1, 2, 2), [0, 255, 0, 255]);
    assert_eq!(px(2, 2, 2), [0, 0, 255, 255]);

    let blended = px(2, 0, 0);
    assert!((111..145).contains(&blended[0]), "blue ~128: {blended:?}");
    assert!((111..145).contains(&blended[2]), "red ~127: {blended:?}");
    assert_eq!(blended[3], 255);
}

#[test]
fn apng_decodes_and_composites_subframes_dispose_blend_and_delays() {
    let decoder = HybridDecoder;
    let wic = WicContext::new_mta().unwrap();
    let opts = DecodeOptions::default();

    for sep_def in [false, true] {
        let apng = make_test_apng_bytes(sep_def).unwrap();
        assert!(swiftview_core::decoder::apng::has_apng_actl(&apng));
        let img = decoder
            .decode(&apng, Some("png"), opts.clone(), Some(&wic))
            .unwrap();
        assert_apng_composite_frames(&img);
    }
}

fn make_multipage_tiff_bytes(pages: &[(u32, u32, [u8; 3])]) -> Vec<u8> {
    let mut out = Vec::new();
    // Little-endian TIFF header: "II", magic 42, placeholder for first IFD offset.
    out.extend_from_slice(b"II");
    out.extend_from_slice(&42u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    let mut prev_next_ifd_patch = 4usize;

    for &(w, h, rgb) in pages {
        if out.len() % 2 == 1 {
            out.push(0);
        }
        let pixel_offset = out.len() as u32;
        let pixel_bytes = (w * h * 3) as usize;
        for _ in 0..(w * h) {
            out.extend_from_slice(&rgb);
        }

        if out.len() % 2 == 1 {
            out.push(0);
        }
        let bps_offset = out.len() as u32;
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());
        out.extend_from_slice(&8u16.to_le_bytes());

        if out.len() % 2 == 1 {
            out.push(0);
        }
        let ifd_offset = out.len() as u32;
        out[prev_next_ifd_patch..prev_next_ifd_patch + 4]
            .copy_from_slice(&ifd_offset.to_le_bytes());

        let write_entry = |buf: &mut Vec<u8>, tag: u16, ty: u16, count: u32, val: u32| {
            buf.extend_from_slice(&tag.to_le_bytes());
            buf.extend_from_slice(&ty.to_le_bytes());
            buf.extend_from_slice(&count.to_le_bytes());
            buf.extend_from_slice(&val.to_le_bytes());
        };

        out.extend_from_slice(&9u16.to_le_bytes());
        write_entry(&mut out, 256, 3, 1, w); // ImageWidth
        write_entry(&mut out, 257, 3, 1, h); // ImageLength
        write_entry(&mut out, 258, 3, 3, bps_offset); // BitsPerSample
        write_entry(&mut out, 259, 3, 1, 1); // Compression = None
        write_entry(&mut out, 262, 3, 1, 2); // Photometric = RGB
        write_entry(&mut out, 273, 4, 1, pixel_offset); // StripOffsets
        write_entry(&mut out, 277, 3, 1, 3); // SamplesPerPixel
        write_entry(&mut out, 278, 3, 1, h); // RowsPerStrip
        write_entry(&mut out, 279, 4, 1, pixel_bytes as u32); // StripByteCounts

        prev_next_ifd_patch = out.len();
        out.extend_from_slice(&0u32.to_le_bytes());
    }

    out
}

#[test]
fn multipage_tiff_decodes_all_pages_without_animation_autoplay() {
    let decoder = HybridDecoder;
    let wic = WicContext::new_mta().unwrap();
    let opts = DecodeOptions::default();

    let tiff_bytes = make_multipage_tiff_bytes(&[
        (4, 4, [240, 10, 20]),
        (6, 4, [10, 220, 30]),
        (8, 6, [15, 25, 250]),
    ]);

    let img = decoder
        .decode(&tiff_bytes, Some("tif"), opts, Some(&wic))
        .unwrap();
    assert_eq!(img.frames.len(), 3);
    assert!(img.is_multipage());
    assert!(!img.is_animated());
    assert!(img.frames.iter().all(|f| f.delay_ms == 0));

    assert_eq!((img.frames[0].width, img.frames[0].height), (4, 4));
    assert_eq!((img.frames[1].width, img.frames[1].height), (6, 4));
    assert_eq!((img.frames[2].width, img.frames[2].height), (8, 6));

    // BGRA8 pixel colors match each page's RGB input.
    assert_eq!(&img.frames[0].pixels[0..4], &[20, 10, 240, 255]);
    assert_eq!(&img.frames[1].pixels[0..4], &[30, 220, 10, 255]);
    assert_eq!(&img.frames[2].pixels[0..4], &[250, 25, 15, 255]);
}

#[test]
fn pro_formats_dispatch_via_hybrid_decoder_and_raw_preview_fast_path() {
    let decoder = HybridDecoder;
    let opts = DecodeOptions::default();

    // QOI via HybridDecoder magic detection (no ext hint needed)
    let mut qoi = Vec::new();
    qoi.extend_from_slice(b"qoif");
    qoi.extend_from_slice(&1u32.to_be_bytes());
    qoi.extend_from_slice(&1u32.to_be_bytes());
    qoi.extend_from_slice(&[4, 0, 0xFF, 10, 20, 30, 255, 0, 0, 0, 0, 0, 0, 0, 1]);
    let qoi_img = decoder.decode(&qoi, None, opts.clone(), None).unwrap();
    assert_eq!(qoi_img.decoder_name, "qoi (Rust)");
    assert_eq!(&qoi_img.frames[0].pixels[0..4], &[30, 20, 10, 255]);

    // SVG via HybridDecoder magic detection
    let svg = br##"<svg xmlns="http://www.w3.org/2000/svg" width="64" height="64"><rect width="64" height="64" fill="#00ff00"/></svg>"##;
    let svg_img = decoder.decode(svg, None, opts.clone(), None).unwrap();
    assert_eq!(svg_img.decoder_name, "resvg (Rust)");
    assert!(svg_img.width() >= 64);

    // Synthetic Fujifilm RAF containing embedded JPEG preview -> fast-open via zune-jpeg
    let mut raf = vec![0u8; 128 + MIN_JPEG_1X1.len()];
    raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
    raf[84..88].copy_from_slice(&128u32.to_be_bytes());
    raf[88..92].copy_from_slice(&(MIN_JPEG_1X1.len() as u32).to_be_bytes());
    raf[128..].copy_from_slice(MIN_JPEG_1X1);
    let raw_img = decoder.decode(&raf, Some("raf"), opts, None).unwrap();
    assert_eq!(raw_img.decoder_name, "RAW 內嵌預覽 (zune-jpeg)");
    assert_eq!((raw_img.width(), raw_img.height()), (1, 1));
}

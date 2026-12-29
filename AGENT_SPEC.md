# SwiftView — 原生 Windows 圖片與漫畫瀏覽器規格書

## 1. 核心架構鐵律
- **100% 純 Win32 + Direct2D + DirectWrite + DXGI**（使用 `windows` crate）：零 Slint、零 Tauri、零 WebView2、零 `tokio`、零 `rfd`。
- **Per-Monitor V2 HiDPI**：實體像素對齊繪製與縮放，支援 125% / 150% / 200% DPI 縮放。
- **`F5` 獨立暗色 Direct2D 設定視窗**：按需建立 Owned 視窗，共用 `widgets.rs` 原語，關閉時 `SetTarget(None)` 並立即釋放 SwapChain / DeviceContext / Brushes（不呼叫全域 WorkingSet Trim）。
- **COM 隔離**：背景解碼執行緒各自初始化 `COINIT_MULTITHREADED` 與獨立 `IWICImagingFactory`，與主 UI 執行緒 STA / `OleInitialize` 嚴格隔離。
- **超長圖 Texture Tiling**：單邊超過 `min(GetMaximumBitmapSize(), 8192)` 時自動切片上傳與視口裁剪繪製。

## 2. 靜態品質閘門
- `Cargo.toml` `[workspace.lints.clippy]`：`unwrap_used`, `expect_used`, `panic`, `todo`, `unimplemented`, `let_underscore_must_use` 均設為 `deny`；`cognitive_complexity` (15) 與 `too_many_lines` (60) 為 `warn`。
- `crates/core` 非 FFI 模組強制 `#[forbid(unsafe_code)]`，所有 `unsafe` 僅隔離於極薄 FFI / Win32 模組並附 `// SAFETY:` 說明。

## 3. 解碼與容器矩陣
- **PNG**：`png`（含 `fdeflate`）
- **JPEG**：`zune-jpeg`（SIMD 快速路徑）→ 異常降級 Windows WIC
- **WebP**：`libwebp-sys2`（C FFI，含動畫；編譯保險絲為原生 WIC / `image-webp`）
- **JPEG XL**：`jxl-oxide`（純 Rust）
- **GIF**：`gif`（純 Rust，含動畫）
- **AVIF / HEIF / HEIC / RAW / BMP / TIFF / ICO / JXR**：Windows 原生 WIC（MTA）
- **色彩與中繼資料**：`moxcms`（ICC）+ `kamadak-exif`（EXIF 與自動轉正）
- **零解壓壓縮檔**：資料夾、`.zip`/`.cbz`（`zip`）、`.7z`/`.cb7`（`sevenz-rust2`）、`.rar`/`.cbr`（動態載入 `UnRAR64.dll`，缺失優雅提示）＋自然排序＋過濾 `__MACOSX/`。

## 4. UI / UX 與操控手感（對標 BandiView，無廣告）
- 深色主題：`#1E1E1E` 畫布、`#2B2B2B` 自訂標題列 (`32dip`)、`#252525` 可釘選頂部列 (`28dip`)、`rgba(38,38,38,0.90)` 底部懸浮膠囊（圓角 `18dip`）。
- 左鍵拖曳即時 1:1 平移、`Alt+左鍵` 自由平移、`Ctrl+滾輪` / `右鍵+滾輪` 游標錨點縮放（誤差 `< 0.5px`）。
- 滾輪智慧捲動＋觸底 1 格零阻力換頁（首次觸邊寫入 `reached_at_ms` 並清空殘餘 `wheel_accum`，冷卻期不刷新時間戳）。
- 檢視模式：單頁 (`1`)、日漫雙頁 RTL (`2`)、雙頁 LTR (`3`)、條漫連續捲動 (`5`)。
- `Tab` EXIF 浮層、`Delete` 移至 Windows 資源回收筒 (`IFileOperation`)、`F5` 4 分頁偏好設定視窗（原子寫入 `%LOCALAPPDATA%\SwiftView\config.toml`）。

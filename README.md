<div align="center">

# SwiftView

**極致輕量、毫秒秒開、零廣告的 Windows 原生圖片與漫畫瀏覽器**

[![Version](https://img.shields.io/badge/version-v0.4.0-3B99FC?style=flat-square)](https://github.com/D9521/SwiftView/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D4?style=flat-square)](#下載與使用)
[![Tech](https://img.shields.io/badge/stack-Rust%20%2B%20Win32%20%2B%20Direct2D-DEA584?style=flat-square)](#為什麼選擇-swiftview)
[![License](https://img.shields.io/badge/license-MIT-58D68D?style=flat-square)](Cargo.toml)

<br/>

<img src="docs/assets/hero-preview.svg" alt="SwiftView 介面預覽" width="880"/>

</div>

---

## 為什麼選擇 SwiftView？

很多看圖軟體不是越來越肥大、充滿廣告和試用彈窗，就是開啟一張圖要等上一兩秒。
**SwiftView** 用 **100% 純 Rust ＋ Windows 原生 Win32 / Direct2D 1.1 / DXGI** 從零打造，沒有 Electron、沒有 WebView、沒有任何廣告與連網行為：

- **雙擊秒開**：冷啟動不到 **90 毫秒**，空載只吃約 **24 MB** 記憶體，整個軟體就一個精簡的單一原生執行檔（`< 10 MB`）。
- **看漫畫超順手**：免解壓直接讀 **ZIP / CBZ / 7z / CB7 / RAR / CBR**，自動自然排序（`2.jpg` 排在 `10.jpg` 前面），**自動記憶各資料夾／壓縮檔的最後閱讀頁次與雙頁排版（500 筆有界 LRU＋防抖寫盤）**，支援 `[` / `]` 一鍵切換上／下一個來源、展開底部**真實縮圖預覽條（支援滾輪橫向瀏覽與點擊跳頁）**、單頁、日漫 RTL／LTR 雙頁（封面獨立、左右頁對調、錯頁 ±1 頁微調、寬圖跨頁與**雙頁並排雙 EXIF**），以及**條漫強化（0–64px 自訂間距、精準捲動位置保留、條漫內多張動圖獨立播放）**。
- **高效率整理與系統整合**：支援 **4 組相片資料夾槽位（複製／移動切換＋防衝突自動更名）**、**互動書籤管理器（支援匯入舊版 Honeyview 書籤）**、`Shift + 拖放` 加入目前瀏覽清單、`Ctrl+Alt+S` 原樣另存、`Ctrl+Shift+Alt+C` 複製縮放後顯示畫面，以及**多顯示器指定單一／所有螢幕套用桌布（含 ICC 色彩管理）**。
- **對硬體溫柔**：閒置時 CPU **0%**、最小化自動暫停條漫與動圖並釋放非必要顯存、記憶體快取與 VRAM 皆設硬上限，設定檔與閱讀記憶採防抖比對寫入，不傷 SSD。
- **高畫質不發糊**：原生 Per-Monitor V2 HiDPI（125% / 150% / 200% 依然銳利）、**多顯示器 ICC / ICM 自動偵測與一鍵色彩模式切換（`Alt+I`）**、超長條漫自動紋理切片（超過 `8192px` 不黑屏）、預設精準 SDR 並支援 HDR 螢幕切換。

---

## 3 秒上手核心手感

<div align="center">
  <img src="docs/assets/controls-cheatsheet.svg" alt="SwiftView 核心操控圖解" width="880"/>
</div>

### 常用快捷鍵一覽

| 按鍵 | 功能 | 按鍵 | 功能 |
| :--- | :--- | :--- | :--- |
| `←` / `→` / `Space` / `Backspace` | 上一張／下一張翻頁（含多頁 TIFF 內部翻頁） | `[` / `]` | 切換至上一個／下一個同層資料夾或壓縮檔 |
| `Shift+PgUp/PgDn` / `Ctrl+PgUp/PgDn` | 快速跳轉 ±10 頁 / ±100 頁 | `Ctrl+R` / `Ctrl+1~9` | 隨機跳頁 / 即時設定幻燈片 1～9 秒間隔 |
| `1` / `2` / `3` / `5` | 單頁 / 日漫雙頁 RTL / 雙頁 LTR / 條漫 | `S` / `C` / `Shift+Space` | 雙頁左右對調 / 首頁封面獨立 / 錯頁微調 ±1 頁 |
| `+` / `-` / `0` / `*` / `L` | 放大 / 縮小 / 100% / 符合視窗 / 鎖定縮放 | `R` / `Shift+R` / `H` / `V` | 順時針 90° / 逆時針 90° / 水平翻轉 / 垂直翻轉 |
| `Ctrl+C` / `Ctrl+Alt+S` | 複製原圖 / 原樣另存目前畫面（`Ctrl+Shift+Alt+C` 複製縮放畫面） | `Ctrl+V` / `Ctrl+E` / `Ctrl+Enter` | 剪貼簿貼圖 / 外部程式開啟 / 檔案總管顯示 |
| `Ins` / `Ctrl+Shift+1~4` / `Delete` | 複製或移動至 4 組相片資料夾 / 移至資源回收筒 | `Shift + 拖放` | 將外部圖片或資料夾附加至目前瀏覽清單 |
| `Tab` / `Ctrl+Shift+E` | 單／雙頁 EXIF 資訊浮層（含 GPS Google Maps）/ 複製 EXIF | `Alt+I` / `Alt+D` | 切換多螢幕 ICC 色彩模式 / 切換 RAW 內嵌預覽與完整解碼 |
| `Enter` / `Ctrl+A` / `F5` / `Esc` | 全螢幕 / 視窗最上層 / 10 分頁偏好設定 / 退出 | `Alt+B` / `Alt+W` | 加入或移除書籤 / 開關幻燈片放映 |

---

## 支援格式一覽

| 類別 | 支援副檔名 | 說明 |
| :--- | :--- | :--- |
| **常用影像** | `JPG` `JPEG` `PNG` `APNG` `BMP` `GIF` `TIFF` `ICO` | 支援 APNG／GIF 動畫、多頁 TIFF 內部翻頁、PNG XMP、透明棋盤格與 EXIF/GPS 解析 |
| **現代高壓縮** | `WebP`（含動畫） `JXL` `AVIF`（含動畫） `HEIC` `HEIF` | 原生高速解碼＋JXL EXIF/XMP＋Windows WIC 與 Animated AVIF 影格定時 |
| **專業與設計格式** | `PSD` `PSB` `DDS` `TGA` `QOI` `SVG` `SVGZ` | 純 Rust 零依賴／輕量解碼：PSD/PSB 8/16/32-bit 合成層、DDS BC1–BC7/RGBA、向量 SVG |
| **相機 RAW** | `DNG` `CR2` `CR3` `NEF` `ARW` `RAF` `ORF` `RW2` `PEF` `SRW` | 預設極速秒開內嵌 JPEG 預覽，按 `Alt+D` 即時切換 Windows RAW WIC 完整解碼 |
| **漫畫壓縮檔** | `ZIP` `CBZ` `7Z` `CB7` `RAR` `CBR` | 零暫存直讀（RAR/CBR 放入 `UnRAR64.dll` 同目錄即可） |

---

## 下載與使用

1. 前往 [**GitHub Releases**](https://github.com/D9521/SwiftView/releases) 下載最新版本的 `SwiftView-v0.4.0-windows-x64.zip`。
2. 解壓縮後直接執行 `swiftview.exe`（綠色免安裝，無須任何額外執行環境；內附 `fonts/` 更紗黑體 UI 字體包，系統未安裝字體時會自動透過 DirectWrite 離線載入，無須管理員權限）。
3. **設為系統預設看圖軟體**：按 `F5` 開啟設定 → 點選「關聯副檔名」→ 點擊右側「系統預設程式設定」，在 Windows 設定中指定 SwiftView 即可。
4. **設定檔位置**：`%LOCALAPPDATA%\SwiftView\config.toml`（可於設定視窗內一鍵匯出備份或開啟資料夾）。

---

## 實測效能基準（Windows 10/11 x64 Release）

| 測試項目 | 實測數據 | 說明 |
| :--- | :--- | :--- |
| **執行檔體積** | `~5.5 MB` | 單一原生 `.exe`，零外部 DLL 依賴（含 PSD/DDS/TGA/QOI/SVG/JXL/RAW 預覽） |
| **冷啟動耗時** | `~88 ms` | 啟動至 Direct2D 首幀繪製完成 |
| **空載閒置記憶體** | `~24.5 MB`（Private `~12.3 MB`） | 零常駐背景執行緒、閒置 CPU `0%` |
| **200 頁高解析連翻** | 嚴守 `512 MB` LRU 上限 | 含 `10200px` 超長條漫切片與 CBZ 壓縮檔 |
| **`F5` 設定視窗反覆開關 10 輪** | **0 GDI / USER Handle 洩漏** | 關閉即卸載獨立 SwapChain，零殘留 |

---

## 專案架構速覽

```mermaid
graph TD
    App["crates/app<br/>極薄進入點 · CLI · crash.log · DPI Manifest"] --> UI["crates/win32_ui<br/>Win32 無邊框視窗 · Direct2D 1.1 · 10 分頁 F5 設定"]
    UI --> Core["crates/core<br/>零 UI 依賴 · 非 FFI 模組 forbid(unsafe_code)"]
    Core --> Src["source<br/>資料夾 / ZIP / 7z / RAR 串流"]
    Core --> Dec["decoder<br/>純 Rust + libwebp + WIC + ICC"]
    Core --> Cache["cache<br/>位元組上限 LRU + 世代取消預載池"]
    Core --> VP["viewport<br/>觸底換頁 + 游標縮放 + 雙頁/條漫狀態機"]
```

---

## 從原始碼建置（開發者）

需求：Windows 10/11 x64、Rust 1.85+（2024 edition）、Visual Studio C++ Build Tools（MSVC + Windows SDK）。

```powershell
# 1. 檢查格式、嚴格 Lint 與全部單元／整合測試
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace

# 2. 編譯最佳化 Release 執行檔（產出 target\release\swiftview.exe）
cargo build --release

# 3. 打包含更紗黑體 UI（SIL OFL 1.1）的 GitHub Release 綠色版 ZIP（產出 dist\SwiftView-v0.4.0-windows-x64.zip）
.\scripts\package-release.ps1 -SkipBuild
```

更多產品定位與開發規格請參閱 [PRODUCT.md](PRODUCT.md)。

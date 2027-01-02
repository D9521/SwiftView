<div align="center">

# SwiftView

**免費、無廣告、雙擊秒開的 Windows 原生看圖與漫畫瀏覽器**

[![Version](https://img.shields.io/badge/version-v0.4.0-3B99FC?style=flat-square)](https://github.com/D9521/SwiftView/releases)
[![Platform](https://img.shields.io/badge/platform-Windows%2010%2F11%20x64-0078D4?style=flat-square)](#下載與使用)
[![License](https://img.shields.io/badge/license-MIT-58D68D?style=flat-square)](Cargo.toml)

<br/>

<img src="docs/assets/hero-preview.svg" alt="SwiftView 介面預覽" width="880"/>

</div>

---

## 特色一覽

- **雙擊秒開、極度省資源**：綠色免安裝，主程式僅約 **5.5 MB**。待機不佔 CPU、視窗縮小到背景時會自動釋放記憶體，也不會頻繁寫入硬碟。
- **看漫畫超順手**：直接開啟壓縮檔（免解壓），自動記住每個資料夾與壓縮檔上次看到哪一頁；支援單頁、日漫雙頁（封面獨立、左右對調、錯頁微調）、條漫捲動（可調間距、支援條漫內動圖播放），以及底部縮圖預覽列。
- **整理圖片一鍵完成**：可設定 **4 組常用「相片資料夾」**，按快捷鍵即可複製或移動（遇到同名檔自動編號，絕不覆蓋）；內建書籤管理，並支援匯入舊版 Honeyview 書籤；按住 `Shift` 拖放圖片可加入目前的瀏覽清單。
- **畫質銳利、色彩準確**：高解析螢幕（125%～200% 縮放）清晰不模糊，多螢幕自動切換對應色彩設定（ICC）；支援將目前看到的畫面原樣另存、複製或直接設為指定螢幕的桌布。
- **純淨離線、零打擾**：沒有廣告、沒有試用彈窗，不連網也不收集任何使用資料。

---

## 常用操作與快捷鍵

<div align="center">
  <img src="docs/assets/controls-cheatsheet.svg" alt="SwiftView 核心操控圖解" width="880"/>
</div>

| 操作 / 快捷鍵 | 功能說明 |
| :--- | :--- |
| `←` `→` / `Space` / `Backspace` / 滾輪 | 上一張／下一張翻頁（長圖滑到底會自然翻頁） |
| `Shift+PgUp/PgDn`、`Ctrl+PgUp/PgDn`、`Ctrl+R` | 快速跳轉 ±10 頁 / ±100 頁 / 隨機跳頁 |
| `[` / `]` | 切換至上一個／下一個同層資料夾或壓縮檔 |
| `1` / `2` / `3` / `5` | 單頁 / 日漫雙頁（右→左）/ 雙頁（左→右）/ 條漫捲動 |
| `C` / `S` / `Shift+Space` | 雙頁首頁獨立 / 左右頁對調 / 錯頁微調 ±1 頁 |
| `Ctrl+滾輪` / `按住右鍵+滾輪` / `0` / `*` / `L` | 以滑鼠位置縮放 / 100% 原圖 / 符合視窗 / 鎖定縮放 |
| `R` / `Shift+R` / `H` / `V` | 順時針旋轉 / 逆時針旋轉 / 水平翻轉 / 垂直翻轉 |
| `Ins` / `Ctrl+Shift+1~4` / `Delete` | 複製或移動至 4 組相片資料夾 / 移至資源回收筒 |
| `Shift + 拖放檔案` | 將拖入的圖片或資料夾附加到目前的瀏覽清單 |
| `Ctrl+C` / `Ctrl+V` / `Ctrl+Alt+S` | 複製原圖 / 貼上剪貼簿圖片 / 原樣另存目前畫面 |
| `Alt+B` / `Alt+W` / `Ctrl+1~9` | 加入或移除書籤 / 幻燈片播放 / 調整播放間隔（1～9 秒） |
| `Tab` / `Ctrl+Shift+E` / `Alt+I` / `Alt+D` | 顯示 EXIF（支援雙頁與 GPS 地圖）/ 複製 EXIF / 切換 ICC / 切換 RAW 完整解碼 |
| `F5` / `Enter` / `Ctrl+A` / `Esc` | 偏好設定 / 全螢幕 / 視窗置頂 / 退出全螢幕或關閉程式 |

> 更多細項設定（滑鼠行為、條漫間距、書籤管理與 Honeyview 匯入、4 組相片資料夾、多螢幕桌布）皆可透過 **右鍵選單** 或按 **`F5`** 直接調整。

---

## 支援的檔案格式

| 類別 | 支援格式 | 備註 |
| :--- | :--- | :--- |
| **常見圖片** | `JPG` `PNG` `APNG` `GIF` `BMP` `TIFF` `ICO` | 支援動圖播放、多頁 TIFF 翻頁、透明背景棋盤格、EXIF 與 GPS |
| **現代高壓縮** | `WebP` `AVIF` `HEIC` `HEIF` `JXL` | 支援 WebP／AVIF 動畫播放 |
| **專業與設計** | `PSD` `PSB` `SVG` `SVGZ` `DDS` `TGA` `QOI` | 直接預覽 Photoshop 合併畫面、向量 SVG 與遊戲貼圖 |
| **相機 RAW** | `DNG` `CR2` `CR3` `NEF` `ARW` `RAF` `ORF` `RW2` 等 | 預設極速秒開內嵌預覽，按 `Alt+D` 可切換完整 RAW 解碼 |
| **漫畫壓縮檔** | `ZIP` `CBZ` `7Z` `CB7` `RAR` `CBR` | 免解壓直讀；讀取 RAR/CBR 請將 `UnRAR64.dll` 放於程式同目錄 |

---

## 下載與使用

1. 前往 [**GitHub Releases**](https://github.com/D9521/SwiftView/releases) 下載最新版的 `SwiftView-v0.4.0-windows-x64.zip`。
2. 解壓縮後直接雙擊 `swiftview.exe` 即可使用（綠色免安裝，內附更紗黑體字型，免系統管理員權限）。
3. **設為預設看圖軟體**：按 `F5` 開啟設定 → 切換到「關聯副檔名」→ 點擊「系統預設程式設定」，在 Windows 設定中選擇 SwiftView 即可。
4. **設定與閱讀紀錄位置**：存於 `%LOCALAPPDATA%\SwiftView\`（可於設定視窗內一鍵開啟資料夾或備份設定）。

---

## 從原始碼建置（開發者）

需求：Windows 10/11 x64、Rust（2024 edition）、Visual Studio C++ Build Tools。

```powershell
cargo fmt --all -- --check
cargo clippy --workspace --all-targets -- -D warnings
cargo test --workspace
.\scripts\package-release.ps1
```

打包完成後會產出 `dist\SwiftView-v0.4.0-windows-x64.zip` 與 `dist\SHA256SUMS.txt`。更多產品規格見 [PRODUCT.md](PRODUCT.md)。

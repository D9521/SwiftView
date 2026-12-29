# SwiftView 交付驗收報告（DELIVERY_REPORT）

## 一、最終 Release 成品資訊

- **執行檔路徑**：`D:\workplace\AI-project\Honey-craft\target\release\swiftview.exe`
- **檔案體積**：**`4.05 MB`**（`4,243,968 bytes`）
- **架構棧**：100% 純 Win32 + Direct2D 1.1 + DirectWrite + DXGI Flip-Model (`DXGI_SWAP_EFFECT_FLIP_DISCARD`)，**零 Slint、零 WebView2、零 `tokio`、零 `rfd`**
- **編譯配置**：`[profile.release]` 啟用 `opt-level = 3`、`lto = true`、`codegen-units = 1`、`strip = true`、`panic = "abort"`、`#![windows_subsystem = "windows"]`（零黑框），並透過本機 Windows SDK `rc.exe` 嵌入 4 色幾何圖示與 Per-Monitor V2 HiDPI Manifest。

---

## 二、圖片格式解碼後端與保險絲狀態

> **保險絲狀態：未觸發任何編譯降級保險絲**（`libwebp-sys2` 在本機 MSVC `cl.exe 19.44` 一次編譯通過並靜態連結成功）。

| 格式 | 實際採用後端 | 備註 |
| :--- | :--- | :--- |
| **PNG** | `png 0.18.1`（純 Rust + `fdeflate`） | 內嵌 ICC 經 `moxcms` 轉換，失敗降級 WIC |
| **JPEG** | `zune-jpeg 0.5.19`（純 Rust SIMD）→ 失敗降級 **Windows WIC** | 兼顧高速解碼與老舊／CMYK 相容性 |
| **WebP（靜態＋動畫）** | `libwebp-sys2 0.2.0`（原生 C FFI `WebPAnimDecoder`，`MODE_bgrA` 零多餘拷貝） | 靜態編譯成功，未觸發保險絲；異常檔案自動降級 WIC |
| **JPEG XL (`.jxl`)** | `jxl-oxide 0.12.6`（純 Rust） | 支援 ICC 轉換 |
| **GIF（靜態＋動畫）** | `gif 0.14.2`（純 Rust） | 完整支援多幀 Disposal Method 與延遲定時器 |
| **AVIF / HEIF / HEIC / RAW / BMP / TIFF / ICO / JXR** | **Windows 原生 WIC（背景執行緒獨立 MTA COM）** | 本機已裝 `AV1` / `HEIF` / `HEVC` / `RAW` WIC 擴充 |
| **ICC 色彩管理 & EXIF** | `moxcms 0.9.3`（純 Rust SIMD）+ `kamadak-exif 0.6.2` | 支援內嵌 ICC 轉 sRGB 與 EXIF 8 方向自動轉正 |
| **零解壓壓縮檔** | 資料夾、`.zip`/`.cbz`（`zip`）、`.7z`/`.cb7`（`sevenz-rust2`）、`.rar`/`.cbr`（`libloading` 動態載入 `UnRAR64.dll`） | 本機無 `UnRAR64.dll` 時優雅回報提示不崩潰；自動自然排序並濾除 `__MACOSX/` |

---

## 三、Phase 2 ～ Phase 4 自動化測試與量化效能實測表

### 3.1 靜態防線與測試閘門（最終狀態）

| 檢查項目 | 指令 | 結果 |
| :--- | :--- | :--- |
| 程式碼格式 | `cargo fmt --all -- --check` | **PASS** |
| 靜態檢查（嚴格零警告） | `cargo clippy --workspace --all-targets -- -D warnings` | **PASS（0 warnings）** |
| 禁止逃逸後門稽核 | `unwrap_used / expect_used / panic / todo / unimplemented / let_underscore_must_use = "deny"`，非 FFI 核心模組 `#![forbid(unsafe_code)]` | **PASS（0 違規、0 `#[allow(...)]`）** |
| 全工作區單元＋整合測試 | `cargo test --workspace` | **17 / 17 PASS**（core 4 單元 + 11 整合 TDD + win32_ui 2 切片測試） |

### 3.2 Release 實機自動化壓測數據（連續 3 次冷啟動實測，`--self-verify`）

測試語料（於系統暫存目錄動態生成並於驗收後完整清除）：199 張 `1920×1080` 跨格式圖檔（PNG + BMP）＋ 1 張 `1200×10200`（`> 9000px`）超長條漫 PNG ＋ 1 份含 `__MACOSX` 雜訊的 20 頁 `.cbz` 壓縮檔。

| 驗證指標 | 目標值 | Run 1 | Run 2 | Run 3 | 判定 |
| :--- | :---: | :---: | :---: | :---: | :---: |
| **Release 執行檔體積** | 輕量 | `4.05 MB` | `4.05 MB` | `4.05 MB` | **達標** |
| **空視窗冷啟動耗時** | `< 100 ms` | **`87.33 ms`** | **`98.14 ms`** | **`87.85 ms`** | **達標（中位數 87.85 ms）** |
| **空載閒置 Private 記憶體** | `< 35 MB` | **`12.22 MB`** | **`12.06 MB`** | **`12.22 MB`** | **達標** |
| **空載閒置 Working Set** | `< 35 MB` | **`24.40 MB`** | **`24.48 MB`** | **`24.40 MB`** | **達標** |
| **連翻 200 張高解析圖耗時** | 流暢無閃退 | `2397.61 ms` | `1983.49 ms` | `2404.14 ms` | **達標（~10–12 ms/頁）** |
| **LRU 快取記憶體峰值 / 上限** | `≤ 512 MB` | `506.25 / 512 MB` | `63.28 / 512 MB` | `506.25 / 512 MB` | **達標（嚴守硬上限）** |
| **超長圖（`1200×10200`）GPU 切片數** | 自動分塊無黑屏 | `2 tiles` (≤8192px) | `2 tiles` | `2 tiles` | **達標** |
| **`.cbz` 壓縮檔零解壓直讀頁數** | 濾除 `__MACOSX` | `20 / 20` | `20 / 20` | `20 / 20` | **達標** |
| **`F5` 設定視窗 10 次開關（暖機後第 1→11 次）GDI 句柄** | 零洩漏 | `9 → 9 (+0)` | `9 → 9 (+0)` | `9 → 9 (+0)` | **達標（+0 洩漏）** |
| **`F5` 設定視窗 10 次開關（暖機後第 1→11 次）USER 句柄** | 零洩漏 | `21 → 20 (-1)` | `21 → 20 (-1)` | `21 → 20 (-1)` | **達標（0 洩漏）** |
| **`F5` 設定視窗 10 次開關 Private 記憶體（前→1→11 次）** | 無洩漏（無全域 Trim） | `270.41 → 265.50 → 266.00 MB` | `170.19 → 165.07 → 165.52 MB` | `270.84 → 265.09 → 265.48 MB` | **達標（無殘留洩漏）** |

> **優化歷程簡記**：初版實測因雙顯卡筆電預設冷喚醒 NVIDIA GTX 1650 Ti 獨立顯卡與啟動即開 3 條 WIC 執行緒，冷啟動為 `312 ms`、空載 Private `65.9 MB`。經兩輪優化（`DXGI_GPU_PREFERENCE_MINIMUM_POWER` 優先選用已喚醒的內顯、背景解碼池改為首度開圖惰性啟動、`CoInitializeEx(STA | DISABLE_OLE1DDE)` 取代重型 `OleInitialize`、以及關閉 `F5` 視窗立即執行 `SetTarget(None)` + `ID3D11DeviceContext::Flush()` 釋放延遲銷毀句柄），冷啟動壓至 **`87.3–98.1 ms`**、空載 Working Set 壓至 **`24.4 MB`**，且 10 次 `F5` 循環後 GDI/USER 句柄增量為 **`0`**。

---

## 四、Git 階段性提交記錄

- `b05d992` — `feat(core): phase 2 core engine and tests`
- `e210d1e` — `feat(ui): phase 3 win32 direct2d ui and settings`
- Phase 4 — `perf(release): phase 4 release optimization and verification`

---

## 五、1 分鐘人工手感驗收清單

以下純主觀視覺與操控手感項目，建議您啟動 `target\release\swiftview.exe` 後親手驗證：

1. **空狀態與開圖**：雙擊啟動確認無主控台黑框、中央 4 格幾何空狀態居中清晰；直接拖放一張圖、一個資料夾與一個 `.zip`/`.cbz` 進入視窗，確認標題列即時顯示 `檔名 [序號/總數] (寬×高) - 縮放%`。
2. **滑鼠直覺拖曳**：將圖片放大（`Ctrl + 滾輪` 確認游標所在點紋絲不動），左鍵直接按住拖曳確認 1:1 零延遲跟手平移；切回符合視窗（`*`）後按住 `Alt + 左鍵` 確認小圖亦可自由拖動。
3. **長圖滾輪「觸底 1 格自然換頁」**：開啟一張長圖或放大後的圖，滾輪向下捲到底部後再輕滾 1 格，確認立即自然切換至下一張並自動對齊頂部；於頂部往上輕滾 1 格則回到上一張底部。
4. **懸浮 UI、釘選與縮圖條**：滑鼠移至頂部／底部自動浮現頂部工具列與底部圓角膠囊；點 `📌` 確認常駐釘選並記憶；拖曳底部進度滑軌確認懸停頁碼提示與即時跳頁；點 `☰` 展開／收合縮圖條。
5. **`F5` 暗色設定視窗與快捷鍵**：按 `F5` 切換 4 分頁並修改背景色、防抖延遲（`0ms / 60ms`）與釘選狀態，確認主視窗即時熱套用且重開後保留於 `%LOCALAPPDATA%\SwiftView\config.toml`；測試 `1/2/3/5`（單頁/日漫 RTL/LTR/條漫）、`Tab`（EXIF 浮層）、`Enter`/`Esc`（全螢幕）、`Delete`（移至資源回收筒）與右鍵選單。

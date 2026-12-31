//! DirectWrite UI font resolution: prefers system-installed Sarasa UI (更紗黑體 UI),
//! falls back to portable bundled fonts under `<exe_dir>/fonts/`, and finally degrades
//! gracefully to built-in Windows UI fonts when Sarasa is absent.

use std::ffi::OsStr;
use std::os::windows::ffi::OsStrExt;
use std::path::{Path, PathBuf};

use windows::Win32::Graphics::DirectWrite::{
    IDWriteFactory, IDWriteFactory5, IDWriteFontCollection, IDWriteFontSetBuilder1,
};
use windows::core::{BOOL, Interface, PCWSTR};

/// Sarasa UI / Gothic candidates in strict priority order for Traditional Chinese (`zh-TW`) UI.
pub const SARASA_UI_CANDIDATES: &[&str] = &[
    "Sarasa UI TC",
    "Sarasa UI HC",
    "Sarasa UI CL",
    "Sarasa UI SC",
    "Sarasa UI J",
    "Sarasa UI K",
    "Sarasa Gothic TC",
    "Sarasa Gothic SC",
];

/// Built-in Windows UI fallbacks used only when neither system nor bundled Sarasa fonts exist.
pub const SYSTEM_FALLBACK_CANDIDATES: &[&str] = &["Microsoft JhengHei UI", "Segoe UI"];

const DEFAULT_FALLBACK_FONT: &str = "Microsoft JhengHei UI";
const BUNDLED_FONTS_DIR_NAME: &str = "fonts";
const MAX_BUNDLED_FONT_FILES: usize = 32;

/// Provenance of the resolved UI font family.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FontSource {
    /// Loaded from the Windows system font collection (Sarasa already installed by user).
    SystemSarasa,
    /// Loaded from portable `<exe_dir>/fonts/` without requiring OS font installation.
    BundledSarasa,
    /// Neither system nor bundled Sarasa was available; fell back to built-in Windows UI font.
    SystemFallback,
}

/// Resolved DirectWrite UI font family and optional custom font collection.
pub struct ResolvedUiFont {
    pub family_name: &'static str,
    pub collection: Option<IDWriteFontCollection>,
    pub source: FontSource,
}

/// Resolves the UI font family in 3 tiers:
/// 1. System-installed Sarasa UI / Gothic
/// 2. Portable bundled Sarasa UI under `<exe_dir>/fonts/`
/// 3. Built-in Windows UI fallback (`Microsoft JhengHei UI` / `Segoe UI`)
#[must_use]
pub fn resolve_ui_font(dwrite: &IDWriteFactory) -> ResolvedUiFont {
    let bundled_dir = default_bundled_fonts_dir();
    resolve_ui_font_with_dir(dwrite, bundled_dir.as_deref())
}

/// Resolves the UI font family using an explicit portable fonts directory (useful for tests).
#[must_use]
pub fn resolve_ui_font_with_dir(
    dwrite: &IDWriteFactory,
    bundled_dir: Option<&Path>,
) -> ResolvedUiFont {
    let system_col = query_system_font_collection(dwrite);

    if let Some(col) = &system_col
        && let Some(family_name) = find_first_in_collection(col, SARASA_UI_CANDIDATES)
    {
        return ResolvedUiFont {
            family_name,
            collection: None,
            source: FontSource::SystemSarasa,
        };
    }

    if let Some(dir) = bundled_dir
        && let Some((family_name, collection)) = load_bundled_sarasa_font(dwrite, dir)
    {
        return ResolvedUiFont {
            family_name,
            collection: Some(collection),
            source: FontSource::BundledSarasa,
        };
    }

    let family_name = system_col
        .as_ref()
        .and_then(|col| find_first_in_collection(col, SYSTEM_FALLBACK_CANDIDATES))
        .unwrap_or(DEFAULT_FALLBACK_FONT);
    ResolvedUiFont {
        family_name,
        collection: None,
        source: FontSource::SystemFallback,
    }
}

/// Loads portable font files (`.ttf` / `.otf` / `.ttc`) from `fonts_dir` into an isolated
/// DirectWrite custom font collection and selects the highest-priority Sarasa UI family.
#[must_use]
pub fn load_bundled_sarasa_font(
    dwrite: &IDWriteFactory,
    fonts_dir: &Path,
) -> Option<(&'static str, IDWriteFontCollection)> {
    let font_paths = collect_font_files(fonts_dir);
    if font_paths.is_empty() {
        return None;
    }

    let factory5 = dwrite.cast::<IDWriteFactory5>().ok()?;
    // SAFETY: Standard DirectWrite 10+ font set builder creation.
    let builder: IDWriteFontSetBuilder1 = unsafe { factory5.CreateFontSetBuilder() }.ok()?;

    let mut added = 0_usize;
    for path in &font_paths {
        if add_font_file_to_builder(&factory5, &builder, path) {
            added += 1;
        }
    }
    if added == 0 {
        return None;
    }

    // SAFETY: Building an immutable font set and font collection from validated font references.
    let font_set = unsafe { builder.CreateFontSet() }.ok()?;
    // SAFETY: Creating a custom DirectWrite font collection backed by the portable font set.
    let custom_col1 = unsafe { factory5.CreateFontCollectionFromFontSet(&font_set) }.ok()?;
    let collection = custom_col1.cast::<IDWriteFontCollection>().ok()?;
    let family_name = find_first_in_collection(&collection, SARASA_UI_CANDIDATES)?;
    Some((family_name, collection))
}

fn default_bundled_fonts_dir() -> Option<PathBuf> {
    let exe = std::env::current_exe().ok()?;
    Some(exe.parent()?.join(BUNDLED_FONTS_DIR_NAME))
}

fn collect_font_files(dir: &Path) -> Vec<PathBuf> {
    let Ok(entries) = std::fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut paths: Vec<PathBuf> = entries
        .filter_map(Result::ok)
        .map(|entry| entry.path())
        .filter(|path| path.is_file() && is_supported_font_ext(path))
        .take(MAX_BUNDLED_FONT_FILES)
        .collect();
    paths.sort();
    paths
}

fn is_supported_font_ext(path: &Path) -> bool {
    let Some(ext) = path.extension().and_then(OsStr::to_str) else {
        return false;
    };
    ext.eq_ignore_ascii_case("ttf")
        || ext.eq_ignore_ascii_case("otf")
        || ext.eq_ignore_ascii_case("ttc")
}

fn add_font_file_to_builder(
    factory5: &IDWriteFactory5,
    builder: &IDWriteFontSetBuilder1,
    path: &Path,
) -> bool {
    let wide: Vec<u16> = path
        .as_os_str()
        .encode_wide()
        .chain(std::iter::once(0))
        .collect();
    // SAFETY: NUL-terminated UTF-16 file path passed to DirectWrite `CreateFontFileReference`.
    let Ok(font_file) = (unsafe { factory5.CreateFontFileReference(PCWSTR(wide.as_ptr()), None) })
    else {
        return false;
    };
    // SAFETY: Adding a valid `IDWriteFontFile` reference to `IDWriteFontSetBuilder1`.
    unsafe { builder.AddFontFile(&font_file) }.is_ok()
}

fn query_system_font_collection(dwrite: &IDWriteFactory) -> Option<IDWriteFontCollection> {
    let mut collection: Option<IDWriteFontCollection> = None;
    // SAFETY: Standard DirectWrite system font collection query (`check_for_updates = false`).
    unsafe { dwrite.GetSystemFontCollection(&mut collection, false) }.ok()?;
    collection
}

fn find_first_in_collection(
    collection: &IDWriteFontCollection,
    candidates: &[&'static str],
) -> Option<&'static str> {
    select_first_matching(candidates, |name| font_family_exists(collection, name))
}

fn select_first_matching(
    candidates: &[&'static str],
    mut exists: impl FnMut(&str) -> bool,
) -> Option<&'static str> {
    candidates.iter().copied().find(|name| exists(name))
}

pub(crate) fn font_family_exists(collection: &IDWriteFontCollection, family_name: &str) -> bool {
    let utf16: Vec<u16> = family_name
        .encode_utf16()
        .chain(std::iter::once(0))
        .collect();
    let mut index = 0_u32;
    let mut exists = BOOL(0);
    // SAFETY: NUL-terminated UTF-16 font family name passed to DirectWrite `FindFamilyName`.
    let res = unsafe { collection.FindFamilyName(PCWSTR(utf16.as_ptr()), &mut index, &mut exists) };
    res.is_ok() && exists.as_bool()
}

#[cfg(test)]
mod tests {
    use windows::Win32::Graphics::DirectWrite::{DWRITE_FACTORY_TYPE_SHARED, DWriteCreateFactory};

    use crate::widgets::UiTextFormats;

    use super::*;

    fn test_dwrite() -> IDWriteFactory {
        // SAFETY: Standard shared DirectWrite factory for headless tests.
        unsafe { DWriteCreateFactory(DWRITE_FACTORY_TYPE_SHARED) }
            .expect("DWriteCreateFactory must succeed on Windows")
    }

    #[test]
    fn candidate_selection_respects_sarasa_ui_priority() {
        let tc = select_first_matching(SARASA_UI_CANDIDATES, |n| {
            matches!(n, "Sarasa UI TC" | "Sarasa UI SC")
        });
        assert_eq!(tc, Some("Sarasa UI TC"));

        let sc = select_first_matching(SARASA_UI_CANDIDATES, |n| n == "Sarasa UI SC");
        assert_eq!(sc, Some("Sarasa UI SC"));

        let none = select_first_matching(SARASA_UI_CANDIDATES, |_| false);
        assert_eq!(none, None);
    }

    #[test]
    fn supported_font_extensions_filter_correctly() {
        assert!(is_supported_font_ext(Path::new("SarasaUiTC-Regular.ttf")));
        assert!(is_supported_font_ext(Path::new("SarasaUiTC-SemiBold.TTF")));
        assert!(is_supported_font_ext(Path::new("font.otf")));
        assert!(is_supported_font_ext(Path::new("Sarasa.ttc")));
        assert!(!is_supported_font_ext(Path::new("OFL.txt")));
        assert!(!is_supported_font_ext(Path::new("README")));
    }

    #[test]
    fn bundled_loader_degrades_gracefully_for_missing_and_corrupt_files() {
        let dwrite = test_dwrite();
        let missing = std::env::temp_dir().join("swiftview_nonexistent_fonts_dir_9999");
        assert!(load_bundled_sarasa_font(&dwrite, &missing).is_none());

        let corrupt_dir = std::env::temp_dir().join("swiftview_corrupt_fonts_test");
        if corrupt_dir.exists() {
            std::fs::remove_dir_all(&corrupt_dir).expect("clean stale temp dir");
        }
        std::fs::create_dir_all(&corrupt_dir).expect("create temp dir");
        std::fs::write(corrupt_dir.join("broken.ttf"), b"not a valid font file")
            .expect("write dummy ttf");
        std::fs::write(corrupt_dir.join("OFL.txt"), b"license text").expect("write license");

        assert!(load_bundled_sarasa_font(&dwrite, &corrupt_dir).is_none());
        std::fs::remove_dir_all(&corrupt_dir).expect("cleanup temp dir");
    }

    #[test]
    fn bundled_loader_creates_working_directwrite_collection_when_portable_fonts_exist() {
        let dwrite = test_dwrite();
        let portable_dir = PathBuf::from(env!("CARGO_MANIFEST_DIR"))
            .join("..")
            .join("..")
            .join("target")
            .join("release")
            .join("fonts");
        if !portable_dir.is_dir() {
            return;
        }
        let loaded = load_bundled_sarasa_font(&dwrite, &portable_dir)
            .expect("portable release fonts dir should load Sarasa UI TC");
        assert_eq!(loaded.0, "Sarasa UI TC");

        let resolved = ResolvedUiFont {
            family_name: loaded.0,
            collection: Some(loaded.1),
            source: FontSource::BundledSarasa,
        };
        let fmts = UiTextFormats::from_resolved(&dwrite, &resolved)
            .expect("UiTextFormats::from_resolved must bind bundled font collection");
        assert_eq!(fmts.font_family, "Sarasa UI TC");
        assert_eq!(fmts.font_source, FontSource::BundledSarasa);
    }
}

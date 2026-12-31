//! Generates a multi-resolution SwiftView 4-tile `.ico` + Per-Monitor V2 DPI Manifest and
//! embeds them via本機 Windows SDK `rc.exe` (zero third-party build crates).

use std::env;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;

fn main() {
    println!("cargo:rerun-if-changed=build.rs");
    let Ok(out_dir) = env::var("OUT_DIR").map(PathBuf::from) else {
        return;
    };

    let ico_path = out_dir.join("swiftview.ico");
    let manifest_path = out_dir.join("swiftview.manifest");
    let rc_path = out_dir.join("swiftview.rc");
    let res_path = out_dir.join("swiftview.res");

    if fs::write(&ico_path, build_4tile_ico()).is_err() {
        return;
    }
    if fs::write(&manifest_path, DPI_MANIFEST).is_err() {
        return;
    }

    let rc_text = build_rc_script(&ico_path, &manifest_path);
    if fs::write(&rc_path, rc_text).is_err() {
        return;
    }

    let Some(rc_exe) = find_windows_sdk_rc() else {
        return;
    };
    let status = Command::new(rc_exe)
        .arg("/nologo")
        .arg("/fo")
        .arg(&res_path)
        .arg(&rc_path)
        .status();

    if status.is_ok_and(|s| s.success()) && res_path.exists() {
        println!("cargo:rustc-link-arg-bin=swiftview={}", res_path.display());
    }
}

fn build_rc_script(ico_path: &Path, manifest_path: &Path) -> String {
    let ver = env::var("CARGO_PKG_VERSION").unwrap_or_else(|_| "0.3.2".to_owned());
    let mut parts = ver
        .split('.')
        .map(|s| s.parse::<u16>().unwrap_or(0))
        .chain(std::iter::repeat(0));
    let (v1, v2, v3) = (
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
        parts.next().unwrap_or(0),
    );
    format!(
        "1 ICON \"{}\"\n\
         1 24 \"{}\"\n\
         1 VERSIONINFO\n\
         FILEVERSION {v1},{v2},{v3},0\n\
         PRODUCTVERSION {v1},{v2},{v3},0\n\
         FILEOS 0x40004\n\
         FILETYPE 0x1\n\
         BEGIN\n\
           BLOCK \"StringFileInfo\"\n\
           BEGIN\n\
             BLOCK \"040904B0\"\n\
             BEGIN\n\
               VALUE \"FileDescription\", \"SwiftView - Native Windows Image & Manga Viewer\"\n\
               VALUE \"FileVersion\", \"{ver}.0\"\n\
               VALUE \"ProductName\", \"SwiftView\"\n\
               VALUE \"ProductVersion\", \"{ver}\"\n\
               VALUE \"OriginalFilename\", \"swiftview.exe\"\n\
             END\n\
           END\n\
           BLOCK \"VarFileInfo\"\n\
           BEGIN\n\
             VALUE \"Translation\", 0x0409, 1200\n\
           END\n\
         END\n",
        ico_path.display().to_string().replace('\\', "\\\\"),
        manifest_path.display().to_string().replace('\\', "\\\\"),
    )
}

const DPI_MANIFEST: &str = r#"<?xml version="1.0" encoding="UTF-8" standalone="yes"?>
<assembly xmlns="urn:schemas-microsoft-com:asm.v1" manifestVersion="1.0">
  <application xmlns="urn:schemas-microsoft-com:asm.v3">
    <windowsSettings>
      <dpiAware xmlns="http://schemas.microsoft.com/SMI/2005/WindowsSettings">true/PM</dpiAware>
      <dpiAwareness xmlns="http://schemas.microsoft.com/SMI/2016/WindowsSettings">PerMonitorV2</dpiAwareness>
    </windowsSettings>
  </application>
</assembly>
"#;

fn find_windows_sdk_rc() -> Option<PathBuf> {
    let kits = Path::new(r"C:\Program Files (x86)\Windows Kits\10\bin");
    let mut versions: Vec<PathBuf> = fs::read_dir(kits)
        .ok()?
        .filter_map(|e| e.ok().map(|x| x.path()))
        .filter(|p| p.is_dir())
        .collect();
    versions.sort();
    for dir in versions.into_iter().rev() {
        let candidate = dir.join("x64").join("rc.exe");
        if candidate.exists() {
            return Some(candidate);
        }
    }
    None
}

/// Builds a crisp 32x32 32-bit BGRA `.ico` depicting the 4-color SwiftView geometric tiles.
fn build_4tile_ico() -> Vec<u8> {
    let w = 32u32;
    let h = 32u32;
    let xor_bytes = (w * h * 4) as usize;
    let and_bytes = ((w / 8) * h) as usize;
    let dib_size = 40 + xor_bytes + and_bytes;

    let mut out = Vec::with_capacity(6 + 16 + dib_size);
    // ICONDIR
    out.extend_from_slice(&0u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    // ICONDIRENTRY
    out.push(w as u8);
    out.push(h as u8);
    out.push(0);
    out.push(0);
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&(dib_size as u32).to_le_bytes());
    out.extend_from_slice(&22u32.to_le_bytes());
    // BITMAPINFOHEADER
    out.extend_from_slice(&40u32.to_le_bytes());
    out.extend_from_slice(&(w as i32).to_le_bytes());
    out.extend_from_slice(&((h * 2) as i32).to_le_bytes());
    out.extend_from_slice(&1u16.to_le_bytes());
    out.extend_from_slice(&32u16.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&((xor_bytes + and_bytes) as u32).to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());
    out.extend_from_slice(&0u32.to_le_bytes());

    // Bottom-up BGRA pixels: dark frame with 4 vivid tiles
    for row in (0..h).rev() {
        for col in 0..w {
            let color: [u8; 4] = if !(2..30).contains(&col) || !(2..30).contains(&row) {
                [0x2B, 0x2B, 0x2B, 0xFF]
            } else if col == 15 || col == 16 || row == 15 || row == 16 {
                [0x1E, 0x1E, 0x1E, 0xFF]
            } else if row < 15 && col < 15 {
                [0xFF, 0xA3, 0x4D, 0xFF] // Blue
            } else if row < 15 {
                [0x8D, 0xD6, 0x58, 0xFF] // Green
            } else if col < 15 {
                [0x41, 0xB0, 0xF5, 0xFF] // Amber
            } else {
                [0x63, 0x70, 0xEC, 0xFF] // Coral
            };
            out.extend_from_slice(&color);
        }
    }
    out.extend(std::iter::repeat_n(0u8, and_bytes));
    out
}

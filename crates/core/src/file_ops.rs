#![forbid(unsafe_code)]

//! Conflict-free copy/move operations for the 4-slot photo folder workflow.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};

use crate::config::PhotoFolderAction;

const MAX_COLLISION_ATTEMPTS: usize = 10_000;

/// Resolves a collision-free destination path inside `dest_dir`.
/// Never overwrites an existing file: produces `name (1).ext`, `name (2).ext`, etc.
#[must_use]
pub fn resolve_unique_dest_path(dest_dir: &Path, file_name: &str) -> PathBuf {
    let safe_name = Path::new(file_name)
        .file_name()
        .and_then(|n| n.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image.png");
    let candidate = dest_dir.join(safe_name);
    if !candidate.exists() {
        return candidate;
    }

    let path_obj = Path::new(safe_name);
    let stem = path_obj
        .file_stem()
        .and_then(|s| s.to_str())
        .filter(|s| !s.is_empty())
        .unwrap_or("image");
    let ext = path_obj.extension().and_then(|e| e.to_str());

    for n in 1..=MAX_COLLISION_ATTEMPTS {
        let next_name = match ext {
            Some(e) if !e.is_empty() => format!("{stem} ({n}).{e}"),
            _ => format!("{stem} ({n})"),
        };
        let next_path = dest_dir.join(next_name);
        if !next_path.exists() {
            return next_path;
        }
    }
    dest_dir.join(format!("{stem} ({}).png", std::process::id()))
}

/// Copies or safely moves an image to `dest_dir` with automatic collision renaming.
///
/// Cross-volume moves copy first, verify file size matches, and only then remove the original.
pub fn transfer_to_photo_folder(
    src_path: Option<&Path>,
    fallback_bytes: Option<&[u8]>,
    file_name: &str,
    dest_dir: &Path,
    action: PhotoFolderAction,
) -> Result<PathBuf, io::Error> {
    if !dest_dir.is_dir() {
        return Err(io::Error::new(io::ErrorKind::NotFound, "目標資料夾不存在"));
    }

    let dest = resolve_unique_dest_path(dest_dir, file_name);
    match action {
        PhotoFolderAction::Copy => {
            if let Some(src) = src_path {
                let _bytes = fs::copy(src, &dest)?;
            } else if let Some(bytes) = fallback_bytes {
                fs::write(&dest, bytes)?;
            } else {
                return Err(io::Error::new(
                    io::ErrorKind::InvalidInput,
                    "找不到可複製的來源影像資料",
                ));
            }
            Ok(dest)
        }
        PhotoFolderAction::Move => {
            let Some(src) = src_path else {
                return Err(io::Error::new(
                    io::ErrorKind::Unsupported,
                    "壓縮檔或剪貼簿影像僅支援複製，不可移動",
                ));
            };
            move_file_safely(src, &dest)?;
            Ok(dest)
        }
    }
}

fn move_file_safely(src: &Path, dest: &Path) -> Result<(), io::Error> {
    if fs::rename(src, dest).is_ok() {
        return Ok(());
    }
    // Cross-volume fallback: copy, verify byte count matches, then remove source.
    let expected_len = fs::metadata(src)?.len();
    let copied = fs::copy(src, dest)?;
    let actual_len = fs::metadata(dest)?.len();
    if copied != expected_len || actual_len != expected_len {
        let _cleanup = fs::remove_file(dest);
        return Err(io::Error::other("跨磁碟移動驗證失敗，已保留原檔"));
    }
    fs::remove_file(src)?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn collision_renaming_never_overwrites_existing_files() {
        let dir = std::env::temp_dir().join(format!("swiftview_fops_col_{}", std::process::id()));
        drop(fs::remove_dir_all(&dir));
        fs::create_dir_all(&dir).unwrap();

        let first = resolve_unique_dest_path(&dir, "photo.jpg");
        assert_eq!(first, dir.join("photo.jpg"));
        fs::write(&first, b"v0").unwrap();

        let second = resolve_unique_dest_path(&dir, "photo.jpg");
        assert_eq!(second, dir.join("photo (1).jpg"));
        fs::write(&second, b"v1").unwrap();

        let third = resolve_unique_dest_path(&dir, "photo.jpg");
        assert_eq!(third, dir.join("photo (2).jpg"));

        drop(fs::remove_dir_all(&dir));
    }

    #[test]
    fn transfer_copy_and_move_preserve_data_and_handle_archive_restriction() {
        let base = std::env::temp_dir().join(format!("swiftview_fops_mv_{}", std::process::id()));
        drop(fs::remove_dir_all(&base));
        let src_dir = base.join("src");
        let dst_dir = base.join("dst");
        fs::create_dir_all(&src_dir).unwrap();
        fs::create_dir_all(&dst_dir).unwrap();

        let src_file = src_dir.join("pic.png");
        fs::write(&src_file, b"payload-123").unwrap();

        let copied = transfer_to_photo_folder(
            Some(&src_file),
            None,
            "pic.png",
            &dst_dir,
            PhotoFolderAction::Copy,
        )
        .unwrap();
        assert!(src_file.exists());
        assert_eq!(fs::read(&copied).unwrap(), b"payload-123");

        let moved = transfer_to_photo_folder(
            Some(&src_file),
            None,
            "pic.png",
            &dst_dir,
            PhotoFolderAction::Move,
        )
        .unwrap();
        assert!(!src_file.exists());
        assert_eq!(moved, dst_dir.join("pic (1).png"));
        assert_eq!(fs::read(&moved).unwrap(), b"payload-123");

        // Archive entry cannot be moved, only copied.
        let err = transfer_to_photo_folder(
            None,
            Some(b"zip-bytes"),
            "page.webp",
            &dst_dir,
            PhotoFolderAction::Move,
        );
        assert!(err.is_err());

        drop(fs::remove_dir_all(&base));
    }
}

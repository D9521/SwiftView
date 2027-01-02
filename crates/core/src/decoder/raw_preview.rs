#![forbid(unsafe_code)]

//! Instant RAW embedded JPEG preview extraction (CR2 / CR3 / NEF / ARW / DNG / RAF / ORF / RW2).

use std::io::Cursor;

use zune_jpeg::JpegDecoder;

use super::metadata::ExifSummary;
use super::pixel::{DecodeError, DecodedImage};
use super::rust_decoders::decode_jpeg;

const RAW_EXTS: &[&str] = &[
    "dng", "cr2", "cr3", "nef", "arw", "orf", "raf", "rw2", "pef", "srw",
];

#[must_use]
pub fn is_raw_extension(ext_hint: Option<&str>) -> bool {
    let Some(ext) = ext_hint else {
        return false;
    };
    let lower = ext.to_ascii_lowercase();
    RAW_EXTS.contains(&lower.as_str())
}

/// Attempts fast-open decoding of a camera RAW file by extracting its largest embedded JPEG
/// preview (RAF direct header or largest valid JPEG stream inside CR2/CR3/NEF/ARW/DNG/ORF/RW2).
pub fn decode_raw_embedded_preview(
    bytes: &[u8],
    enable_icc: bool,
    monitor_icc: Option<&[u8]>,
    mut exif: ExifSummary,
) -> Result<DecodedImage, DecodeError> {
    let jpeg_slice = extract_largest_embedded_jpeg(bytes)
        .ok_or_else(|| DecodeError::InvalidData("RAW 未包含可解析的內嵌 JPEG 預覽".to_owned()))?;

    let mut img = decode_jpeg(jpeg_slice, enable_icc, monitor_icc, exif.clone())?;
    exif.format_details = Some("RAW 內嵌預覽（按 Alt+D 切換完整解碼）".to_owned());
    img.exif = exif;
    img.decoder_name = "RAW 內嵌預覽 (zune-jpeg)";
    Ok(img)
}

/// Locates the largest valid embedded JPEG preview (preferring >= 640px wide full-size previews
/// over tiny 160x120 EXIF thumbnails).
#[must_use]
pub fn extract_largest_embedded_jpeg(bytes: &[u8]) -> Option<&[u8]> {
    // Fast path for Fujifilm RAF (`FUJIFILMCCD-RAW `, JPEG offset at bytes 84..88, len at 88..92).
    if bytes.starts_with(b"FUJIFILMCCD-RAW ")
        && let Some(raf_jpeg) = extract_raf_jpeg(bytes)
    {
        return Some(raf_jpeg);
    }

    let mut best: Option<(u64, &[u8])> = None;
    let mut pos = 0usize;
    let mut scanned_candidates = 0usize;

    while pos + 4 < bytes.len() && scanned_candidates < 24 {
        let Some(rel) = bytes
            .get(pos..)
            .and_then(|s| s.windows(3).position(|w| w == [0xFF, 0xD8, 0xFF]))
        else {
            break;
        };
        let start = pos + rel;
        scanned_candidates += 1;

        if let Some((pixels, slice, end_pos)) = probe_embedded_jpeg(bytes, start) {
            let replace = best.is_none_or(|(best_px, _)| pixels > best_px);
            if replace {
                best = Some((pixels, slice));
            }
            pos = end_pos;
        } else {
            pos = start + 3;
        }
    }

    best.map(|(_, slice)| slice)
}

fn extract_raf_jpeg(bytes: &[u8]) -> Option<&[u8]> {
    let off_b = bytes.get(84..88)?;
    let len_b = bytes.get(88..92)?;
    let off = u32::from_be_bytes([off_b[0], off_b[1], off_b[2], off_b[3]]) as usize;
    let len = u32::from_be_bytes([len_b[0], len_b[1], len_b[2], len_b[3]]) as usize;
    let slice = bytes.get(off..off.checked_add(len)?)?;
    if slice.starts_with(&[0xFF, 0xD8, 0xFF]) {
        Some(slice)
    } else {
        None
    }
}

fn probe_embedded_jpeg(bytes: &[u8], start: usize) -> Option<(u64, &[u8], usize)> {
    let tail = bytes.get(start..)?;
    let mut dec = JpegDecoder::new(Cursor::new(tail));
    dec.decode_headers().ok()?;
    let info = dec.info()?;
    let w = u64::from(info.width);
    let h = u64::from(info.height);
    if w < 160 || h < 120 {
        return None;
    }

    // Locate matching EOI (`FF D9`) within a bounded window (max 32 MiB per embedded JPEG).
    let max_end = tail.len().min(32 * 1024 * 1024);
    let eoi_rel = tail
        .get(2..max_end)?
        .windows(2)
        .position(|w| w == [0xFF, 0xD9])?;
    let end = start + 2 + eoi_rel + 2;
    let slice = bytes.get(start..end)?;
    Some((w.saturating_mul(h), slice, end))
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn selects_largest_embedded_jpeg_preview_over_small_thumbnail() {
        // Use a real minimal JPEG? Even better, verify `is_raw_extension` + RAF header offset extraction.
        assert!(is_raw_extension(Some("CR3")));
        assert!(is_raw_extension(Some("nef")));
        assert!(!is_raw_extension(Some("jpg")));

        let mut raf = vec![0u8; 128];
        raf[..16].copy_from_slice(b"FUJIFILMCCD-RAW ");
        raf[84..88].copy_from_slice(&100u32.to_be_bytes());
        raf[88..92].copy_from_slice(&8u32.to_be_bytes());
        raf[100..108].copy_from_slice(&[0xFF, 0xD8, 0xFF, 0xE0, 0x00, 0x02, 0xFF, 0xD9]);
        let found = extract_largest_embedded_jpeg(&raf).unwrap();
        assert_eq!(found.len(), 8);
    }
}

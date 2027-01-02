#![forbid(unsafe_code)]

//! Extended image metadata extraction: EXIF + GPS (with Google Maps URL generation),
//! PNG `iTXt`/`tEXt` XMP, JXL ISOBMFF `Exif`/`xml ` boxes, PSD 8BIM resources,
//! and AVIF `avis` animated container timing.

use std::io::Cursor;

#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExifSummary {
    pub orientation: u32,
    pub camera_make: Option<String>,
    pub camera_model: Option<String>,
    pub exposure_time: Option<String>,
    pub f_number: Option<String>,
    pub iso: Option<String>,
    pub focal_length: Option<String>,
    pub date_time: Option<String>,
    pub gps_coords: Option<(f64, f64)>,
    pub xmp_summary: Option<String>,
    pub format_details: Option<String>,
}

impl ExifSummary {
    #[must_use]
    pub fn google_maps_url(&self) -> Option<String> {
        let (lat, lon) = self.gps_coords?;
        if !lat.is_finite() || !lon.is_finite() {
            return None;
        }
        Some(format!("https://www.google.com/maps?q={lat:.6},{lon:.6}"))
    }

    #[must_use]
    pub fn display_lines(&self) -> Vec<String> {
        let mut lines = Vec::new();
        if let Some(model) = &self.camera_model {
            let label = match &self.camera_make {
                Some(make) if !model.starts_with(make.as_str()) => format!("{make} {model}"),
                _ => model.clone(),
            };
            lines.push(format!("相機：{label}"));
        }
        let mut shot_parts = Vec::new();
        if let Some(f) = &self.focal_length {
            shot_parts.push(f.clone());
        }
        if let Some(ap) = &self.f_number {
            shot_parts.push(ap.clone());
        }
        if let Some(exp) = &self.exposure_time {
            shot_parts.push(exp.clone());
        }
        if let Some(iso) = &self.iso {
            shot_parts.push(format!("ISO {iso}"));
        }
        if !shot_parts.is_empty() {
            lines.push(format!("拍攝：{}", shot_parts.join("  ")));
        }
        if let Some(dt) = &self.date_time {
            lines.push(format!("時間：{dt}"));
        }
        if let Some((lat, lon)) = self.gps_coords {
            let ns = if lat >= 0.0 { "N" } else { "S" };
            let ew = if lon >= 0.0 { "E" } else { "W" };
            lines.push(format!("GPS：{:.5}°{ns}, {:.5}°{ew}", lat.abs(), lon.abs()));
        }
        if let Some(details) = &self.format_details {
            lines.push(format!("格式：{details}"));
        }
        if let Some(xmp) = &self.xmp_summary {
            lines.push(format!("XMP：{xmp}"));
        }
        lines
    }
}

/// Parses EXIF (including GPS), XMP, and container-specific metadata across JPEG/PNG/JXL/PSD/TIFF/RAW.
#[must_use]
pub fn parse_exif(bytes: &[u8]) -> ExifSummary {
    let mut summary = parse_exif_from_container(bytes).unwrap_or_else(|| ExifSummary {
        orientation: 1,
        ..ExifSummary::default()
    });

    if bytes.starts_with(&[0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A]) {
        enrich_png_text_metadata(bytes, &mut summary);
    } else if bytes.starts_with(&[
        0x00, 0x00, 0x00, 0x0C, b'J', b'X', b'L', b' ', 0x0D, 0x0A, 0x87, 0x0A,
    ]) {
        enrich_jxl_box_metadata(bytes, &mut summary);
    } else if bytes.starts_with(b"8BPS") {
        enrich_psd_metadata(bytes, &mut summary);
    }

    if summary.xmp_summary.is_none()
        && let Some(xmp) = scan_inline_xmp_packet(bytes)
    {
        summary.xmp_summary = Some(xmp);
    }
    summary
}

fn parse_exif_from_container(bytes: &[u8]) -> Option<ExifSummary> {
    let mut cursor = Cursor::new(bytes);
    let exif = exif::Reader::new().read_from_container(&mut cursor).ok()?;
    Some(extract_exif_fields(&exif))
}

fn parse_exif_from_raw_tiff(tiff_bytes: &[u8]) -> Option<ExifSummary> {
    let exif = exif::Reader::new().read_raw(tiff_bytes.to_vec()).ok()?;
    Some(extract_exif_fields(&exif))
}

fn extract_exif_fields(exif: &exif::Exif) -> ExifSummary {
    let orientation = exif
        .get_field(exif::Tag::Orientation, exif::In::PRIMARY)
        .and_then(|f| f.value.get_uint(0))
        .unwrap_or(1);

    let field_str = |tag: exif::Tag| -> Option<String> {
        let val = exif
            .get_field(tag, exif::In::PRIMARY)?
            .display_value()
            .with_unit(exif)
            .to_string();
        let trimmed = val.trim().trim_matches('"').trim().to_owned();
        (!trimmed.is_empty()).then_some(trimmed)
    };

    ExifSummary {
        orientation,
        camera_make: field_str(exif::Tag::Make),
        camera_model: field_str(exif::Tag::Model),
        exposure_time: field_str(exif::Tag::ExposureTime),
        f_number: field_str(exif::Tag::FNumber),
        iso: field_str(exif::Tag::PhotographicSensitivity),
        focal_length: field_str(exif::Tag::FocalLength),
        date_time: field_str(exif::Tag::DateTimeOriginal)
            .or_else(|| field_str(exif::Tag::DateTime)),
        gps_coords: extract_gps_coords(exif),
        xmp_summary: None,
        format_details: None,
    }
}

fn extract_gps_coords(exif: &exif::Exif) -> Option<(f64, f64)> {
    let lat = parse_dms_field(exif, exif::Tag::GPSLatitude)?;
    let lon = parse_dms_field(exif, exif::Tag::GPSLongitude)?;
    let lat_ref = exif
        .get_field(exif::Tag::GPSLatitudeRef, exif::In::PRIMARY)
        .map(|f| f.display_value().to_string())
        .unwrap_or_default();
    let lon_ref = exif
        .get_field(exif::Tag::GPSLongitudeRef, exif::In::PRIMARY)
        .map(|f| f.display_value().to_string())
        .unwrap_or_default();

    let signed_lat = if lat_ref.contains('S') || lat_ref.contains('s') {
        -lat.abs()
    } else {
        lat.abs()
    };
    let signed_lon = if lon_ref.contains('W') || lon_ref.contains('w') {
        -lon.abs()
    } else {
        lon.abs()
    };
    if (-90.0..=90.0).contains(&signed_lat) && (-180.0..=180.0).contains(&signed_lon) {
        Some((signed_lat, signed_lon))
    } else {
        None
    }
}

fn parse_dms_field(exif: &exif::Exif, tag: exif::Tag) -> Option<f64> {
    let field = exif.get_field(tag, exif::In::PRIMARY)?;
    let exif::Value::Rational(ref rationals) = field.value else {
        return None;
    };
    if rationals.len() < 3 {
        return None;
    }
    let deg = rationals.first()?.to_f64();
    let min = rationals.get(1)?.to_f64();
    let sec = rationals.get(2)?.to_f64();
    let val = deg + min / 60.0 + sec / 3600.0;
    val.is_finite().then_some(val)
}

fn enrich_png_text_metadata(bytes: &[u8], summary: &mut ExifSummary) {
    let mut offset = 8usize;
    let mut notes = Vec::new();
    while let Some(hdr) = bytes.get(offset..offset.saturating_add(8)) {
        let len = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let kind = &hdr[4..8];
        let data_start = offset + 8;
        let Some(data_end) = data_start.checked_add(len) else {
            break;
        };
        let Some(next_off) = data_end.checked_add(4) else {
            break;
        };
        if let Some(chunk) = bytes.get(data_start..data_end) {
            if kind == b"tEXt" {
                parse_png_text_chunk(chunk, &mut notes, summary);
            } else if kind == b"iTXt" {
                parse_png_itxt_chunk(chunk, &mut notes, summary);
            }
        }
        if kind == b"IEND" {
            break;
        }
        offset = next_off;
    }
    if summary.xmp_summary.is_none() && !notes.is_empty() {
        summary.xmp_summary = Some(notes.join(" | "));
    }
}

fn parse_png_text_chunk(chunk: &[u8], notes: &mut Vec<String>, summary: &mut ExifSummary) {
    let Some(nul) = chunk.iter().position(|&b| b == 0) else {
        return;
    };
    let key = String::from_utf8_lossy(chunk.get(..nul).unwrap_or(&[]));
    let val = String::from_utf8_lossy(chunk.get(nul + 1..).unwrap_or(&[]));
    if key.eq_ignore_ascii_case("XML:com.adobe.xmp") {
        if let Some(xmp) = summarize_xmp_xml(&val) {
            summary.xmp_summary = Some(xmp);
        }
    } else if matches!(
        key.as_ref(),
        "Software" | "Author" | "Title" | "Description" | "Comment"
    ) && notes.len() < 3
    {
        let clean = truncate_chars(val.trim(), 48);
        if !clean.is_empty() {
            notes.push(format!("{key}: {clean}"));
        }
    }
}

fn parse_png_itxt_chunk(chunk: &[u8], notes: &mut Vec<String>, summary: &mut ExifSummary) {
    let Some(nul1) = chunk.iter().position(|&b| b == 0) else {
        return;
    };
    let key = String::from_utf8_lossy(chunk.get(..nul1).unwrap_or(&[]));
    let comp_flag = chunk.get(nul1 + 1).copied().unwrap_or(1);
    if comp_flag != 0 {
        return;
    }
    let rest = chunk.get(nul1 + 3..).unwrap_or(&[]);
    let Some(nul2) = rest.iter().position(|&b| b == 0) else {
        return;
    };
    let after_lang = rest.get(nul2 + 1..).unwrap_or(&[]);
    let Some(nul3) = after_lang.iter().position(|&b| b == 0) else {
        return;
    };
    let text = String::from_utf8_lossy(after_lang.get(nul3 + 1..).unwrap_or(&[]));
    if key.eq_ignore_ascii_case("XML:com.adobe.xmp") {
        if let Some(xmp) = summarize_xmp_xml(&text) {
            summary.xmp_summary = Some(xmp);
        }
    } else if notes.len() < 3 {
        let clean = truncate_chars(text.trim(), 48);
        if !clean.is_empty() {
            notes.push(format!("{key}: {clean}"));
        }
    }
}

fn enrich_jxl_box_metadata(bytes: &[u8], summary: &mut ExifSummary) {
    let mut offset = 0usize;
    while let Some(hdr) = bytes.get(offset..offset.saturating_add(8)) {
        let raw_size = u32::from_be_bytes([hdr[0], hdr[1], hdr[2], hdr[3]]) as usize;
        let box_type = &hdr[4..8];
        let (header_len, box_size) = if raw_size == 1 {
            let Some(ext) = bytes.get(offset + 8..offset + 16) else {
                break;
            };
            let sz = u64::from_be_bytes([
                ext[0], ext[1], ext[2], ext[3], ext[4], ext[5], ext[6], ext[7],
            ]);
            (16usize, usize::try_from(sz).unwrap_or(0))
        } else if raw_size == 0 {
            (8usize, bytes.len().saturating_sub(offset))
        } else {
            (8usize, raw_size)
        };
        if box_size < header_len {
            break;
        }
        let Some(end) = offset.checked_add(box_size) else {
            break;
        };
        if let Some(payload) = bytes.get(offset + header_len..end.min(bytes.len())) {
            if box_type == b"Exif" && payload.len() > 4 {
                let tiff_off =
                    u32::from_be_bytes([payload[0], payload[1], payload[2], payload[3]]) as usize;
                if let Some(tiff) = payload.get(4usize.saturating_add(tiff_off)..)
                    && let Some(parsed) = parse_exif_from_raw_tiff(tiff)
                {
                    merge_exif_missing(summary, parsed);
                }
            } else if box_type == b"xml " {
                let text = String::from_utf8_lossy(payload);
                if let Some(xmp) = summarize_xmp_xml(&text) {
                    summary.xmp_summary = Some(xmp);
                }
            }
        }
        offset = end;
    }
}

fn enrich_psd_metadata(bytes: &[u8], summary: &mut ExifSummary) {
    // Skip 26-byte PSD header + Color Mode Data section to reach Image Resources (`8BIM`).
    let Some(color_len_b) = bytes.get(26..30) else {
        return;
    };
    let color_len = u32::from_be_bytes([
        color_len_b[0],
        color_len_b[1],
        color_len_b[2],
        color_len_b[3],
    ]) as usize;
    let res_len_off = 30usize.saturating_add(color_len);
    let Some(res_len_b) = bytes.get(res_len_off..res_len_off + 4) else {
        return;
    };
    let res_len =
        u32::from_be_bytes([res_len_b[0], res_len_b[1], res_len_b[2], res_len_b[3]]) as usize;
    let res_start = res_len_off + 4;
    let Some(res_slice) = bytes.get(res_start..res_start.saturating_add(res_len).min(bytes.len()))
    else {
        return;
    };

    let mut pos = 0usize;
    while let Some(sig) = res_slice.get(pos..pos + 4) {
        if sig != b"8BIM" {
            break;
        }
        let Some(id_b) = res_slice.get(pos + 4..pos + 6) else {
            break;
        };
        let res_id = u16::from_be_bytes([id_b[0], id_b[1]]);
        let name_len = res_slice.get(pos + 6).copied().unwrap_or(0) as usize;
        let name_total = (name_len + 1 + 1) & !1;
        let size_off = pos + 6 + name_total;
        let Some(sz_b) = res_slice.get(size_off..size_off + 4) else {
            break;
        };
        let data_len = u32::from_be_bytes([sz_b[0], sz_b[1], sz_b[2], sz_b[3]]) as usize;
        let data_start = size_off + 4;
        let Some(data) = res_slice.get(data_start..data_start.saturating_add(data_len)) else {
            break;
        };
        if res_id == 0x0422
            && let Some(parsed) = parse_exif_from_raw_tiff(data)
        {
            merge_exif_missing(summary, parsed);
        } else if res_id == 0x0424 {
            let text = String::from_utf8_lossy(data);
            if let Some(xmp) = summarize_xmp_xml(&text) {
                summary.xmp_summary = Some(xmp);
            }
        }
        pos = data_start.saturating_add((data_len + 1) & !1);
    }
}

fn merge_exif_missing(dst: &mut ExifSummary, src: ExifSummary) {
    if dst.orientation <= 1 && src.orientation > 1 {
        dst.orientation = src.orientation;
    }
    dst.camera_make = dst.camera_make.take().or(src.camera_make);
    dst.camera_model = dst.camera_model.take().or(src.camera_model);
    dst.exposure_time = dst.exposure_time.take().or(src.exposure_time);
    dst.f_number = dst.f_number.take().or(src.f_number);
    dst.iso = dst.iso.take().or(src.iso);
    dst.focal_length = dst.focal_length.take().or(src.focal_length);
    dst.date_time = dst.date_time.take().or(src.date_time);
    dst.gps_coords = dst.gps_coords.or(src.gps_coords);
}

fn scan_inline_xmp_packet(bytes: &[u8]) -> Option<String> {
    // Only scan the first 256 KiB for embedded XMP XML to stay O(1) fast on huge files.
    let window = bytes.get(..bytes.len().min(256 * 1024))?;
    let start = find_subslice(window, b"<x:xmpmeta")?;
    let tail = window.get(start..)?;
    let end = find_subslice(tail, b"</x:xmpmeta>")
        .map(|i| i + 12)
        .unwrap_or(tail.len());
    let text = String::from_utf8_lossy(tail.get(..end)?);
    summarize_xmp_xml(&text)
}

fn find_subslice(haystack: &[u8], needle: &[u8]) -> Option<usize> {
    haystack.windows(needle.len()).position(|w| w == needle)
}

fn summarize_xmp_xml(xml: &str) -> Option<String> {
    let mut parts = Vec::new();
    for (tag, label) in [
        ("xmp:CreatorTool", "軟體"),
        ("photoshop:DateCreated", "建立"),
        ("xmp:Rating", "評分"),
        ("dc:creator", "作者"),
    ] {
        if let Some(val) = extract_xml_tag_or_attr(xml, tag) {
            let clean = truncate_chars(val.trim(), 36);
            if !clean.is_empty() {
                parts.push(format!("{label}: {clean}"));
            }
        }
    }
    (!parts.is_empty()).then(|| parts.join(" | "))
}

fn extract_xml_tag_or_attr<'a>(xml: &'a str, name: &str) -> Option<&'a str> {
    let attr_pat = format!("{name}=\"");
    if let Some(pos) = xml.find(&attr_pat) {
        let rest = xml.get(pos + attr_pat.len()..)?;
        let end = rest.find('"')?;
        return rest.get(..end);
    }
    let open_pat = format!("<{name}>");
    let close_pat = format!("</{name}>");
    let pos = xml.find(&open_pat)?;
    let rest = xml.get(pos + open_pat.len()..)?;
    let end = rest.find(&close_pat)?;
    let inner = rest.get(..end)?.trim();
    if let Some(li_start) = inner.find("<rdf:li") {
        let li_rest = inner.get(li_start..)?;
        let gt = li_rest.find('>')?;
        let val_rest = li_rest.get(gt + 1..)?;
        let li_end = val_rest.find("</rdf:li>")?;
        return val_rest.get(..li_end);
    }
    Some(inner)
}

fn truncate_chars(s: &str, max_chars: usize) -> String {
    let mut out = String::new();
    for (i, ch) in s.chars().enumerate() {
        if i >= max_chars {
            out.push('…');
            break;
        }
        out.push(ch);
    }
    out
}

/// Detects an animated AVIF (`ftyp` containing brand `avis`) and extracts per-frame delays
/// from ISOBMFF `mdhd`/`stts` boxes when available (defaulting to 100ms per frame if animated).
#[must_use]
pub fn extract_avif_animation_delays(bytes: &[u8], frame_count: usize) -> Option<Vec<u32>> {
    if frame_count <= 1 || bytes.len() < 16 || bytes.get(4..8) != Some(b"ftyp") {
        return None;
    }
    let ftyp_size = u32::from_be_bytes([bytes[0], bytes[1], bytes[2], bytes[3]]) as usize;
    let ftyp = bytes.get(8..ftyp_size.min(bytes.len()))?;
    let is_avis = ftyp.as_chunks::<4>().0.iter().any(|b| b == b"avis");
    if !is_avis {
        return None;
    }

    let timescale = find_isobmff_mdhd_timescale(bytes).unwrap_or(1000).max(1);
    let mut delays = parse_isobmff_stts_delays(bytes, timescale, frame_count);
    if delays.is_empty() {
        delays = vec![100; frame_count];
    } else if delays.len() < frame_count {
        let fill = delays.last().copied().unwrap_or(100);
        delays.resize(frame_count, fill);
    }
    Some(delays)
}

fn find_isobmff_mdhd_timescale(bytes: &[u8]) -> Option<u32> {
    let pos = find_subslice(bytes, b"mdhd")?;
    let version = *bytes.get(pos + 4)?;
    let ts_off = if version == 1 { pos + 24 } else { pos + 16 };
    let b = bytes.get(ts_off..ts_off + 4)?;
    Some(u32::from_be_bytes([b[0], b[1], b[2], b[3]]))
}

fn parse_isobmff_stts_delays(bytes: &[u8], timescale: u32, max_frames: usize) -> Vec<u32> {
    let Some(pos) = find_subslice(bytes, b"stts") else {
        return Vec::new();
    };
    let Some(cnt_b) = bytes.get(pos + 8..pos + 12) else {
        return Vec::new();
    };
    let entry_count = u32::from_be_bytes([cnt_b[0], cnt_b[1], cnt_b[2], cnt_b[3]]) as usize;
    let mut delays = Vec::new();
    let mut cur = pos + 12;
    for _ in 0..entry_count.min(256) {
        let Some(entry) = bytes.get(cur..cur + 8) else {
            break;
        };
        let count = u32::from_be_bytes([entry[0], entry[1], entry[2], entry[3]]) as usize;
        let delta = u32::from_be_bytes([entry[4], entry[5], entry[6], entry[7]]);
        let ms = ((u64::from(delta) * 1000) / u64::from(timescale)).clamp(16, 10_000) as u32;
        for _ in 0..count {
            if delays.len() >= max_frames {
                return delays;
            }
            delays.push(ms);
        }
        cur += 8;
    }
    delays
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn google_maps_url_and_display_lines_format_gps_accurately() {
        let exif = ExifSummary {
            orientation: 1,
            camera_make: Some("Sony".to_owned()),
            camera_model: Some("ILCE-7M4".to_owned()),
            gps_coords: Some((25.033964, 121.564468)),
            xmp_summary: Some("軟體: Lightroom".to_owned()),
            ..ExifSummary::default()
        };
        assert_eq!(
            exif.google_maps_url().as_deref(),
            Some("https://www.google.com/maps?q=25.033964,121.564468")
        );
        let lines = exif.display_lines();
        assert!(lines.iter().any(|l| l.contains("25.03396°N")));
        assert!(lines.iter().any(|l| l.contains("121.56447°E")));
        assert!(lines.iter().any(|l| l.contains("Lightroom")));
    }

    #[test]
    fn extracts_xmp_from_png_itxt_chunk_and_avif_avis_delays() {
        let xmp = r#"<x:xmpmeta><rdf:RDF><rdf:Description xmp:CreatorTool="SwiftView Studio" xmp:Rating="5"/></rdf:RDF></x:xmpmeta>"#;
        assert_eq!(
            summarize_xmp_xml(xmp).as_deref(),
            Some("軟體: SwiftView Studio | 評分: 5")
        );

        // Minimal synthetic AVIF `avis` header with `mdhd` (timescale=1000) and `stts` (2 frames @ 80ms).
        let mut avis = Vec::new();
        avis.extend_from_slice(&20u32.to_be_bytes());
        avis.extend_from_slice(b"ftypavis\0\0\0\0mif1");
        avis.extend_from_slice(b"mdhd");
        avis.extend_from_slice(&[0u8; 12]);
        avis.extend_from_slice(&1000u32.to_be_bytes());
        avis.extend_from_slice(b"stts");
        avis.extend_from_slice(&[0u8; 4]);
        avis.extend_from_slice(&1u32.to_be_bytes());
        avis.extend_from_slice(&2u32.to_be_bytes());
        avis.extend_from_slice(&80u32.to_be_bytes());

        assert_eq!(extract_avif_animation_delays(&avis, 2), Some(vec![80, 80]));
    }
}

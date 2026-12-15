use flate2::{read::DeflateDecoder, write::ZlibEncoder, Compression};
use std::fs::File;
use std::io::{Read, Write};
use std::path::Path;
use zip::ZipArchive;

use crate::sha256::sha256_hex;

const PNG_SIG: &[u8; 8] = b"\x89PNG\r\n\x1a\n";

pub struct ExtractedApp {
    pub bundle_id: String,
    pub bundle_name: String,
    pub executable_name: String,
    pub minimum_os: String,
    pub version: String,
    pub sdk: String,
    pub executable_bytes: Vec<u8>,
    pub executable_sha256: String,
    pub icon_filename: Option<String>,
    pub app_dir_name: String,
}

/// Locate the iOS `.app` root prefix inside a ZIP-based package (`.ipa`, `.tipa`,
/// or zipped `.app` bundle).
///
/// Supported layouts (checked in priority order):
/// 1. `Payload/<Name>.app/Info.plist` (standard `.ipa` / TrollStore `.tipa`)
/// 2. `<Name>.app/Info.plist` (zipped `.app` bundle)
/// 3. `Info.plist` directly at ZIP root (zipped `.app` contents)
///
/// Returns `(entry_prefix, app_dir_name, info_plist_zip_index)`.
pub fn find_zip_app_layout<R: Read + std::io::Seek>(
    archive: &mut ZipArchive<R>,
    archive_path: Option<&Path>,
) -> Option<(String, String, usize)> {
    let mut direct_app: Option<(String, String, usize)> = None;
    let mut root_info: Option<usize> = None;

    for i in 0..archive.len() {
        let Ok(file) = archive.by_index(i) else {
            continue;
        };
        let name = file.name().trim_start_matches("./");
        if name.starts_with("__MACOSX/") || name.contains("/__MACOSX/") {
            continue;
        }
        if name.starts_with("Payload/") && name.ends_with(".app/Info.plist") {
            let parts: Vec<&str> = name.split('/').collect();
            if parts.len() == 3 && !parts[1].is_empty() {
                let app_dir = parts[1].to_string();
                let prefix = format!("Payload/{app_dir}/");
                return Some((prefix, app_dir, i));
            }
        } else if direct_app.is_none() && name.ends_with(".app/Info.plist") {
            let parts: Vec<&str> = name.split('/').collect();
            if parts.len() == 2 && !parts[0].is_empty() {
                let app_dir = parts[0].to_string();
                let prefix = format!("{app_dir}/");
                direct_app = Some((prefix, app_dir, i));
            }
        } else if root_info.is_none() && name == "Info.plist" {
            root_info = Some(i);
        }
    }

    if let Some(found) = direct_app {
        return Some(found);
    }
    if let Some(idx) = root_info {
        let stem = archive_path
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .filter(|s| !s.is_empty())
            .unwrap_or("App");
        let app_dir = if stem.to_ascii_lowercase().ends_with(".app") {
            stem.to_string()
        } else {
            format!("{stem}.app")
        };
        return Some((String::new(), app_dir, idx));
    }
    None
}

pub fn unpack_ipa<P: AsRef<Path>>(ipa_path: P) -> Result<ExtractedApp, String> {
    let path = ipa_path.as_ref();
    if path.is_dir() {
        let app_dir_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("App.app")
            .to_string();
        return unpack_app_dir(path, &app_dir_name);
    }
    if crate::deb::is_deb_path(path) {
        let extracted = crate::deb::extract_deb_app(path)?;
        return unpack_app_dir(&extracted.app_dir, &extracted.app_dir_name);
    }
    let file = File::open(path).map_err(|e| format!("Failed to open package: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("Invalid ZIP archive: {e}"))?;

    let (prefix, app_dir_name, info_idx) = find_zip_app_layout(&mut archive, Some(path))
        .ok_or_else(|| {
            "Could not find Payload/*.app/Info.plist or *.app/Info.plist in archive".to_string()
        })?;

    let mut info_bytes = Vec::new();
    {
        let mut f = archive
            .by_index(info_idx)
            .map_err(|e| format!("Zip entry error: {e}"))?;
        f.read_to_end(&mut info_bytes)
            .map_err(|e| format!("Failed to read Info.plist: {e}"))?;
    }

    let plist_val: plist::Value = plist::Value::from_reader(std::io::Cursor::new(&info_bytes))
        .map_err(|e| format!("Failed to parse Info.plist: {e}"))?;

    let dict = plist_val
        .as_dictionary()
        .ok_or_else(|| "Info.plist root is not a dictionary".to_string())?;

    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .unwrap_or("unknown.bundle")
        .to_string();

    let bundle_name = dict
        .get("CFBundleDisplayName")
        .or_else(|| dict.get("CFBundleName"))
        .and_then(|v| v.as_string())
        .unwrap_or(&bundle_id)
        .to_string();

    let executable_name = dict
        .get("CFBundleExecutable")
        .and_then(|v| v.as_string())
        .ok_or_else(|| "Missing CFBundleExecutable in Info.plist".to_string())?
        .to_string();

    let minimum_os = dict
        .get("MinimumOSVersion")
        .and_then(|v| v.as_string())
        .unwrap_or("15.0")
        .to_string();

    let version = dict
        .get("CFBundleShortVersionString")
        .or_else(|| dict.get("CFBundleVersion"))
        .and_then(|v| v.as_string())
        .unwrap_or("1.0")
        .to_string();

    let sdk = dict
        .get("DTSDKName")
        .and_then(|v| v.as_string())
        .unwrap_or("iphoneos")
        .to_string();

    // Collect primary icon candidates using Info.plist metadata
    let (primary_files, primary_names) = collect_primary_icon_prefixes(dict);
    let mut icon_candidates: Vec<(String, u64)> = Vec::new();
    for i in 0..archive.len() {
        if let Ok(file) = archive.by_index(i) {
            let raw_name = file.name().trim_start_matches("./");
            if raw_name.starts_with("__MACOSX/") || raw_name.contains("/__MACOSX/") {
                continue;
            }
            if let Some(filename) = raw_name.strip_prefix(&prefix) {
                if filename.to_ascii_lowercase().ends_with(".png") {
                    icon_candidates.push((filename.to_string(), file.size()));
                }
            }
        }
    }
    let icon_filename = pick_best_icon_name(&icon_candidates, &primary_files, &primary_names, None);

    // Read the main executable binary
    let exec_path = format!("{prefix}{executable_name}");
    let exec_idx = (0..archive.len())
        .find(|&i| {
            archive
                .by_index(i)
                .ok()
                .is_some_and(|f| f.name().trim_start_matches("./") == exec_path)
        })
        .ok_or_else(|| format!("Could not find executable '{exec_path}' in archive"))?;
    let mut exec_entry = archive
        .by_index(exec_idx)
        .map_err(|e| format!("Could not open executable '{exec_path}' in archive: {e}"))?;

    let mut executable_bytes = Vec::new();
    exec_entry
        .read_to_end(&mut executable_bytes)
        .map_err(|e| format!("Failed to read executable bytes: {e}"))?;

    let executable_sha256 = sha256_hex(&executable_bytes);

    Ok(ExtractedApp {
        bundle_id,
        bundle_name,
        executable_name,
        minimum_os,
        version,
        sdk,
        executable_bytes,
        executable_sha256,
        icon_filename,
        app_dir_name,
    })
}

fn unpack_app_dir(app_dir: &Path, app_dir_name: &str) -> Result<ExtractedApp, String> {
    let info_path = app_dir.join("Info.plist");
    let info_bytes = std::fs::read(&info_path)
        .map_err(|e| format!("Failed to read {}: {e}", info_path.display()))?;
    let plist_val: plist::Value = plist::Value::from_reader(std::io::Cursor::new(&info_bytes))
        .map_err(|e| format!("Failed to parse Info.plist: {e}"))?;
    let dict = plist_val
        .as_dictionary()
        .ok_or_else(|| "Info.plist root is not a dictionary".to_string())?;

    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(|v| v.as_string())
        .unwrap_or("unknown.bundle")
        .to_string();
    let bundle_name = dict
        .get("CFBundleDisplayName")
        .or_else(|| dict.get("CFBundleName"))
        .and_then(|v| v.as_string())
        .unwrap_or(&bundle_id)
        .to_string();
    let executable_name = dict
        .get("CFBundleExecutable")
        .and_then(|v| v.as_string())
        .ok_or_else(|| "Missing CFBundleExecutable in Info.plist".to_string())?
        .to_string();
    let minimum_os = dict
        .get("MinimumOSVersion")
        .and_then(|v| v.as_string())
        .unwrap_or("15.0")
        .to_string();
    let version = dict
        .get("CFBundleShortVersionString")
        .or_else(|| dict.get("CFBundleVersion"))
        .and_then(|v| v.as_string())
        .unwrap_or("1.0")
        .to_string();
    let sdk = dict
        .get("DTSDKName")
        .and_then(|v| v.as_string())
        .unwrap_or("iphoneos")
        .to_string();

    let (primary_files, primary_names) = collect_primary_icon_prefixes(dict);
    let mut icon_candidates: Vec<(String, u64)> = Vec::new();
    fn collect_pngs(base: &Path, dir: &Path, out: &mut Vec<(String, u64)>) {
        if let Ok(entries) = std::fs::read_dir(dir) {
            for entry in entries.flatten() {
                let p = entry.path();
                if p.is_dir() {
                    collect_pngs(base, &p, out);
                } else if p.is_file() {
                    if let Ok(rel) = p.strip_prefix(base) {
                        let s = rel.to_string_lossy().replace('\\', "/");
                        if s.to_ascii_lowercase().ends_with(".png") {
                            let sz = entry.metadata().map(|m| m.len()).unwrap_or(0);
                            out.push((s, sz));
                        }
                    }
                }
            }
        }
    }
    collect_pngs(app_dir, app_dir, &mut icon_candidates);
    let icon_filename = pick_best_icon_name(&icon_candidates, &primary_files, &primary_names, None);

    let exec_path = app_dir.join(&executable_name);
    let executable_bytes = std::fs::read(&exec_path)
        .map_err(|e| format!("Could not find executable '{}': {e}", exec_path.display()))?;
    let executable_sha256 = sha256_hex(&executable_bytes);

    Ok(ExtractedApp {
        bundle_id,
        bundle_name,
        executable_name,
        minimum_os,
        version,
        sdk,
        executable_bytes,
        executable_sha256,
        icon_filename,
        app_dir_name: app_dir_name.to_string(),
    })
}

fn png_chunk_crc(chunk_type: &[u8; 4], data: &[u8]) -> u32 {
    let mut hasher = crc32fast::Hasher::new();
    hasher.update(chunk_type);
    hasher.update(data);
    hasher.finalize()
}

fn append_png_chunk(out: &mut Vec<u8>, chunk_type: &[u8; 4], data: &[u8]) {
    out.extend_from_slice(&(data.len() as u32).to_be_bytes());
    out.extend_from_slice(chunk_type);
    out.extend_from_slice(data);
    out.extend_from_slice(&png_chunk_crc(chunk_type, data).to_be_bytes());
}

fn paeth_predictor(a: u8, b: u8, c: u8) -> u8 {
    let a = a as i32;
    let b = b as i32;
    let c = c as i32;
    let p = a + b - c;
    let pa = (p - a).abs();
    let pb = (p - b).abs();
    let pc = (p - c).abs();
    if pa <= pb && pa <= pc {
        a as u8
    } else if pb <= pc {
        b as u8
    } else {
        c as u8
    }
}

/// Read `(width, height)` from a standard or Apple CgBI PNG header.
pub fn png_dimensions(bytes: &[u8]) -> Option<(u32, u32)> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_SIG) {
        return None;
    }
    let mut off = 8usize;
    while off + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[off..off + 4].try_into().ok()?) as usize;
        let ctype = &bytes[off + 4..off + 8];
        let data_start = off + 8;
        let data_end = data_start.checked_add(len)?;
        let next = data_end.checked_add(4)?;
        if next > bytes.len() {
            return None;
        }
        if ctype == b"IHDR" && len >= 8 {
            let w = u32::from_be_bytes(bytes[data_start..data_start + 4].try_into().ok()?);
            let h = u32::from_be_bytes(bytes[data_start + 4..data_start + 8].try_into().ok()?);
            return Some((w, h));
        }
        off = next;
    }
    None
}

/// Convert an Apple CgBI PNG (raw DEFLATE IDAT, premultiplied BGRA) into a
/// standard PNG in pure Rust so HarmonyOS/libpng/browsers can decode it on any
/// host OS. Non-CgBI standard PNGs are returned unchanged.
pub fn normalize_png_bytes_if_cgbi(bytes: &[u8]) -> Option<Vec<u8>> {
    if bytes.len() < 24 || !bytes.starts_with(PNG_SIG) {
        return None;
    }
    let mut is_cgbi = false;
    let mut ihdr: Option<&[u8]> = None;
    let mut idat = Vec::new();
    let mut ancillary: Vec<([u8; 4], &[u8])> = Vec::new();
    let mut off = 8usize;
    while off + 12 <= bytes.len() {
        let len = u32::from_be_bytes(bytes[off..off + 4].try_into().ok()?) as usize;
        let ctype: [u8; 4] = bytes[off + 4..off + 8].try_into().ok()?;
        let data_start = off + 8;
        let data_end = data_start.checked_add(len)?;
        let next = data_end.checked_add(4)?;
        if next > bytes.len() {
            return None;
        }
        let data = &bytes[data_start..data_end];
        match &ctype {
            b"CgBI" => is_cgbi = true,
            b"iDOT" => {}
            b"IHDR" => ihdr = Some(data),
            b"IDAT" => idat.extend_from_slice(data),
            b"IEND" => break,
            _ => ancillary.push((ctype, data)),
        }
        off = next;
    }
    if !is_cgbi {
        return Some(bytes.to_vec());
    }
    let ihdr = ihdr?;
    if ihdr.len() != 13 || idat.is_empty() {
        return None;
    }
    let width = u32::from_be_bytes(ihdr[0..4].try_into().ok()?) as usize;
    let height = u32::from_be_bytes(ihdr[4..8].try_into().ok()?) as usize;
    let bit_depth = ihdr[8];
    let color_type = ihdr[9];
    let interlace = ihdr[12];
    if width == 0 || height == 0 || bit_depth != 8 || interlace != 0 {
        return None;
    }
    let bpp = match color_type {
        6 => 4usize, // RGBA
        2 => 3usize, // RGB
        _ => return None,
    };
    let mut inflated = Vec::new();
    DeflateDecoder::new(&idat[..])
        .read_to_end(&mut inflated)
        .ok()?;
    let row_bytes = width.checked_mul(bpp)?;
    let stride = row_bytes.checked_add(1)?;
    let expected = height.checked_mul(stride)?;
    if inflated.len() < expected {
        return None;
    }

    let mut prev = vec![0u8; row_bytes];
    let mut curr = vec![0u8; row_bytes];
    let mut rebuilt = Vec::with_capacity(expected);
    for y in 0..height {
        let row = &inflated[y * stride..(y + 1) * stride];
        let filter = row[0];
        let src = &row[1..];
        match filter {
            0 => curr.copy_from_slice(src),
            1 => {
                for x in 0..row_bytes {
                    let left = if x >= bpp { curr[x - bpp] } else { 0 };
                    curr[x] = src[x].wrapping_add(left);
                }
            }
            2 => {
                for x in 0..row_bytes {
                    curr[x] = src[x].wrapping_add(prev[x]);
                }
            }
            3 => {
                for x in 0..row_bytes {
                    let left = if x >= bpp { curr[x - bpp] as u16 } else { 0 };
                    let up = prev[x] as u16;
                    curr[x] = src[x].wrapping_add(((left + up) / 2) as u8);
                }
            }
            4 => {
                for x in 0..row_bytes {
                    let a = if x >= bpp { curr[x - bpp] } else { 0 };
                    let b = prev[x];
                    let c = if x >= bpp { prev[x - bpp] } else { 0 };
                    curr[x] = src[x].wrapping_add(paeth_predictor(a, b, c));
                }
            }
            _ => return None,
        }
        // Keep unfiltered BGRA premultiplied row as `prev` for the next scanline.
        prev.copy_from_slice(&curr);
        rebuilt.push(0); // Filter None
        if bpp == 4 {
            for px in curr.as_chunks::<4>().0 {
                let (b, g, r, a) = (px[0], px[1], px[2], px[3]);
                if a == 0 {
                    rebuilt.extend_from_slice(&[0, 0, 0, 0]);
                } else if a == 255 {
                    rebuilt.extend_from_slice(&[r, g, b, 255]);
                } else {
                    let a32 = a as u32;
                    let r_out = ((r as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    let g_out = ((g as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    let b_out = ((b as u32 * 255 + a32 / 2) / a32).min(255) as u8;
                    rebuilt.extend_from_slice(&[r_out, g_out, b_out, a]);
                }
            }
        } else {
            for px in curr.as_chunks::<3>().0 {
                rebuilt.extend_from_slice(&[px[2], px[1], px[0]]);
            }
        }
    }

    let mut encoder = ZlibEncoder::new(Vec::new(), Compression::default());
    encoder.write_all(&rebuilt).ok()?;
    let zlib_idat = encoder.finish().ok()?;

    let mut out = Vec::with_capacity(bytes.len() + 64);
    out.extend_from_slice(PNG_SIG);
    append_png_chunk(&mut out, b"IHDR", ihdr);
    for (ctype, data) in ancillary {
        append_png_chunk(&mut out, &ctype, data);
    }
    append_png_chunk(&mut out, b"IDAT", &zlib_idat);
    append_png_chunk(&mut out, b"IEND", &[]);
    Some(out)
}

pub fn normalize_png_if_cgbi(path: &Path) {
    let Ok(raw) = std::fs::read(path) else {
        return;
    };
    if raw.len() < 16 || !raw.starts_with(PNG_SIG) || &raw[12..16] != b"CgBI" {
        return;
    }
    if let Some(normalized) = normalize_png_bytes_if_cgbi(&raw) {
        let _ = std::fs::write(path, normalized);
        return;
    }
    #[cfg(target_os = "macos")]
    {
        let _ = std::process::Command::new("sips")
            .args(["-s", "format", "png"])
            .arg(path)
            .arg("--out")
            .arg(path)
            .output();
    }
}

fn push_unique(vec: &mut Vec<String>, raw: &str) {
    let trimmed = raw
        .trim()
        .strip_suffix(".png")
        .or_else(|| raw.trim().strip_suffix(".PNG"))
        .unwrap_or(raw.trim());
    if !trimmed.is_empty() && !vec.iter().any(|s| s == trimmed) {
        vec.push(trimmed.to_string());
    }
}

/// Extract primary icon prefixes from an iOS `Info.plist` dictionary.
/// Returns `(explicit_icon_files, icon_names)` where `explicit_icon_files`
/// has higher priority than `icon_names`.
pub fn collect_primary_icon_prefixes(dict: &plist::Dictionary) -> (Vec<String>, Vec<String>) {
    let mut explicit_files = Vec::new();
    let mut icon_names = Vec::new();
    for key in ["CFBundleIcons", "CFBundleIcons~ipad"] {
        if let Some(icons) = dict.get(key).and_then(|v| v.as_dictionary()) {
            if let Some(primary) = icons
                .get("CFBundlePrimaryIcon")
                .and_then(|v| v.as_dictionary())
            {
                if let Some(files) = primary.get("CFBundleIconFiles").and_then(|v| v.as_array()) {
                    for f in files {
                        if let Some(s) = f.as_string() {
                            push_unique(&mut explicit_files, s);
                        }
                    }
                }
                if let Some(name) = primary.get("CFBundleIconName").and_then(|v| v.as_string()) {
                    push_unique(&mut icon_names, name);
                }
            }
        }
    }
    if let Some(files) = dict.get("CFBundleIconFiles").and_then(|v| v.as_array()) {
        for f in files {
            if let Some(s) = f.as_string() {
                push_unique(&mut explicit_files, s);
            }
        }
    }
    if let Some(f) = dict.get("CFBundleIconFile").and_then(|v| v.as_string()) {
        push_unique(&mut explicit_files, f);
    }
    (explicit_files, icon_names)
}

fn stem_matches_prefix(stem: &str, prefix: &str, allow_dash_variant: bool) -> bool {
    if stem == prefix {
        return true;
    }
    let Some(rest) = stem.strip_prefix(prefix) else {
        return false;
    };
    let Some(first) = rest.chars().next() else {
        return true;
    };
    first.is_ascii_digit()
        || first == '@'
        || first == '~'
        || first == '_'
        || (allow_dash_variant && first == '-')
}

fn is_non_app_icon_name(lower: &str) -> bool {
    lower.contains("doc_icon")
        || lower.contains("noicon")
        || lower.contains("extensionicon")
        || lower.contains("cloud_icon")
        || lower.contains("shortcut")
        || lower.contains("launchimage")
}

fn resolution_hint_from_name(name: &str) -> u64 {
    let lower = name.to_ascii_lowercase();
    if lower.contains("1024") {
        1024 * 1024
    } else if lower.contains("60x60@3x") || lower.contains("180x180") || lower.contains("180") {
        180 * 180
    } else if lower.contains("83.5x83.5@2x") || lower.contains("167") {
        167 * 167
    } else if lower.contains("76x76@2x") || lower.contains("152") {
        152 * 152
    } else if lower.contains("60x60@2x") || lower.contains("120") || lower.contains("40x40@3x") {
        120 * 120
    } else if lower.contains("40x40@2x") || lower.contains("80") {
        80 * 80
    } else if lower.contains("29x29@3x") || lower.contains("87") {
        87 * 87
    } else if lower.contains("76x76") {
        76 * 76
    } else if lower.contains("60x60") {
        60 * 60
    } else if lower.contains("29x29@2x") || lower.contains("58") {
        58 * 58
    } else if lower.contains("40x40") {
        40 * 40
    } else if lower.contains("29x29") {
        29 * 29
    } else {
        0
    }
}

fn icon_match_tier(
    rel_name: &str,
    primary_files: &[String],
    primary_names: &[String],
    preferred: Option<&str>,
) -> Option<u8> {
    if preferred.is_some_and(|p| rel_name == p) {
        return Some(5);
    }
    let stem = rel_name
        .strip_suffix(".png")
        .or_else(|| rel_name.strip_suffix(".PNG"))?;
    let top_level = !rel_name.contains('/');
    if primary_files
        .iter()
        .any(|p| stem_matches_prefix(stem, p, true))
    {
        return Some(if top_level { 4 } else { 3 });
    }
    if top_level
        && primary_names
            .iter()
            .any(|p| stem_matches_prefix(stem, p, false))
    {
        return Some(3);
    }
    if !top_level {
        return None;
    }
    let lower = stem.to_ascii_lowercase();
    if is_non_app_icon_name(&lower) {
        return None;
    }
    if lower.starts_with("appicon") {
        return Some(2);
    }
    if lower.contains("icon") {
        return Some(1);
    }
    None
}

fn pick_best_icon_name(
    candidates: &[(String, u64)],
    primary_files: &[String],
    primary_names: &[String],
    preferred: Option<&str>,
) -> Option<String> {
    let mut best: Option<(u8, u64, u8, u64, &str)> = None;
    for (name, size) in candidates {
        let Some(tier) = icon_match_tier(name, primary_files, primary_names, preferred) else {
            continue;
        };
        let res = resolution_hint_from_name(name);
        let non_ipad = if name.to_ascii_lowercase().contains("~ipad") {
            0u8
        } else {
            1u8
        };
        let key = (tier, res, non_ipad, *size, name.as_str());
        if best.is_none_or(|b| key > b) {
            best = Some(key);
        }
    }
    best.map(|b| b.4.to_string())
}

/// Locate the best primary app icon PNG inside an unpacked `.app` directory,
/// honoring `Info.plist` (`CFBundlePrimaryIcon` / `CFBundleIconFiles`), reading
/// real PNG `IHDR` dimensions (preferring crisp square icons), and normalizing
/// Apple CgBI PNGs to standard PNG bytes.
pub fn select_best_icon_from_app_dir(
    app_dir: &Path,
    preferred: Option<&str>,
) -> Option<(String, Vec<u8>)> {
    let (primary_files, primary_names) = plist::Value::from_file(app_dir.join("Info.plist"))
        .ok()
        .and_then(|v| v.as_dictionary().map(collect_primary_icon_prefixes))
        .unwrap_or_default();

    let mut candidates: Vec<(String, std::path::PathBuf)> = Vec::new();
    if let Some(pref) = preferred {
        let p = app_dir.join(pref);
        if p.is_file() {
            candidates.push((pref.to_string(), p));
        }
    }
    for prefix in &primary_files {
        if prefix.contains('/') {
            for ext in ["", ".png", "@3x.png", "@2x.png"] {
                let rel = format!("{prefix}{ext}");
                let p = app_dir.join(&rel);
                if p.is_file() && !candidates.iter().any(|(n, _)| n == &rel) {
                    candidates.push((rel, p));
                }
            }
        }
    }
    if let Ok(rd) = std::fs::read_dir(app_dir) {
        for entry in rd.flatten() {
            let path = entry.path();
            if !path.is_file() {
                continue;
            }
            let Some(name) = path.file_name().and_then(|n| n.to_str()) else {
                continue;
            };
            if name.to_ascii_lowercase().ends_with(".png")
                && !candidates.iter().any(|(n, _)| n == name)
            {
                candidates.push((name.to_string(), path));
            }
        }
    }

    type RankedIcon = (u8, u8, u64, u8, u64, String, Vec<u8>);
    let mut ranked: Vec<RankedIcon> = Vec::new();
    for (rel_name, path) in candidates {
        let Some(tier) = icon_match_tier(&rel_name, &primary_files, &primary_names, preferred)
        else {
            continue;
        };
        let Ok(raw) = std::fs::read(&path) else {
            continue;
        };
        let Some((w, h)) = png_dimensions(&raw) else {
            continue;
        };
        if w == 0 || h == 0 {
            continue;
        }
        let is_square = if w == h { 1u8 } else { 0u8 };
        let pixels = (w as u64).saturating_mul(h as u64);
        let non_ipad = if rel_name.to_ascii_lowercase().contains("~ipad") {
            0u8
        } else {
            1u8
        };
        let size = raw.len() as u64;
        ranked.push((tier, is_square, pixels, non_ipad, size, rel_name, raw));
    }
    ranked.sort_by(|a, b| {
        (b.0, b.1, b.2, b.3, b.4).cmp(&(a.0, a.1, a.2, a.3, a.4))
    });

    for (_, _, _, _, _, rel_name, raw) in ranked {
        if let Some(norm) = normalize_png_bytes_if_cgbi(&raw) {
            if norm.starts_with(PNG_SIG) {
                return Some((rel_name, norm));
            }
        }
        // Fallback on macOS for exotic interlaced/16-bit CgBI PNGs
        #[cfg(target_os = "macos")]
        {
            let tmp = std::env::temp_dir().join(format!(
                "hm-icon-{}-{}.png",
                std::process::id(),
                rel_name.replace('/', "_")
            ));
            if std::fs::write(&tmp, &raw).is_ok() {
                normalize_png_if_cgbi(&tmp);
                let bytes = std::fs::read(&tmp).ok();
                let _ = std::fs::remove_file(&tmp);
                if let Some(b) = bytes {
                    if b.starts_with(PNG_SIG) && b.len() >= 16 && &b[12..16] != b"CgBI" {
                        return Some((rel_name, b));
                    }
                }
            }
        }
    }
    None
}

pub struct BundleExtractionResult {
    #[allow(dead_code)]
    pub total_size_bytes: u64,
    pub formatted_size: String,
    pub bundle_files: Vec<String>,
}

pub fn extract_bundle_to_dir<P: AsRef<Path>, Q: AsRef<Path>>(
    ipa_path: P,
    out_dir: Q,
) -> Result<BundleExtractionResult, String> {
    let path = ipa_path.as_ref();
    let out = out_dir.as_ref();
    if path.is_dir() {
        return copy_app_bundle_to_dir(path, out);
    }
    if crate::deb::is_deb_path(path) {
        let extracted = crate::deb::extract_deb_app(path)?;
        return copy_app_bundle_to_dir(&extracted.app_dir, out);
    }
    let file = File::open(path).map_err(|e| format!("Failed to open package: {e}"))?;
    let mut archive = ZipArchive::new(file).map_err(|e| format!("Invalid ZIP archive: {e}"))?;

    let (prefix, _, _) = find_zip_app_layout(&mut archive, Some(path))
        .ok_or_else(|| "Could not find .app bundle inside ZIP archive".to_string())?;

    std::fs::create_dir_all(out).map_err(|e| format!("Failed to create output directory: {e}"))?;

    let mut total_size_bytes = 0u64;
    let mut bundle_files = Vec::new();

    for i in 0..archive.len() {
        let mut file = archive.by_index(i).map_err(|e| format!("Zip error: {e}"))?;
        let raw_name = file.name().trim_start_matches("./").to_string();
        if raw_name.starts_with("__MACOSX/") || raw_name.contains("/__MACOSX/") {
            continue;
        }
        let Some(rel_path) = raw_name.strip_prefix(&prefix).map(|s| s.to_string()) else {
            continue;
        };
        if rel_path.is_empty() || rel_path.starts_with('/') || rel_path.contains("..") {
            continue;
        }
        let target_path = out.join(&rel_path);
        if file.is_dir() {
            std::fs::create_dir_all(&target_path)
                .map_err(|e| format!("Failed to create directory: {e}"))?;
        } else {
            if let Some(parent) = target_path.parent() {
                std::fs::create_dir_all(parent)
                    .map_err(|e| format!("Failed to create parent directory: {e}"))?;
            }
            let mut outfile = File::create(&target_path)
                .map_err(|e| format!("Failed to create file {:?}: {e}", target_path))?;
            let written = std::io::copy(&mut file, &mut outfile)
                .map_err(|e| format!("Failed to extract file: {e}"))?;
            drop(outfile);

            total_size_bytes += written;
            bundle_files.push(rel_path.clone());

            if target_path.extension().is_some_and(|ext| ext == "png") {
                normalize_png_if_cgbi(&target_path);
            }
        }
    }

    bundle_files.sort();

    let formatted_size = if total_size_bytes < 1024 * 1024 {
        format!("{} KB", total_size_bytes / 1024)
    } else {
        format!("{:.1} MB", total_size_bytes as f64 / (1024.0 * 1024.0))
    };

    Ok(BundleExtractionResult {
        total_size_bytes,
        formatted_size,
        bundle_files,
    })
}

fn copy_app_bundle_to_dir(src_app: &Path, out: &Path) -> Result<BundleExtractionResult, String> {
    std::fs::create_dir_all(out).map_err(|e| format!("Failed to create output directory: {e}"))?;
    let mut total_size_bytes = 0u64;
    let mut bundle_files = Vec::new();
    fn walk(
        base: &Path,
        dir: &Path,
        out: &Path,
        total: &mut u64,
        files: &mut Vec<String>,
    ) -> Result<(), String> {
        for entry in std::fs::read_dir(dir).map_err(|e| format!("Failed to read dir: {e}"))? {
            let entry = entry.map_err(|e| e.to_string())?;
            let path = entry.path();
            let rel = path.strip_prefix(base).map_err(|e| e.to_string())?;
            let rel_str = rel.to_string_lossy().replace('\\', "/");
            if path.is_dir() {
                std::fs::create_dir_all(out.join(rel))
                    .map_err(|e| format!("Failed to create directory: {e}"))?;
                walk(base, &path, out, total, files)?;
            } else if path.is_file() {
                let target_path = out.join(rel);
                if let Some(parent) = target_path.parent() {
                    std::fs::create_dir_all(parent)
                        .map_err(|e| format!("Failed to create parent directory: {e}"))?;
                }
                let written = std::fs::copy(&path, &target_path)
                    .map_err(|e| format!("Failed to copy {:?}: {e}", path))?;
                *total += written;
                files.push(rel_str);
                if target_path.extension().is_some_and(|ext| ext == "png") {
                    normalize_png_if_cgbi(&target_path);
                }
            }
        }
        Ok(())
    }
    walk(src_app, src_app, out, &mut total_size_bytes, &mut bundle_files)?;
    bundle_files.sort();
    let formatted_size = if total_size_bytes < 1024 * 1024 {
        format!("{} KB", total_size_bytes / 1024)
    } else {
        format!("{:.1} MB", total_size_bytes as f64 / (1024.0 * 1024.0))
    };
    Ok(BundleExtractionResult {
        total_size_bytes,
        formatted_size,
        bundle_files,
    })
}

#[cfg(test)]
mod tests {
    use super::*;
    use flate2::{read::ZlibDecoder, write::DeflateEncoder};

    fn make_standard_png(width: u32, height: u32, rgba: &[u8]) -> Vec<u8> {
        let mut raw = Vec::new();
        for y in 0..height as usize {
            raw.push(0);
            let start = y * width as usize * 4;
            raw.extend_from_slice(&rgba[start..start + width as usize * 4]);
        }
        let mut enc = ZlibEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw).unwrap();
        let idat = enc.finish().unwrap();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = Vec::new();
        out.extend_from_slice(PNG_SIG);
        append_png_chunk(&mut out, b"IHDR", &ihdr);
        append_png_chunk(&mut out, b"IDAT", &idat);
        append_png_chunk(&mut out, b"IEND", &[]);
        out
    }

    fn make_cgbi_png(width: u32, height: u32, premul_bgra: &[u8]) -> Vec<u8> {
        // Use filter type 1 (Sub) on row 0 and filter type 2 (Up) on row 1+ to exercise unfiltering.
        let row_bytes = width as usize * 4;
        let mut raw = Vec::new();
        for y in 0..height as usize {
            let row = &premul_bgra[y * row_bytes..(y + 1) * row_bytes];
            if y == 0 {
                raw.push(1); // Sub
                for x in 0..row_bytes {
                    let left = if x >= 4 { row[x - 4] } else { 0 };
                    raw.push(row[x].wrapping_sub(left));
                }
            } else {
                let prev = &premul_bgra[(y - 1) * row_bytes..y * row_bytes];
                raw.push(2); // Up
                for x in 0..row_bytes {
                    raw.push(row[x].wrapping_sub(prev[x]));
                }
            }
        }
        let mut enc = DeflateEncoder::new(Vec::new(), Compression::default());
        enc.write_all(&raw).unwrap();
        let idat = enc.finish().unwrap();
        let mut ihdr = Vec::new();
        ihdr.extend_from_slice(&width.to_be_bytes());
        ihdr.extend_from_slice(&height.to_be_bytes());
        ihdr.extend_from_slice(&[8, 6, 0, 0, 0]);
        let mut out = Vec::new();
        out.extend_from_slice(PNG_SIG);
        append_png_chunk(&mut out, b"CgBI", &[0x50, 0x00, 0x20, 0x02]);
        append_png_chunk(&mut out, b"IHDR", &ihdr);
        append_png_chunk(&mut out, b"IDAT", &idat);
        append_png_chunk(&mut out, b"IEND", &[]);
        out
    }

    #[test]
    fn normalizes_cgbi_png_to_standard_rgba() {
        // 2x2 image:
        // (0,0): R=200, G=100, B=50, A=255 -> premul BGRA = [50, 100, 200, 255]
        // (1,0): R=200, G=100, B=50, A=128 -> premul BGRA = [25, 50, 100, 128]
        // (0,1): R=0,   G=0,   B=0,  A=0   -> premul BGRA = [0, 0, 0, 0]
        // (1,1): R=10,  G=20,  B=240,A=255 -> premul BGRA = [240, 20, 10, 255]
        let premul_bgra = [
            50, 100, 200, 255, 25, 50, 100, 128, 0, 0, 0, 0, 240, 20, 10, 255,
        ];
        let cgbi = make_cgbi_png(2, 2, &premul_bgra);
        assert_eq!(&cgbi[12..16], b"CgBI");
        assert_eq!(png_dimensions(&cgbi), Some((2, 2)));

        let std_png = normalize_png_bytes_if_cgbi(&cgbi).expect("cgbi normalized");
        assert_eq!(&std_png[0..8], PNG_SIG);
        assert_eq!(&std_png[12..16], b"IHDR");
        assert_eq!(png_dimensions(&std_png), Some((2, 2)));

        // Extract zlib IDAT and verify straight RGBA pixels
        let mut off = 8;
        let mut idat = Vec::new();
        while off + 12 <= std_png.len() {
            let len = u32::from_be_bytes(std_png[off..off + 4].try_into().unwrap()) as usize;
            let ctype = &std_png[off + 4..off + 8];
            let data = &std_png[off + 8..off + 8 + len];
            assert_ne!(ctype, b"CgBI");
            if ctype == b"IDAT" {
                idat.extend_from_slice(data);
            }
            off += 12 + len;
        }
        let mut decoded = Vec::new();
        ZlibDecoder::new(&idat[..]).read_to_end(&mut decoded).unwrap();
        // Row 0: filter=0, px(0,0)=[200,100,50,255], px(1,0)=[199,100,50,128]
        assert_eq!(&decoded[0..5], &[0, 200, 100, 50, 255]);
        assert!((decoded[5] as i32 - 200).abs() <= 1);
        assert!((decoded[6] as i32 - 100).abs() <= 1);
        assert!((decoded[7] as i32 - 50).abs() <= 1);
        assert_eq!(decoded[8], 128);
        // Row 1: filter=0, px(0,1)=[0,0,0,0], px(1,1)=[10,20,240,255]
        assert_eq!(&decoded[9..18], &[0, 0, 0, 0, 0, 10, 20, 240, 255]);
    }

    #[test]
    fn selects_primary_app_icon_ignoring_larger_doc_or_alternate_icons() {
        let dir = std::env::temp_dir().join(format!("hm-icon-select-test-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let plist = r#"<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleIcons</key><dict>
    <key>CFBundlePrimaryIcon</key><dict>
      <key>CFBundleIconFiles</key><array>
        <string>AppIcon40x40</string>
        <string>AppIcon60x60</string>
      </array>
      <key>CFBundleIconName</key><string>AppIcon</string>
    </dict>
  </dict>
</dict></plist>"#;
        std::fs::write(dir.join("Info.plist"), plist).unwrap();
        // Write a huge non-app document icon and an alternate icon, plus CgBI primary icons
        std::fs::write(dir.join("doc_iconfz_320.png"), make_standard_png(64, 64, &vec![255; 64 * 64 * 4])).unwrap();
        std::fs::write(dir.join("ExtensionIcon60x60@3x.png"), make_standard_png(32, 32, &vec![128; 32 * 32 * 4])).unwrap();
        std::fs::write(dir.join("AppIcon60x60@2x.png"), make_cgbi_png(16, 16, &vec![200; 16 * 16 * 4])).unwrap();
        std::fs::write(dir.join("AppIcon60x60@3x.png"), make_cgbi_png(24, 24, &vec![200; 24 * 24 * 4])).unwrap();

        let (selected, bytes) = select_best_icon_from_app_dir(&dir, None).expect("selected icon");
        assert_eq!(selected, "AppIcon60x60@3x.png");
        assert_eq!(&bytes[12..16], b"IHDR");
        assert_eq!(png_dimensions(&bytes), Some((24, 24)));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn unpacks_tipa_and_zipped_app_bundles() {
        use zip::write::FileOptions;
        use zip::{CompressionMethod, ZipWriter};

        let dir = std::env::temp_dir().join(format!("hm-unpack-formats-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let plist = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><dict>
  <key>CFBundleIdentifier</key><string>com.example.zipapp</string>
  <key>CFBundleDisplayName</key><string>ZipApp</string>
  <key>CFBundleExecutable</key><string>ZipApp</string>
  <key>CFBundleShortVersionString</key><string>2.1</string>
</dict></plist>"#;

        let write_zip = |out_path: &Path, entries: &[(&str, &[u8])]| {
            let f = File::create(out_path).unwrap();
            let mut zw = ZipWriter::new(f);
            let opts = FileOptions::default().compression_method(CompressionMethod::Stored);
            for (name, data) in entries {
                zw.start_file(*name, opts).unwrap();
                zw.write_all(data).unwrap();
            }
            zw.finish().unwrap();
        };

        // 1. .tipa (Payload/*.app)
        let tipa = dir.join("Demo.tipa");
        write_zip(
            &tipa,
            &[
                ("Payload/ZipApp.app/Info.plist", plist),
                ("Payload/ZipApp.app/ZipApp", b"\xcf\xfa\xed\xfe"),
            ],
        );
        let ex_tipa = unpack_ipa(&tipa).unwrap();
        assert_eq!(ex_tipa.bundle_id, "com.example.zipapp");
        assert_eq!(ex_tipa.app_dir_name, "ZipApp.app");

        // 2. Zipped .app (<Name>.app/Info.plist without Payload/)
        let zipped_app = dir.join("ZipApp.app");
        write_zip(
            &zipped_app,
            &[
                ("ZipApp.app/Info.plist", plist),
                ("ZipApp.app/ZipApp", b"\xcf\xfa\xed\xfe"),
            ],
        );
        let ex_zapp = unpack_ipa(&zipped_app).unwrap();
        assert_eq!(ex_zapp.bundle_id, "com.example.zipapp");
        assert_eq!(ex_zapp.app_dir_name, "ZipApp.app");
        let extracted_dir = dir.join("out_zapp");
        let res = extract_bundle_to_dir(&zipped_app, &extracted_dir).unwrap();
        assert!(extracted_dir.join("Info.plist").is_file());
        assert!(res.bundle_files.contains(&"ZipApp".to_string()));

        // 3. Zipped .app contents at ZIP root (Info.plist at root)
        let root_zip_app = dir.join("RootBundle.app");
        write_zip(
            &root_zip_app,
            &[("Info.plist", plist), ("ZipApp", b"\xcf\xfa\xed\xfe")],
        );
        let ex_root = unpack_ipa(&root_zip_app).unwrap();
        assert_eq!(ex_root.bundle_id, "com.example.zipapp");
        assert_eq!(ex_root.app_dir_name, "RootBundle.app");

        let _ = std::fs::remove_dir_all(&dir);
    }
}

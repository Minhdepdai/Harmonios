//! Live `ios-root` app extraction & Harmonios IPC bridge client for `ohos-installer`.
//!
//! Apps are never maintained in a persistent JSON registry:
//! - Primary path: query `fun.oboard.harmonios`'s loopback IPC bridge (`127.0.0.1:48491`),
//!   which scans `<ios_root>/private/var/containers/Bundle/Application` (user apps) and
//!   `<ios_root>/Applications` (system apps) live.
//! - Fallback path (when Harmonios is not running): parse `Info.plist` entries extracted
//!   directly from `fun.oboard.harmonios`'s `ios-root` over `hdc shell -b`.

use crate::engine::InstalledGuestItem;
use harmonios_converter::toolkit::hap_repack::make_ability_name;
use serde::Deserialize;
use std::fs;
use std::io::{Read, Write};
use std::net::{SocketAddr, TcpStream};
use std::path::Path;
use std::time::Duration;

pub const IOS_APP_BRIDGE_PORT: u16 = 48491;
pub const HM_HOST_LINK_MAGIC: &[u8] = b"\x7fHMHOSTLINK\n";

/// Compute the exact same deterministic RFC 4122 v5-style uppercase UUID as
/// `runtime/src/darwin/vpm_seed.rs` so `ohos-installer` and the VPM simulator
/// always map a user app's `bundle_id` to the exact same Bundle/Data container UUID.
pub fn deterministic_bundle_uuid(bundle_id: &str) -> String {
    fn fnv1a_64(seed: u64, data: &[u8]) -> u64 {
        let mut h = seed;
        for &b in data {
            h ^= u64::from(b);
            h = h.wrapping_mul(0x0000_0100_0000_01b3);
        }
        h
    }
    let hi = fnv1a_64(0xcbf2_9ce4_8422_2325, bundle_id.as_bytes());
    let mut lo_input = Vec::with_capacity(bundle_id.len() + 18);
    lo_input.extend_from_slice(b"harmonios.mcm.v1:");
    lo_input.extend_from_slice(bundle_id.as_bytes());
    let lo = fnv1a_64(0x8422_2325_cbf2_9ce4, &lo_input);

    let mut bytes = [0u8; 16];
    bytes[0..8].copy_from_slice(&hi.to_be_bytes());
    bytes[8..16].copy_from_slice(&lo.to_be_bytes());
    bytes[6] = (bytes[6] & 0x0f) | 0x50;
    bytes[8] = (bytes[8] & 0x3f) | 0x80;

    format!(
        "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
        bytes[0], bytes[1], bytes[2], bytes[3],
        bytes[4], bytes[5],
        bytes[6], bytes[7],
        bytes[8], bytes[9],
        bytes[10], bytes[11], bytes[12], bytes[13], bytes[14], bytes[15]
    )
}

/// Build binary `.com.apple.mobile_container_manager.metadata.plist` bytes
/// matching `runtime/src/darwin/vpm_seed.rs`.
pub fn build_mcm_metadata_plist_bytes(
    content_class: i64,
    bundle_id: &str,
    uuid: &str,
) -> Result<Vec<u8>, String> {
    let mut info = plist::Dictionary::new();
    if content_class == 2 {
        info.insert(
            "com.apple.MobileInstallation.ContentProtectionClass".into(),
            plist::Value::Integer((-1i64).into()),
        );
    }

    let mut ownership = plist::Dictionary::new();
    ownership.insert("gid".into(), plist::Value::Integer(501.into()));
    ownership.insert("mode".into(), plist::Value::String("u+rwx,g+rx,o+rx".into()));
    ownership.insert("uid".into(), plist::Value::Integer(501.into()));
    ownership.insert("version".into(), plist::Value::Integer(1.into()));

    let mut user_identity = plist::Dictionary::new();
    user_identity.insert(
        "personaUniqueString".into(),
        plist::Value::String("FEEDEEEE-DDDD-CCCC-BBBB-0000000001F5".into()),
    );
    user_identity.insert("posixGID".into(), plist::Value::Integer(501.into()));
    user_identity.insert("posixUID".into(), plist::Value::Integer(501.into()));
    user_identity.insert("type".into(), plist::Value::Integer(0.into()));
    user_identity.insert("version".into(), plist::Value::String("2".into()));

    let creator = if content_class == 1 {
        "com.apple.installd"
    } else {
        "com.apple.lsd"
    };

    let mut dict = plist::Dictionary::new();
    dict.insert(
        "MCMMetadataActiveDPClass".into(),
        plist::Value::Integer((-1i64).into()),
    );
    dict.insert(
        "MCMMetadataContentClass".into(),
        plist::Value::Integer(content_class.into()),
    );
    dict.insert("MCMMetadataCreator".into(), plist::Value::String(creator.into()));
    dict.insert(
        "MCMMetadataIdentifier".into(),
        plist::Value::String(bundle_id.into()),
    );
    dict.insert("MCMMetadataInfo".into(), plist::Value::Dictionary(info));
    dict.insert(
        "MCMMetadataOwnership".into(),
        plist::Value::Dictionary(ownership),
    );
    dict.insert(
        "MCMMetadataSchemaVersion".into(),
        plist::Value::Integer(1.into()),
    );
    dict.insert("MCMMetadataUUID".into(), plist::Value::String(uuid.into()));
    dict.insert(
        "MCMMetadataUserIdentity".into(),
        plist::Value::Dictionary(user_identity),
    );
    dict.insert("MCMMetadataVersion".into(), plist::Value::Integer(9.into()));

    let mut buf = Vec::new();
    plist::Value::Dictionary(dict)
        .to_writer_binary(&mut buf)
        .map_err(|e| format!("encode MCM metadata plist: {e}"))?;
    Ok(buf)
}

pub fn sanitize_icon_filename(bundle_id: &str) -> String {
    let mut out = String::with_capacity(bundle_id.len() + 4);
    for ch in bundle_id.chars() {
        if ch.is_ascii_alphanumeric() || ch == '.' || ch == '_' || ch == '-' {
            out.push(ch);
        } else {
            out.push('_');
        }
    }
    out.push_str(".png");
    out
}

pub fn extract_guest_module_from_host_path(host_path: &str) -> Option<String> {
    let marker = "/haps/";
    let pos = host_path.find(marker)?;
    let rest = &host_path[pos + marker.len()..];
    let mod_name = rest.split('/').next()?;
    if mod_name.starts_with("guest_") && !mod_name.is_empty() {
        Some(mod_name.to_string())
    } else {
        None
    }
}

pub fn is_visible_system_app_plist(dict: &plist::Dictionary) -> bool {
    if dict
        .get("LSBackgroundOnly")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("LSApplicationLaunchProhibited")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("SBIconVisibilityDefaultVisible")
        .and_then(plist::Value::as_boolean)
        == Some(false)
    {
        return false;
    }
    if dict
        .get("SBIconVisibilitySetByAppPreference")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict
        .get("UIApplicationIsOpaqueViewService")
        .and_then(plist::Value::as_boolean)
        == Some(true)
    {
        return false;
    }
    if dict.contains_key("NSExtension") {
        return false;
    }
    if let Some(tags) = dict.get("SBAppTags").and_then(plist::Value::as_array) {
        if tags.iter().any(|v| {
            v.as_string()
                .is_some_and(|s| s.eq_ignore_ascii_case("hidden"))
        }) {
            return false;
        }
    }
    dict.contains_key("CFBundleIcons")
        || dict.contains_key("CFBundleIcons~ipad")
        || dict.contains_key("CFBundleIconFiles")
        || dict.contains_key("CFBundleIconFile")
        || dict.contains_key("CFBundleIconName")
}

pub fn parse_plist_app(
    plist_bytes: &[u8],
    app_dir_name: &str,
    guest_app_path: String,
    category: &str,
    container_uuid: String,
    module_name: String,
) -> Option<InstalledGuestItem> {
    let plist::Value::Dictionary(dict) = plist::from_bytes(plist_bytes).ok()? else {
        return None;
    };
    let bundle_id = dict
        .get("CFBundleIdentifier")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let executable = dict
        .get("CFBundleExecutable")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())?;
    let _ = executable;

    if category == "system" && !is_visible_system_app_plist(&dict) {
        return None;
    }

    let stem = app_dir_name.trim_end_matches(".app");
    let name = dict
        .get("CFBundleDisplayName")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dict.get("CFBundleName")
                .and_then(plist::Value::as_string)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or(if stem.is_empty() { &bundle_id } else { stem })
        .to_string();

    let version = dict
        .get("CFBundleShortVersionString")
        .and_then(plist::Value::as_string)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .or_else(|| {
            dict.get("CFBundleVersion")
                .and_then(plist::Value::as_string)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        })
        .unwrap_or("1.0")
        .to_string();

    let ability_name = if !module_name.is_empty() {
        make_ability_name(&bundle_id)
    } else {
        String::new()
    };

    Some(InstalledGuestItem {
        name,
        bundle_id,
        module_name,
        ability_name,
        version,
        icon_path: String::new(),
        category: category.to_string(),
        app_path: guest_app_path,
        container_uuid,
        removable: category == "user",
    })
}

/// Minimal POSIX ustar reader for extracting streamed `Info.plist` tar payloads.
pub fn iter_ustar_entries(data: &[u8]) -> Vec<(String, Vec<u8>)> {
    let mut out = Vec::new();
    let mut off = 0usize;
    while off + 512 <= data.len() {
        let hdr = &data[off..off + 512];
        if hdr.iter().all(|&b| b == 0) {
            break;
        }
        let name_end = hdr[..100].iter().position(|&b| b == 0).unwrap_or(100);
        let name = String::from_utf8_lossy(&hdr[..name_end]).into_owned();
        let prefix_end = hdr[345..500].iter().position(|&b| b == 0).unwrap_or(155);
        let prefix = String::from_utf8_lossy(&hdr[345..345 + prefix_end]).into_owned();
        let full_name = if prefix.is_empty() {
            name
        } else {
            format!("{prefix}/{name}")
        };
        let size_str = String::from_utf8_lossy(&hdr[124..136]);
        let size_clean = size_str.trim_matches(|c: char| c == '\0' || c.is_ascii_whitespace());
        let size = usize::from_str_radix(size_clean, 8).unwrap_or(0);
        let typeflag = hdr[156];
        off += 512;
        if off + size > data.len() {
            break;
        }
        if (typeflag == 0 || typeflag == b'0') && size > 0 {
            out.push((full_name, data[off..off + size].to_vec()));
        }
        let padded = (size + 511) & !511;
        off = off.saturating_add(padded);
    }
    out
}

pub fn is_valid_standard_png(bytes: &[u8]) -> bool {
    bytes.len() >= 24 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" && &bytes[12..16] != b"CgBI"
}

pub fn score_icon_filename(name: &str) -> i32 {
    let lower = name.to_ascii_lowercase();
    if !lower.ends_with(".png") {
        return -1;
    }
    if lower.contains("doc_icon")
        || lower.contains("documenticon")
        || lower.contains("noicon")
        || lower.contains("extensionicon")
        || lower.contains("launchimage")
        || lower.contains("spotlight")
        || lower.contains("starkcanvas")
        || lower.starts_with("default")
    {
        return -1;
    }
    let is_home_size = lower.contains("60x60")
        || lower.contains("76x76")
        || lower.contains("83.5x83.5")
        || lower.contains("120")
        || lower.contains("180");
    let mut score = if lower.starts_with("appicon") {
        1000
    } else if lower.contains("icon") {
        400
    } else if is_home_size {
        300
    } else {
        return -1;
    };
    if lower.contains("60x60@3x") || lower.contains("180") {
        score += 500;
    } else if lower.contains("83.5x83.5@2x") || lower.contains("167") {
        score += 450;
    } else if lower.contains("76x76@2x") || lower.contains("152") {
        score += 400;
    } else if lower.contains("60x60@2x") || lower.contains("120") {
        score += 350;
    }
    if !lower.contains("~ipad") {
        score += 10;
    }
    score
}

fn percent_encode_query(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for b in s.bytes() {
        if b.is_ascii_alphanumeric() || matches!(b, b'-' | b'_' | b'.' | b'~') {
            out.push(b as char);
        } else {
            out.push_str(&format!("%{b:02X}"));
        }
    }
    out
}

fn http_get_local(path_and_query: &str, timeout_ms: u64) -> Option<(u16, Vec<u8>)> {
    let addr: SocketAddr = ([127, 0, 0, 1], IOS_APP_BRIDGE_PORT).into();
    let mut stream = TcpStream::connect_timeout(&addr, Duration::from_millis(timeout_ms)).ok()?;
    let _ = stream.set_read_timeout(Some(Duration::from_secs(5)));
    let _ = stream.set_write_timeout(Some(Duration::from_secs(2)));
    let req = format!(
        "GET {path_and_query} HTTP/1.1\r\nHost: 127.0.0.1\r\nConnection: close\r\n\r\n"
    );
    stream.write_all(req.as_bytes()).ok()?;
    let mut raw = Vec::new();
    stream.read_to_end(&mut raw).ok()?;
    let sep = raw.windows(4).position(|w| w == b"\r\n\r\n")?;
    let head = std::str::from_utf8(&raw[..sep]).ok()?;
    let status_line = head.lines().next()?;
    let code = status_line.split_whitespace().nth(1)?.parse::<u16>().ok()?;
    Some((code, raw[sep + 4..].to_vec()))
}

#[derive(Deserialize)]
struct BridgeAppsResponse {
    ok: bool,
    #[serde(default)]
    apps: Vec<InstalledGuestItem>,
}

/// Query live `ios-root` apps directly from `fun.oboard.harmonios`'s loopback IPC
/// server (`127.0.0.1:48491`) and mirror PNG icons into `local_icons_dir`.
/// Returns `None` if Harmonios is not currently running/listening.
pub fn query_harmonios_bridge_apps(local_icons_dir: &Path) -> Option<Vec<InstalledGuestItem>> {
    let (status, body) = http_get_local("/v1/apps", 250)?;
    if status != 200 {
        return None;
    }
    let parsed: BridgeAppsResponse = serde_json::from_slice(&body).ok()?;
    if !parsed.ok {
        return None;
    }
    let _ = fs::create_dir_all(local_icons_dir);
    let mut apps = parsed.apps;
    for app in &mut apps {
        let local_icon = local_icons_dir.join(sanitize_icon_filename(&app.bundle_id));
        if let Ok(existing) = fs::read(&local_icon) {
            if is_valid_standard_png(&existing) {
                app.icon_path = local_icon.to_string_lossy().into_owned();
                continue;
            }
        }
        // Clear Harmonios's private sandbox icon path before fetching over IPC.
        let had_remote_icon = !app.icon_path.is_empty();
        app.icon_path.clear();
        if !had_remote_icon {
            continue;
        }
        let q = format!("/v1/icon?bundleId={}", percent_encode_query(&app.bundle_id));
        if let Some((200, png)) = http_get_local(&q, 500) {
            if let Some(norm) = harmonios_converter::unpacker::normalize_png_bytes_if_cgbi(&png) {
                if is_valid_standard_png(&norm) && fs::write(&local_icon, &norm).is_ok() {
                    app.icon_path = local_icon.to_string_lossy().into_owned();
                }
            }
        }
    }
    Some(apps)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn deterministic_uuid_is_rfc4122_v5_and_stable() {
        let u1 = deterministic_bundle_uuid("com.rovio.BadPiggies");
        let u2 = deterministic_bundle_uuid("com.rovio.BadPiggies");
        assert_eq!(u1, u2);
        assert_eq!(u1.len(), 36);
        assert_eq!(&u1[14..15], "5");
    }

    #[test]
    fn parses_system_and_user_plist_with_visibility_rules() {
        let mut dict = plist::Dictionary::new();
        dict.insert("CFBundleIdentifier".into(), plist::Value::String("com.apple.Preferences".into()));
        dict.insert("CFBundleDisplayName".into(), plist::Value::String("Settings".into()));
        dict.insert("CFBundleShortVersionString".into(), plist::Value::String("1.0".into()));
        dict.insert("CFBundleExecutable".into(), plist::Value::String("Preferences".into()));
        dict.insert("CFBundleIconName".into(), plist::Value::String("AppIcon".into()));
        let mut buf = Vec::new();
        plist::Value::Dictionary(dict.clone()).to_writer_binary(&mut buf).unwrap();

        let sys = parse_plist_app(
            &buf,
            "Preferences.app",
            "/Applications/Preferences.app".into(),
            "system",
            String::new(),
            String::new(),
        )
        .unwrap();
        assert_eq!(sys.name, "Settings");
        assert_eq!(sys.category, "system");
        assert!(!sys.removable);

        dict.insert(
            "SBAppTags".into(),
            plist::Value::Array(vec![plist::Value::String("hidden".into())]),
        );
        let mut hidden_buf = Vec::new();
        plist::Value::Dictionary(dict).to_writer_binary(&mut hidden_buf).unwrap();
        assert!(parse_plist_app(
            &hidden_buf,
            "AAUIViewService.app",
            "/Applications/AAUIViewService.app".into(),
            "system",
            String::new(),
            String::new(),
        )
        .is_none());
    }
}

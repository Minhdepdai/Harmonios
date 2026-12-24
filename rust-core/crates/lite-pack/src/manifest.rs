//! Standalone thin app manifest generation, HarmonyOS shortcut descriptor
//! emission, guest-data layout creation, and verification (pure `std`).

use std::fs;
use std::path::{Path, PathBuf};

use crate::ipa::{validate_bundle_id, validate_target_soname};

/// HarmonyOS host bundle name for HarmoniosLite.
pub const HOST_BUNDLE_NAME: &str = "fun.oboard.harmonios.lite";
/// HarmonyOS entry ability name for launching standalone guest apps.
pub const HOST_ABILITY_NAME: &str = "AppEntryAbility";
/// Required shared runtime HSP name.
pub const HSP_BASE_RUNTIME: &str = "base_runtime";
/// Required shared iOS dyld/framework cache HSP name.
pub const HSP_BASE_IOSCACHE: &str = "base_ioscache";
/// Manifest schema version.
pub const MANIFEST_SCHEMA_VERSION: u32 = 1;

/// Reference to a shared HarmonyOS Shared Package (HSP).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SharedHspRef {
    pub name: String,
    pub min_version: String,
}

/// Thin standalone app package manifest (`manifest.json`).
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppManifest {
    pub schema_version: u32,
    pub bundle_id: String,
    pub name: String,
    pub executable: String,
    pub soname: String,
    pub host_bundle: String,
    pub host_ability: String,
    pub guest_data_dir: String,
    pub shortcut_file: String,
    pub shared_hsps: Vec<SharedHspRef>,
}

/// Parameters for `lite-pack init-app`.
#[derive(Debug, Clone)]
pub struct InitAppOptions {
    pub bundle_id: String,
    pub name: String,
    pub executable: String,
    pub soname: String,
    pub out_dir: PathBuf,
}

/// Paths produced by `init_app`.
#[derive(Debug, Clone)]
pub struct GeneratedPackage {
    pub manifest_path: PathBuf,
    pub shortcut_path: PathBuf,
    pub guest_data_path: PathBuf,
}

/// Verification report returned by `verify_manifest`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct VerificationReport {
    pub bundle_id: String,
    pub soname: String,
    pub guest_data_path: PathBuf,
    pub shared_hsps: Vec<String>,
}

impl AppManifest {
    /// Constructs a new thin standalone manifest referencing `base_runtime` and `base_ioscache`.
    pub fn new(
        bundle_id: impl Into<String>,
        name: impl Into<String>,
        executable: impl Into<String>,
        soname: impl Into<String>,
    ) -> Self {
        let bundle_id = bundle_id.into();
        let guest_data_dir = format!("guest-data/{bundle_id}");
        Self {
            schema_version: MANIFEST_SCHEMA_VERSION,
            bundle_id,
            name: name.into(),
            executable: executable.into(),
            soname: soname.into(),
            host_bundle: HOST_BUNDLE_NAME.to_string(),
            host_ability: HOST_ABILITY_NAME.to_string(),
            guest_data_dir,
            shortcut_file: "shortcut.json".to_string(),
            shared_hsps: vec![
                SharedHspRef {
                    name: HSP_BASE_RUNTIME.to_string(),
                    min_version: "1.0.0".to_string(),
                },
                SharedHspRef {
                    name: HSP_BASE_IOSCACHE.to_string(),
                    min_version: "1.0.0".to_string(),
                },
            ],
        }
    }

    /// Serializes the manifest to pretty-printed JSON.
    pub fn to_json(&self) -> String {
        let mut hsps = String::new();
        for (idx, hsp) in self.shared_hsps.iter().enumerate() {
            if idx > 0 {
                hsps.push_str(",\n");
            }
            hsps.push_str(&format!(
                "    {{\n      \"name\": \"{}\",\n      \"minVersion\": \"{}\"\n    }}",
                json_escape(&hsp.name),
                json_escape(&hsp.min_version)
            ));
        }
        format!(
            "{{\n  \"schemaVersion\": {},\n  \"bundleId\": \"{}\",\n  \"name\": \"{}\",\n  \"executable\": \"{}\",\n  \"soname\": \"{}\",\n  \"hostBundle\": \"{}\",\n  \"hostAbility\": \"{}\",\n  \"guestDataDir\": \"{}\",\n  \"shortcutFile\": \"{}\",\n  \"sharedHsps\": [\n{}\n  ]\n}}\n",
            self.schema_version,
            json_escape(&self.bundle_id),
            json_escape(&self.name),
            json_escape(&self.executable),
            json_escape(&self.soname),
            json_escape(&self.host_bundle),
            json_escape(&self.host_ability),
            json_escape(&self.guest_data_dir),
            json_escape(&self.shortcut_file),
            hsps
        )
    }

    /// Builds the HarmonyOS desktop shortcut descriptor JSON pointing to
    /// `fun.oboard.harmonios.lite` / `AppEntryAbility`.
    pub fn to_shortcut_json(&self) -> String {
        let shortcut_id = format!(
            "hm_lite_{}",
            self.bundle_id
                .chars()
                .map(|c| if c.is_ascii_alphanumeric() { c } else { '_' })
                .collect::<String>()
        );
        format!(
            "{{\n  \"shortcuts\": [\n    {{\n      \"shortcutId\": \"{}\",\n      \"label\": \"{}\",\n      \"wants\": [\n        {{\n          \"bundleName\": \"{}\",\n          \"abilityName\": \"{}\",\n          \"parameters\": {{\n            \"guestBundleId\": \"{}\",\n            \"guestName\": \"{}\",\n            \"guestExecutable\": \"{}\",\n            \"guestSoname\": \"{}\",\n            \"guestDataDir\": \"{}\"\n          }}\n        }}\n      ]\n    }}\n  ]\n}}\n",
            json_escape(&shortcut_id),
            json_escape(&self.name),
            json_escape(&self.host_bundle),
            json_escape(&self.host_ability),
            json_escape(&self.bundle_id),
            json_escape(&self.name),
            json_escape(&self.executable),
            json_escape(&self.soname),
            json_escape(&self.guest_data_dir),
        )
    }

    /// Parses a manifest JSON string generated by `lite-pack`.
    pub fn from_json(input: &str) -> Result<Self, String> {
        let schema_version = extract_json_u32(input, "schemaVersion")
            .ok_or_else(|| "missing or invalid 'schemaVersion'".to_string())?;
        let bundle_id = extract_json_string(input, "bundleId")
            .ok_or_else(|| "missing or invalid 'bundleId'".to_string())?;
        let name = extract_json_string(input, "name")
            .ok_or_else(|| "missing or invalid 'name'".to_string())?;
        let executable = extract_json_string(input, "executable")
            .ok_or_else(|| "missing or invalid 'executable'".to_string())?;
        let soname = extract_json_string(input, "soname")
            .ok_or_else(|| "missing or invalid 'soname'".to_string())?;
        let host_bundle = extract_json_string(input, "hostBundle")
            .ok_or_else(|| "missing or invalid 'hostBundle'".to_string())?;
        let host_ability = extract_json_string(input, "hostAbility")
            .ok_or_else(|| "missing or invalid 'hostAbility'".to_string())?;
        let guest_data_dir = extract_json_string(input, "guestDataDir")
            .ok_or_else(|| "missing or invalid 'guestDataDir'".to_string())?;
        let shortcut_file = extract_json_string(input, "shortcutFile")
            .ok_or_else(|| "missing or invalid 'shortcutFile'".to_string())?;
        let shared_hsps = extract_shared_hsps(input)?;

        Ok(Self {
            schema_version,
            bundle_id,
            name,
            executable,
            soname,
            host_bundle,
            host_ability,
            guest_data_dir,
            shortcut_file,
            shared_hsps,
        })
    }
}

/// Initializes a thin standalone app package directory.
pub fn init_app(opts: &InitAppOptions) -> Result<GeneratedPackage, String> {
    validate_bundle_id(&opts.bundle_id)?;
    if opts.name.trim().is_empty() {
        return Err("name must not be empty".to_string());
    }
    if opts.executable.trim().is_empty() {
        return Err("executable must not be empty".to_string());
    }
    validate_target_soname(&opts.soname)?;

    let manifest = AppManifest::new(&opts.bundle_id, &opts.name, &opts.executable, &opts.soname);

    fs::create_dir_all(&opts.out_dir)
        .map_err(|e| format!("failed to create output dir {}: {e}", opts.out_dir.display()))?;

    // Pre-create iOS-compatible guest-data/<bundleId> sandbox layout.
    let guest_data_path = opts.out_dir.join("guest-data").join(&opts.bundle_id);
    for sub in [
        "Documents",
        "Library/Preferences",
        "Library/Caches",
        "Library/Application Support",
        "tmp",
    ] {
        let dir = guest_data_path.join(sub);
        fs::create_dir_all(&dir)
            .map_err(|e| format!("failed to create guest-data subdir {}: {e}", dir.display()))?;
    }

    let manifest_path = opts.out_dir.join("manifest.json");
    fs::write(&manifest_path, manifest.to_json())
        .map_err(|e| format!("failed to write {}: {e}", manifest_path.display()))?;

    let shortcut_path = opts.out_dir.join(&manifest.shortcut_file);
    fs::write(&shortcut_path, manifest.to_shortcut_json())
        .map_err(|e| format!("failed to write {}: {e}", shortcut_path.display()))?;

    Ok(GeneratedPackage {
        manifest_path,
        shortcut_path,
        guest_data_path,
    })
}

/// Verifies a standalone app package `manifest.json`, its guest-data layout,
/// shortcut descriptor, target `.so` name, and shared HSP compatibility.
pub fn verify_manifest(manifest_path: &Path) -> Result<VerificationReport, String> {
    let raw = fs::read_to_string(manifest_path)
        .map_err(|e| format!("failed to read {}: {e}", manifest_path.display()))?;
    let manifest = AppManifest::from_json(&raw)?;

    if manifest.schema_version != MANIFEST_SCHEMA_VERSION {
        return Err(format!(
            "unsupported schemaVersion {} (expected {MANIFEST_SCHEMA_VERSION})",
            manifest.schema_version
        ));
    }

    validate_bundle_id(&manifest.bundle_id)?;
    if manifest.name.trim().is_empty() {
        return Err("manifest 'name' must not be empty".to_string());
    }
    if manifest.executable.trim().is_empty() {
        return Err("manifest 'executable' must not be empty".to_string());
    }
    validate_target_soname(&manifest.soname)?;

    if manifest.host_bundle != HOST_BUNDLE_NAME {
        return Err(format!(
            "incompatible hostBundle '{}' (expected '{HOST_BUNDLE_NAME}')",
            manifest.host_bundle
        ));
    }
    if manifest.host_ability != HOST_ABILITY_NAME {
        return Err(format!(
            "incompatible hostAbility '{}' (expected '{HOST_ABILITY_NAME}')",
            manifest.host_ability
        ));
    }

    let expected_guest_dir = format!("guest-data/{}", manifest.bundle_id);
    if manifest.guest_data_dir != expected_guest_dir {
        return Err(format!(
            "guestDataDir '{}' must equal '{expected_guest_dir}'",
            manifest.guest_data_dir
        ));
    }

    let base_dir = manifest_path.parent().unwrap_or_else(|| Path::new("."));
    let guest_data_path = base_dir.join(&manifest.guest_data_dir);
    if !guest_data_path.is_dir() {
        return Err(format!(
            "guest-data directory does not exist: {}",
            guest_data_path.display()
        ));
    }

    let shortcut_path = base_dir.join(&manifest.shortcut_file);
    if !shortcut_path.is_file() {
        return Err(format!(
            "shortcut descriptor file does not exist: {}",
            shortcut_path.display()
        ));
    }
    let shortcut_raw = fs::read_to_string(&shortcut_path)
        .map_err(|e| format!("failed to read {}: {e}", shortcut_path.display()))?;
    if !shortcut_raw.contains(HOST_BUNDLE_NAME) || !shortcut_raw.contains(HOST_ABILITY_NAME) {
        return Err(format!(
            "shortcut descriptor {} must target {HOST_BUNDLE_NAME}/{HOST_ABILITY_NAME}",
            shortcut_path.display()
        ));
    }

    let has_runtime = manifest
        .shared_hsps
        .iter()
        .any(|h| h.name == HSP_BASE_RUNTIME && !h.min_version.is_empty());
    let has_ioscache = manifest
        .shared_hsps
        .iter()
        .any(|h| h.name == HSP_BASE_IOSCACHE && !h.min_version.is_empty());
    if !has_runtime || !has_ioscache {
        return Err(format!(
            "sharedHsps must declare both '{HSP_BASE_RUNTIME}' and '{HSP_BASE_IOSCACHE}' with non-empty minVersion"
        ));
    }

    Ok(VerificationReport {
        bundle_id: manifest.bundle_id,
        soname: manifest.soname,
        guest_data_path,
        shared_hsps: manifest.shared_hsps.into_iter().map(|h| h.name).collect(),
    })
}

fn json_escape(s: &str) -> String {
    let mut out = String::with_capacity(s.len());
    for c in s.chars() {
        match c {
            '"' => out.push_str("\\\""),
            '\\' => out.push_str("\\\\"),
            '\n' => out.push_str("\\n"),
            '\r' => out.push_str("\\r"),
            '\t' => out.push_str("\\t"),
            c => out.push(c),
        }
    }
    out
}

fn find_key_value_start<'a>(json: &'a str, key: &str) -> Option<&'a str> {
    let needle = format!("\"{key}\"");
    let mut search_from = 0;
    while let Some(pos) = json[search_from..].find(&needle) {
        let after_key = &json[search_from + pos + needle.len()..];
        let trimmed = after_key.trim_start();
        if let Some(rest) = trimmed.strip_prefix(':') {
            return Some(rest.trim_start());
        }
        search_from += pos + needle.len();
    }
    None
}

fn parse_json_string_literal(s: &str) -> Option<(String, &str)> {
    let rest = s.strip_prefix('"')?;
    let mut out = String::new();
    let mut chars = rest.char_indices();
    while let Some((idx, ch)) = chars.next() {
        match ch {
            '"' => return Some((out, &rest[idx + 1..])),
            '\\' => {
                let (_, esc) = chars.next()?;
                match esc {
                    '"' => out.push('"'),
                    '\\' => out.push('\\'),
                    'n' => out.push('\n'),
                    'r' => out.push('\r'),
                    't' => out.push('\t'),
                    other => out.push(other),
                }
            }
            other => out.push(other),
        }
    }
    None
}

fn extract_json_string(json: &str, key: &str) -> Option<String> {
    let val = find_key_value_start(json, key)?;
    parse_json_string_literal(val).map(|(s, _)| s)
}

fn extract_json_u32(json: &str, key: &str) -> Option<u32> {
    let val = find_key_value_start(json, key)?;
    let digits: String = val.chars().take_while(|c| c.is_ascii_digit()).collect();
    if digits.is_empty() {
        None
    } else {
        digits.parse::<u32>().ok()
    }
}

fn extract_shared_hsps(json: &str) -> Result<Vec<SharedHspRef>, String> {
    let val = find_key_value_start(json, "sharedHsps")
        .ok_or_else(|| "missing 'sharedHsps' array".to_string())?;
    let after_open = val
        .strip_prefix('[')
        .ok_or_else(|| "'sharedHsps' must be a JSON array".to_string())?;
    let close_idx = after_open
        .find(']')
        .ok_or_else(|| "unterminated 'sharedHsps' array".to_string())?;
    let array_body = &after_open[..close_idx];

    let mut hsps = Vec::new();
    let mut cursor = array_body;
    while let Some(obj_start) = cursor.find('{') {
        let after_brace = &cursor[obj_start + 1..];
        let obj_end = after_brace
            .find('}')
            .ok_or_else(|| "unterminated object in 'sharedHsps'".to_string())?;
        let obj_body = &after_brace[..obj_end];
        let name = extract_json_string(obj_body, "name")
            .ok_or_else(|| "sharedHsps entry missing 'name'".to_string())?;
        let min_version = extract_json_string(obj_body, "minVersion")
            .ok_or_else(|| "sharedHsps entry missing 'minVersion'".to_string())?;
        hsps.push(SharedHspRef { name, min_version });
        cursor = &after_brace[obj_end + 1..];
    }
    Ok(hsps)
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn unique_temp_dir(label: &str) -> PathBuf {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        std::env::temp_dir().join(format!("lite_pack_{label}_{nanos}"))
    }

    #[test]
    fn init_app_and_verify_roundtrip() {
        let out_dir = unique_temp_dir("roundtrip");
        let opts = InitAppOptions {
            bundle_id: "com.example.pocketcalc".to_string(),
            name: "PocketCalc".to_string(),
            executable: "PocketCalc".to_string(),
            soname: "libhm_target_pocketcalc.so".to_string(),
            out_dir: out_dir.clone(),
        };

        let generated = init_app(&opts).expect("init_app should succeed");
        assert!(generated.manifest_path.is_file());
        assert!(generated.shortcut_path.is_file());
        assert!(generated.guest_data_path.join("Documents").is_dir());
        assert!(generated.guest_data_path.join("Library/Preferences").is_dir());

        let shortcut_json = fs::read_to_string(&generated.shortcut_path).unwrap();
        assert!(shortcut_json.contains(HOST_BUNDLE_NAME));
        assert!(shortcut_json.contains(HOST_ABILITY_NAME));
        assert!(shortcut_json.contains("com.example.pocketcalc"));

        let report = verify_manifest(&generated.manifest_path).expect("verify should succeed");
        assert_eq!(report.bundle_id, "com.example.pocketcalc");
        assert_eq!(report.soname, "libhm_target_pocketcalc.so");
        assert!(report.shared_hsps.contains(&HSP_BASE_RUNTIME.to_string()));
        assert!(report.shared_hsps.contains(&HSP_BASE_IOSCACHE.to_string()));

        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn verify_rejects_bad_soname_and_missing_hsp() {
        let out_dir = unique_temp_dir("invalid");
        let opts = InitAppOptions {
            bundle_id: "com.example.badtest".to_string(),
            name: "BadTest".to_string(),
            executable: "BadTest".to_string(),
            soname: "libhm_target_badtest.so".to_string(),
            out_dir: out_dir.clone(),
        };
        let generated = init_app(&opts).unwrap();

        // Corrupt soname in manifest.json
        let bad_soname = fs::read_to_string(&generated.manifest_path)
            .unwrap()
            .replace("libhm_target_badtest.so", "libwrong.so");
        fs::write(&generated.manifest_path, bad_soname).unwrap();
        assert!(verify_manifest(&generated.manifest_path).is_err());

        // Restore soname, remove base_ioscache HSP
        let missing_hsp = AppManifest {
            shared_hsps: vec![SharedHspRef {
                name: HSP_BASE_RUNTIME.to_string(),
                min_version: "1.0.0".to_string(),
            }],
            ..AppManifest::new(
                "com.example.badtest",
                "BadTest",
                "BadTest",
                "libhm_target_badtest.so",
            )
        };
        fs::write(&generated.manifest_path, missing_hsp.to_json()).unwrap();
        assert!(verify_manifest(&generated.manifest_path).is_err());

        let _ = fs::remove_dir_all(&out_dir);
    }
}

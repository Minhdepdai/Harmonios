//! IPA and iOS bundle naming helpers (pure `std`, zero external dependencies).

use std::fs::File;
use std::io::Read;
use std::path::Path;

/// ZIP local file header magic (`PK\x03\x04`) used by `.ipa` archives.
#[allow(dead_code)]
pub const IPA_ZIP_MAGIC: [u8; 4] = [0x50, 0x4B, 0x03, 0x04];

/// Required prefix for HarmoniosLite guest target shared libraries.
pub const TARGET_SONAME_PREFIX: &str = "libhm_target_";
/// Required suffix for guest target shared libraries.
pub const TARGET_SONAME_SUFFIX: &str = ".so";

/// Basic metadata extracted or validated for a thin iOS app bundle.
#[allow(dead_code)]
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct IpaMetadata {
    pub bundle_id: String,
    pub display_name: String,
    pub executable: String,
    pub soname: String,
}

/// Validates an iOS reverse-DNS bundle identifier (e.g. `com.example.myapp`).
pub fn validate_bundle_id(bundle_id: &str) -> Result<(), String> {
    if bundle_id.is_empty() {
        return Err("bundle_id must not be empty".to_string());
    }
    if bundle_id.contains("..") || bundle_id.contains('/') || bundle_id.contains('\\') {
        return Err(format!("bundle_id contains invalid path characters: {bundle_id}"));
    }
    if !bundle_id.contains('.') {
        return Err(format!(
            "bundle_id must be a reverse-DNS identifier (e.g. com.example.app): {bundle_id}"
        ));
    }
    if !bundle_id
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || matches!(c, '.' | '-' | '_'))
    {
        return Err(format!("bundle_id contains unsupported characters: {bundle_id}"));
    }
    Ok(())
}

/// Validates that `soname` matches `libhm_target_<name>.so` with safe filename characters.
pub fn validate_target_soname(soname: &str) -> Result<(), String> {
    if !soname.starts_with(TARGET_SONAME_PREFIX) || !soname.ends_with(TARGET_SONAME_SUFFIX) {
        return Err(format!(
            "soname '{soname}' must match '{TARGET_SONAME_PREFIX}*{}'",
            TARGET_SONAME_SUFFIX
        ));
    }
    let stem = &soname[TARGET_SONAME_PREFIX.len()..soname.len() - TARGET_SONAME_SUFFIX.len()];
    if stem.is_empty() {
        return Err(format!(
            "soname '{soname}' must have a non-empty target name between '{TARGET_SONAME_PREFIX}' and '{TARGET_SONAME_SUFFIX}'"
        ));
    }
    if !stem
        .chars()
        .all(|c| c.is_ascii_alphanumeric() || c == '_' || c == '-')
    {
        return Err(format!(
            "soname '{soname}' contains invalid characters in target stem '{stem}'"
        ));
    }
    Ok(())
}

/// Derives a canonical `libhm_target_<sanitized>.so` soname from an executable name.
pub fn derive_target_soname(executable: &str) -> String {
    let sanitized: String = executable
        .chars()
        .map(|c| {
            if c.is_ascii_alphanumeric() {
                c.to_ascii_lowercase()
            } else {
                '_'
            }
        })
        .collect();
    let trimmed = sanitized.trim_matches('_');
    let stem = if trimmed.is_empty() { "app" } else { trimmed };
    format!("{TARGET_SONAME_PREFIX}{stem}{TARGET_SONAME_SUFFIX}")
}

/// Checks whether a file on disk starts with the ZIP/IPA magic header (`PK\x03\x04`).
#[allow(dead_code)]
pub fn is_ipa_archive(path: &Path) -> Result<bool, String> {
    let mut file =
        File::open(path).map_err(|e| format!("failed to open {}: {e}", path.display()))?;
    let mut magic = [0u8; 4];
    match file.read_exact(&mut magic) {
        Ok(()) => Ok(magic == IPA_ZIP_MAGIC),
        Err(e) if e.kind() == std::io::ErrorKind::UnexpectedEof => Ok(false),
        Err(e) => Err(format!("failed to read {}: {e}", path.display())),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn validates_bundle_id_and_soname() {
        assert!(validate_bundle_id("com.example.demo").is_ok());
        assert!(validate_bundle_id("invalid").is_err());
        assert!(validate_bundle_id("../escape.app").is_err());

        assert!(validate_target_soname("libhm_target_demo.so").is_ok());
        assert!(validate_target_soname("libhm_target_.so").is_err());
        assert!(validate_target_soname("libdemo.so").is_err());
        assert_eq!(derive_target_soname("My App!"), "libhm_target_my_app.so");
    }
}

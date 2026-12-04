//! Device-pipeline view of the shared arm64e PAC stripping pass.
//!
//! The transformation itself lives in `harmonios_runtime::macho::pacstrip` so the
//! AOT cache packer and the macOS emulator cannot drift apart: the same table
//! decides how a cached image and a standalone image are converted, and a
//! divergent copy produces crashes that look like guest bugs.
//!
//! This module only keeps the parts that are specific to the device pipeline: the
//! configured mode comes from the packaged cache manifest, and the report is
//! folded into that manifest.

pub use harmonios_runtime::macho::pacstrip::{
    ldra_whitelisted, may_contain_pac, rewrite_word, PacMode, PacReport, NOP, RET,
    TRANSFORM_VERSION,
};

/// The mode the packaged cache was built with. Missing manifest means the
/// pipeline default (strip), which is what `keysOff` devices need.
pub fn configured_mode() -> super::Result<PacMode> {
    let package = super::root().join("artifacts/ios27-aot/package.json");
    if !package.is_file() {
        return Ok(PacMode::Strip);
    }
    let config = super::json(&package)?;
    PacMode::parse(config["pacMode"].as_str().unwrap_or("none"))
        .ok_or_else(|| "invalid packaged PAC mode".into())
}

/// Transform only instruction sections of a standalone Mach-O, honouring the
/// per-image `LDRAA`/`LDRAB` whitelist the cache builder needs.
pub fn strip_macho_code(bytes: &mut [u8]) -> super::Result<PacReport> {
    harmonios_runtime::macho::pacstrip::strip_macho_code(bytes)
        .map_err(|error| error.into())
}

pub fn strip_macho_code_for_image(
    bytes: &mut [u8],
    image_path: &str,
) -> super::Result<PacReport> {
    harmonios_runtime::macho::pacstrip::strip_macho_code_for_image(bytes, image_path)
        .map_err(|error| error.into())
}

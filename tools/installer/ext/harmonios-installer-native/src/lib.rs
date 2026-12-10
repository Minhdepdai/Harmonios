//! Embedded Rust native backend (`nshm`) for Harmonios Installer.
//!
//! Bridges `harmonios-converter`'s zero-DevEco / zero-Xcode Phase-2 pipeline
//! directly into the `nsh` desktop app:
//! - USB & Wi-Fi HarmonyOS device discovery via bundled/detected `hdc`
//! - Full host & device environment health check (`.p7b` UDID verification,
//!   templates, runtime/ioscache/data-pack/resources status)
//! - One-click base environment setup & IPSW/Simulator dual-source extraction
//!   (pure-Rust UDIF DMG + APFS, zero `hdiutil`)
//! - Drag-and-drop `.ipa` / `.app` inspection (real CgBI-decoded icon,
//!   encryption & platform checks) and zero-`hvigorw`/zero-`clang` install
//!   (pure-Rust ELF64 generator + template HAP repacker + `hap-sign-tool`)

pub use harmonios_installer_core::{aea_decrypt, hapsigner, huawei_sign, native_sign};

mod backend;

use backend::InstallerBackend;
use nsh_core::prelude::*;

#[native_module("harmonios-installer-native")]
fn native(registry: &mut Registry) {
    registry.module::<InstallerNative>();
}

/// Embedded Rust Harmonios Installer engine.
#[module]
pub struct InstallerNative;

#[module]
impl InstallerNative {
    /// Discover connected USB and wireless HarmonyOS devices via `hdc`.
    pub fn list_devices() -> String {
        let resp = InstallerBackend::global().list_devices();
        serde_json::to_string(&resp)
            .unwrap_or_else(|_| "{\"hdcPath\":\"\",\"devices\":[]}".into())
    }

    /// Connect to a wireless HarmonyOS device (`hdc tconn <addr>`).
    pub fn connect_address(addr: String) -> String {
        let (ok, message) = InstallerBackend::global().connect_address(&addr);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Run a complete host + device environment health check.
    pub fn check_environment(target: String) -> String {
        let report = InstallerBackend::global().check_environment(&target);
        serde_json::to_string(&report).unwrap_or_else(|_| "{}".into())
    }

    /// Inspect a dropped or selected `.ipa`, `.app`, or `.ipsw` path (accepts `file://` URIs).
    pub fn inspect_package(raw_path: String) -> String {
        let resp = InstallerBackend::global().inspect_package(&raw_path);
        serde_json::to_string(&resp).unwrap_or_else(|_| "{\"ok\":false}".into())
    }

    /// Start async one-click base environment installation on `target`.
    pub fn setup_environment(target: String, options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().start_setup_environment(&target, &options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Start async zero-DevEco repack + sign + install of an `.ipa` or `.app` onto `target`.
    pub fn install_package(target: String, raw_path: String, options_json: String) -> String {
        let (ok, message) =
            InstallerBackend::global().start_install_package(&target, &raw_path, &options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// List all installed Harmonios iOS guest modules on `target`.
    pub fn list_installed_apps(target: String) -> String {
        let apps = InstallerBackend::global().list_installed_apps(&target);
        serde_json::json!({ "ok": true, "apps": apps }).to_string()
    }

    /// Launch an installed Harmonios guest app on `target`.
    pub fn launch_app(target: String, module: String, ability: String) -> String {
        let (ok, message) = InstallerBackend::global().launch_app(&target, &module, &ability);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Uninstall a single Harmonios guest module from `target` (preserving runtime & ioscache).
    pub fn uninstall_app(target: String, module: String) -> String {
        let (ok, message) = InstallerBackend::global().uninstall_app(&target, &module);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Force-stop the Harmonios host process on `target`.
    pub fn stop_host(target: String) -> String {
        let (ok, message) = InstallerBackend::global().stop_host(&target);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Start async zero-`hdiutil` IPSW/DMG resource extraction (with optional Simulator acceleration).
    pub fn extract_firmware(options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().start_extract_firmware(&options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Start async HTTP Range download of an IPSW ZIP member (SystemOS AEA / RestoreRamDisk).
    pub fn download_ipsw_member(url: String, member: String, out_path: String) -> String {
        let (ok, message) =
            InstallerBackend::global().start_download_ipsw_member(&url, &member, &out_path);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Return current signing config and `.p7b` profile inspection for optional `udid`.
    pub fn get_signing_config(udid: String) -> String {
        let resp = InstallerBackend::global().get_signing_config(&udid);
        serde_json::to_string(&resp).unwrap_or_else(|_| "{}".into())
    }

    /// Persist updated signing configuration JSON.
    pub fn save_signing_config(config_json: String) -> String {
        let (ok, message) = InstallerBackend::global().save_signing_config(&config_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Poll active/last background job progress and streaming log lines.
    pub fn get_job_status() -> String {
        InstallerBackend::global().get_job_status_json()
    }

    /// Clear buffered installer log lines.
    pub fn clear_logs() -> bool {
        InstallerBackend::global().clear_logs()
    }

    /// Open native OS file browser dialog for "app" (.ipa/.app), "firmware" (.ipsw/.dmg), or "signing" (.p12/.cer/.p7b).
    pub fn pick_files(kind: String) -> String {
        InstallerBackend::global().pick_files(&kind)
    }

    /// Open a web URL in default browser or reveal a local file in Finder / Explorer.
    pub fn open_external(target: String) -> String {
        let (ok, message) = InstallerBackend::global().open_external(&target);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Copy text (such as device UDID) to the system clipboard.
    pub fn copy_to_clipboard(text: String) -> String {
        let (ok, message) = InstallerBackend::global().copy_to_clipboard(&text);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Generate a fresh ECC P-256 `.p12` keystore and `.csr` via bundled `hap-sign-tool.jar` and auto-save credentials.
    pub fn generate_signing_key_and_csr(common_name: String) -> String {
        InstallerBackend::global().generate_signing_key_and_csr(&common_name)
    }

    /// Import one or more signing files (`.p12`/`.jks`/`.cer`/`.p7b`), auto-classify, parse `.p7b` bundleName & UDID, and persist.
    pub fn import_signing_files(paths_json: String, udid: String) -> String {
        InstallerBackend::global().import_signing_files(&paths_json, &udid)
    }

    /// Return the catalog of supported iOS firmware images (starting with iOS 27.0 24A437) and local cache status.
    pub fn get_firmware_catalog() -> String {
        InstallerBackend::global().get_firmware_catalog()
    }

    /// Dedicated Step-3 download job with live progress, size, speed, path, and cancellation.
    pub fn download_firmware(options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().start_download_firmware(&options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Cancel an in-progress firmware download (preserves `.partial` for resume).
    pub fn cancel_download() -> String {
        let (ok, message) = InstallerBackend::global().cancel_download();
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Delete a local downloaded IPSW and/or its `.ipsw.partial` resume file.
    pub fn delete_downloaded_firmware(options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().delete_downloaded_firmware(&options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Unified Step-4 job: extract dyld_shared_cache from IPSW/DMG and generate local ioscache + cache-data.pack.
    pub fn install_firmware(target: String, options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().start_install_firmware(&target, &options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Start async one-click Huawei Account OAuth + automatic `.p12`/`.cer`/`.p7b` issuance for `target`.
    pub fn start_huawei_auto_sign(target: String, force_relogin: bool) -> String {
        let (ok, message) =
            InstallerBackend::global().start_huawei_auto_sign(&target, force_relogin);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Cancel an in-progress Huawei Account OAuth login / auto-sign job.
    pub fn cancel_huawei_auto_sign() -> String {
        let (ok, message) = InstallerBackend::global().cancel_huawei_auto_sign();
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Return cached Huawei developer account login status (no tokens/secrets exposed).
    pub fn get_huawei_auth_status() -> String {
        InstallerBackend::global().get_huawei_auth_status()
    }

    /// Clear cached Huawei developer account login session.
    pub fn logout_huawei_account() -> String {
        let (ok, message) = InstallerBackend::global().logout_huawei_account();
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// List all saved & auto-discovered existing signing certificate sets (local archive + DevEco Studio).
    pub fn list_signing_profiles(target: String) -> String {
        InstallerBackend::global().list_signing_profiles(&target)
    }

    /// Switch active signing configuration to a previously saved or discovered existing certificate set.
    pub fn select_signing_profile(profile_id: String, udid: String) -> String {
        InstallerBackend::global().select_signing_profile(&profile_id, &udid)
    }

    /// Open the OS native folder picker and return JSON `{ ok, cancelled, path, error }`.
    pub fn pick_directory() -> String {
        InstallerBackend::global().pick_directory()
    }

    /// Get current data storage directory and disk usage JSON `{ dataDir, defaultDataDir, isCustom, existingBytes, existingItems }`.
    pub fn get_data_dir() -> String {
        InstallerBackend::global().get_data_dir_info()
    }

    /// Switch data storage directory (and optionally migrate existing files via background job).
    pub fn set_data_dir(options_json: String) -> String {
        let (ok, message) = InstallerBackend::global().set_data_dir(&options_json);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }
}

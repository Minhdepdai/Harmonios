//! Core Rust backend for Harmonios Installer.
//!
//! Orchestrates `hdc`, `hap-sign-tool.jar`, pure-Rust ELF64 target/cache generation,
//! zero-`hvigorw` HAP/HSP template repacking, and zero-`hdiutil` IPSW/APFS +
//! optional Xcode Simulator extraction.

use harmonios_converter::toolkit::download;
use harmonios_converter::toolkit::hap_repack::{
    discover_toolchain, inspect_ipa_or_app, inspect_p7b_profile, repack_guest_hap,
    repack_ioscache_hsp, sign_hap_or_hsp, InspectedAppPackage, ProfileInspection, SigningMaterial,
    ToolchainPaths,
};
use harmonios_converter::toolkit::ipsw_fs::{
    discover_xcode_simulators, extract_cache_from_dmg_no_hdiutil, extract_sysroot_resources,
    inspect_ipsw, IpswSummary, SimulatorRuntimeInfo, COMMON_SYSTEM_RESOURCE_FILES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::{Mutex, OnceLock};
use std::time::{SystemTime, UNIX_EPOCH};

const DEFAULT_BUNDLE: &str = "fun.oboard.hamintosh";
const DEFAULT_VERSION_CODE: u32 = 1000041;
const MAX_LOGS: usize = 600;

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceInfo {
    pub target: String,
    pub model: String,
    pub os_version: String,
    pub udid: String,
    pub connection: String, // "usb" | "wifi"
    pub host_installed: bool,
    pub host_pid: Option<u32>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceListResponse {
    pub hdc_path: String,
    pub devices: Vec<DeviceInfo>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledGuestApp {
    pub name: String,
    pub bundle_id: String,
    pub module_name: String,
    pub ability_name: String,
    pub version: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CheckItem {
    pub id: String,
    pub label: String,
    pub ok: bool,
    pub status: String, // "ok" | "warn" | "missing"
    pub detail: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentReport {
    pub target: String,
    pub bundle_name: String,
    pub device_udid: String,
    pub device_model: String,
    pub device_os: String,
    pub version_code: Option<u32>,
    pub ready_for_base_install: bool,
    pub ready_for_ipa_install: bool,
    pub host_checks: Vec<CheckItem>,
    pub device_checks: Vec<CheckItem>,
    pub toolchain: ToolchainPaths,
    pub simulators: Vec<SimulatorRuntimeInfo>,
    pub profile: Option<ProfileInspection>,
    pub installed_apps: Vec<InstalledGuestApp>,
    pub ios_cache_path: Option<String>,
    pub cache_data_pack_path: Option<String>,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SavedSigningConfig {
    pub bundle_name: String,
    pub keystore_file: String,
    pub keystore_pwd: String,
    pub key_alias: String,
    pub key_pwd: String,
    pub app_cert_file: String,
    pub profile_file: String,
    pub sign_alg: String,
    pub compatible_version: u32,
    pub password_is_deveco_encrypted: bool,
}

impl Default for SavedSigningConfig {
    fn default() -> Self {
        Self {
            bundle_name: DEFAULT_BUNDLE.into(),
            keystore_file: String::new(),
            keystore_pwd: String::new(),
            key_alias: "debugKey".into(),
            key_pwd: String::new(),
            app_cert_file: String::new(),
            profile_file: String::new(),
            sign_alg: "SHA256withECDSA".into(),
            compatible_version: 26,
            password_is_deveco_encrypted: false,
        }
    }
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobLogLine {
    pub seq: u64,
    pub ts: String,
    pub level: String,
    pub message: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    pub running: bool,
    pub kind: String,
    pub stage: String,
    pub progress: u8,
    pub succeeded: Option<bool>,
    pub error: Option<String>,
    pub result: Option<Value>,
    pub logs: Vec<JobLogLine>,
}

struct JobState {
    running: bool,
    kind: String,
    stage: String,
    progress: u8,
    succeeded: Option<bool>,
    error: Option<String>,
    result: Option<Value>,
    next_seq: u64,
    logs: VecDeque<JobLogLine>,
}

impl Default for JobState {
    fn default() -> Self {
        Self {
            running: false,
            kind: "idle".into(),
            stage: "Ready".into(),
            progress: 0,
            succeeded: None,
            error: None,
            result: None,
            next_seq: 1,
            logs: VecDeque::with_capacity(MAX_LOGS),
        }
    }
}

pub struct InstallerBackend {
    workspace_root: Option<PathBuf>,
    job: Mutex<JobState>,
    signing: Mutex<SavedSigningConfig>,
}

impl InstallerBackend {
    pub fn global() -> &'static Self {
        static INSTANCE: OnceLock<InstallerBackend> = OnceLock::new();
        INSTANCE.get_or_init(InstallerBackend::new)
    }

    fn new() -> Self {
        let workspace_root = detect_workspace_root();
        let signing = load_initial_signing_config(workspace_root.as_deref());
        Self {
            workspace_root,
            job: Mutex::new(JobState::default()),
            signing: Mutex::new(signing),
        }
    }

    fn toolchain(&self) -> ToolchainPaths {
        discover_toolchain(self.workspace_root.as_deref())
    }

    fn hdc_bin(&self) -> String {
        self.toolchain()
            .hdc
            .unwrap_or_else(|| "hdc".to_string())
    }

    fn run_hdc(&self, target: Option<&str>, args: &[&str]) -> std::result::Result<String, String> {
        let bin = self.hdc_bin();
        let mut cmd = Command::new(&bin);
        if let Some(t) = target {
            if !t.is_empty() {
                cmd.args(["-t", t]);
            }
        }
        cmd.args(args);
        let out = cmd
            .output()
            .map_err(|e| format!("failed to execute hdc ({bin}): {e}"))?;
        let combined = format!(
            "{}{}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if !out.status.success() {
            return Err(combined.trim().to_string());
        }
        Ok(combined)
    }

    fn push_log(&self, level: &str, message: impl Into<String>) {
        let mut st = self.job.lock().unwrap();
        let seq = st.next_seq;
        st.next_seq += 1;
        if st.logs.len() >= MAX_LOGS {
            st.logs.pop_front();
        }
        st.logs.push_back(JobLogLine {
            seq,
            ts: now_hhmmss(),
            level: level.into(),
            message: message.into(),
        });
    }

    fn update_job(&self, stage: impl Into<String>, progress: u8) {
        let mut st = self.job.lock().unwrap();
        st.stage = stage.into();
        st.progress = progress.min(100);
    }

    fn finish_job(&self, ok: bool, stage: impl Into<String>, err: Option<String>, res: Option<Value>) {
        let mut st = self.job.lock().unwrap();
        st.running = false;
        st.stage = stage.into();
        st.progress = if ok { 100 } else { st.progress };
        st.succeeded = Some(ok);
        st.error = err;
        st.result = res;
    }

    fn try_begin_job(&self, kind: &str, initial_stage: &str) -> std::result::Result<(), String> {
        let mut st = self.job.lock().unwrap();
        if st.running {
            return Err(format!("Another job ({}) is already running", st.kind));
        }
        st.running = true;
        st.kind = kind.into();
        st.stage = initial_stage.into();
        st.progress = 2;
        st.succeeded = None;
        st.error = None;
        st.result = None;
        Ok(())
    }

    pub fn get_job_status_json(&self) -> String {
        let st = self.job.lock().unwrap();
        let status = JobStatus {
            running: st.running,
            kind: st.kind.clone(),
            stage: st.stage.clone(),
            progress: st.progress,
            succeeded: st.succeeded,
            error: st.error.clone(),
            result: st.result.clone(),
            logs: st.logs.iter().cloned().collect(),
        };
        serde_json::to_string(&status).unwrap_or_else(|_| "{}".into())
    }

    pub fn clear_logs(&self) -> bool {
        let mut st = self.job.lock().unwrap();
        st.logs.clear();
        true
    }

    pub fn list_devices(&self) -> DeviceListResponse {
        let hdc_path = self.hdc_bin();
        let raw = self.run_hdc(None, &["list", "targets"]).unwrap_or_default();
        let bundle = self.signing.lock().unwrap().bundle_name.clone();
        let mut devices = Vec::new();
        for line in raw.lines() {
            let t = line.trim();
            if t.is_empty() || t.contains("[Empty]") || t.contains("[Fail]") {
                continue;
            }
            let model = self
                .run_hdc(Some(t), &["shell", "param", "get", "const.product.model"])
                .unwrap_or_default()
                .trim()
                .to_string();
            let os_version = self
                .run_hdc(
                    Some(t),
                    &["shell", "param", "get", "const.product.software.version"],
                )
                .unwrap_or_default()
                .trim()
                .to_string();
            let udid = parse_udid(
                &self
                    .run_hdc(Some(t), &["shell", "bm", "get", "-u"])
                    .unwrap_or_default(),
            );
            let pid_raw = self
                .run_hdc(Some(t), &["shell", "pidof", &bundle])
                .unwrap_or_default();
            let host_pid = pid_raw
                .split_whitespace()
                .find_map(|s| s.parse::<u32>().ok());
            let dump = self
                .run_hdc(Some(t), &["shell", "bm", "dump", "-n", &bundle])
                .unwrap_or_default();
            let host_installed = dump.contains(&bundle) && !dump.contains("not found");
            let connection = if t.contains(':') { "wifi" } else { "usb" }.to_string();
            devices.push(DeviceInfo {
                target: t.to_string(),
                model: if model.is_empty() { "HarmonyOS Device".into() } else { model },
                os_version: if os_version.is_empty() { "HarmonyOS NEXT".into() } else { os_version },
                udid,
                connection,
                host_installed,
                host_pid,
            });
        }
        DeviceListResponse { hdc_path, devices }
    }

    pub fn connect_address(&self, addr: &str) -> (bool, String) {
        let trimmed = addr.trim();
        if trimmed.is_empty() {
            return (false, "Address is empty".into());
        }
        match self.run_hdc(None, &["tconn", trimmed]) {
            Ok(out) => {
                let ok = !out.contains("Fail") && !out.contains("fail");
                (ok, out.trim().to_string())
            }
            Err(e) => (false, e),
        }
    }

    pub fn get_signing_config(&self, udid: &str) -> Value {
        let cfg = self.signing.lock().unwrap().clone();
        let profile = if !cfg.profile_file.is_empty() && Path::new(&cfg.profile_file).is_file() {
            inspect_p7b_profile(
                Path::new(&cfg.profile_file),
                if udid.is_empty() { None } else { Some(udid) },
            )
            .ok()
        } else {
            None
        };
        json!({
            "config": cfg,
            "profile": profile,
        })
    }

    pub fn save_signing_config(&self, config_json: &str) -> (bool, String) {
        let mut parsed: SavedSigningConfig = match serde_json::from_str(config_json) {
            Ok(c) => c,
            Err(e) => return (false, format!("Invalid signing config JSON: {e}")),
        };
        parsed.password_is_deveco_encrypted = parsed.keystore_pwd.starts_with("0000001B")
            || parsed.key_pwd.starts_with("0000001B");
        if let Some(path) = signing_config_file_path() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(&parsed) {
                let _ = fs::write(&path, bytes);
            }
        }
        *self.signing.lock().unwrap() = parsed;
        (true, "Signing configuration saved".into())
    }

    pub fn check_environment(&self, target: &str) -> EnvironmentReport {
        let tc = self.toolchain();
        let sims = discover_xcode_simulators();
        let sig = self.signing.lock().unwrap().clone();
        let bundle = sig.bundle_name.clone();

        // Device queries
        let device_model = if target.is_empty() {
            String::new()
        } else {
            self.run_hdc(Some(target), &["shell", "param", "get", "const.product.model"])
                .unwrap_or_default()
                .trim()
                .to_string()
        };
        let device_os = if target.is_empty() {
            String::new()
        } else {
            self.run_hdc(
                Some(target),
                &["shell", "param", "get", "const.product.software.version"],
            )
            .unwrap_or_default()
            .trim()
            .to_string()
        };
        let device_udid = if target.is_empty() {
            String::new()
        } else {
            parse_udid(
                &self
                    .run_hdc(Some(target), &["shell", "bm", "get", "-u"])
                    .unwrap_or_default(),
            )
        };

        let profile = if !sig.profile_file.is_empty() && Path::new(&sig.profile_file).is_file() {
            inspect_p7b_profile(
                Path::new(&sig.profile_file),
                if device_udid.is_empty() {
                    None
                } else {
                    Some(&device_udid)
                },
            )
            .ok()
        } else {
            None
        };

        let ios_cache_path = self.find_ios_cache_path();
        let cache_data_pack_path = self.find_cache_data_pack_path();

        // Host checks
        let mut host_checks = Vec::new();
        host_checks.push(CheckItem {
            id: "hdc".into(),
            label: "HDC Bridge".into(),
            ok: tc.hdc.is_some(),
            status: if tc.hdc.is_some() { "ok" } else { "missing" }.into(),
            detail: tc.hdc.clone().unwrap_or_else(|| "Not found (bundle hdc in resources/toolchains/)".into()),
        });
        let signer_ok = tc.hap_sign_tool_jar.is_some() && tc.java.is_some();
        host_checks.push(CheckItem {
            id: "signer".into(),
            label: "hap-sign-tool (Zero-DevEco Signer)".into(),
            ok: signer_ok,
            status: if signer_ok { "ok" } else { "missing" }.into(),
            detail: match (&tc.hap_sign_tool_jar, &tc.java) {
                (Some(jar), Some(_)) => jar.clone(),
                _ => "Missing hap-sign-tool.jar or java runtime".into(),
            },
        });
        let sig_ready = !sig.keystore_file.is_empty()
            && !sig.app_cert_file.is_empty()
            && !sig.profile_file.is_empty()
            && !sig.password_is_deveco_encrypted
            && !sig.keystore_pwd.is_empty();
        let udid_ok = profile
            .as_ref()
            .and_then(|p| p.device_authorized)
            .unwrap_or(true);
        host_checks.push(CheckItem {
            id: "signing-material".into(),
            label: "Signing Certificate & UDID Profile".into(),
            ok: sig_ready && udid_ok,
            status: if sig_ready && udid_ok {
                "ok"
            } else if !sig.profile_file.is_empty() && sig.password_is_deveco_encrypted {
                "warn"
            } else {
                "missing"
            }
            .into(),
            detail: if !udid_ok {
                format!("Device UDID {} not authorized in .p7b profile", device_udid)
            } else if sig.password_is_deveco_encrypted {
                "Loaded paths from build-profile.json5; enter plaintext keystore/key passwords in Signing tab for standalone hap-sign-tool".into()
            } else if sig_ready {
                format!("{} ({})", sig.key_alias, sig.bundle_name)
            } else {
                "Configure .p12 / .cer / .p7b in Signing tab".into()
            },
        });
        let templates_ok = tc.launcher_template_hap.is_some()
            && tc.runtime_template_hsp.is_some()
            && tc.guest_template_hap.is_some();
        host_checks.push(CheckItem {
            id: "templates".into(),
            label: "Prebuilt HAP/HSP Templates (Zero-hvigor)".into(),
            ok: templates_ok,
            status: if templates_ok { "ok" } else { "missing" }.into(),
            detail: if templates_ok {
                "Launcher HAP + Runtime HSP + Guest Template ready".into()
            } else {
                "Place unsigned HAP/HSP templates in tools/installer/resources/templates/".into()
            },
        });
        host_checks.push(CheckItem {
            id: "ios-cache".into(),
            label: "iOS 27 dyld Shared Cache (IPSW)".into(),
            ok: ios_cache_path.is_some(),
            status: if ios_cache_path.is_some() { "ok" } else { "missing" }.into(),
            detail: ios_cache_path
                .clone()
                .unwrap_or_else(|| "Import IPSW or Range-download in Firmware tab".into()),
        });
        host_checks.push(CheckItem {
            id: "cache-data".into(),
            label: "cache-data.pack (2.17 GB Data Pack)".into(),
            ok: cache_data_pack_path.is_some(),
            status: if cache_data_pack_path.is_some() { "ok" } else { "warn" }.into(),
            detail: cache_data_pack_path
                .clone()
                .unwrap_or_else(|| "Will be generated from IPSW cache during setup".into()),
        });

        // Device checks
        let mut device_checks = Vec::new();
        let mut installed_apps = Vec::new();
        let mut version_code = None;
        let mut has_launcher = false;
        let mut has_runtime = false;
        let mut has_ioscache = false;
        let mut has_remote_data_pack = false;
        let mut has_remote_resources = false;

        if !target.is_empty() {
            let dump = self
                .run_hdc(Some(target), &["shell", "bm", "dump", "-n", &bundle])
                .unwrap_or_default();
            if let Some(parsed) = parse_bm_dump(&dump) {
                version_code = parsed.version_code;
                has_launcher = parsed.modules.iter().any(|m| m == "harmonios");
                has_runtime = parsed.modules.iter().any(|m| m == "hmruntime");
                has_ioscache = parsed.modules.iter().any(|m| m == "ioscache");
                installed_apps = parsed.guests;
            }
            has_remote_data_pack = self.remote_file_exists(
                target,
                &bundle,
                "data/storage/el2/base/files/sysroot/cache-data.pack",
            );
            has_remote_resources = self.remote_file_exists(
                target,
                &bundle,
                &format!(
                    "data/storage/el2/base/files/sysroot/{}",
                    COMMON_SYSTEM_RESOURCE_FILES[0]
                ),
            );
        }

        device_checks.push(CheckItem {
            id: "dev-launcher".into(),
            label: "Harmonios Launcher HAP".into(),
            ok: has_launcher,
            status: if has_launcher { "ok" } else { "missing" }.into(),
            detail: if has_launcher {
                format!("Installed ({bundle}, v{})", version_code.unwrap_or(0))
            } else {
                "Not installed on device".into()
            },
        });
        device_checks.push(CheckItem {
            id: "dev-runtime".into(),
            label: "hmruntime Shared Runtime HSP".into(),
            ok: has_runtime,
            status: if has_runtime { "ok" } else { "missing" }.into(),
            detail: if has_runtime {
                "Installed (Rust Darwin kernel + Metal2Vulkan)".into()
            } else {
                "Missing hmruntime HSP".into()
            },
        });
        device_checks.push(CheckItem {
            id: "dev-ioscache".into(),
            label: "ioscache Signed Frameworks HSP".into(),
            ok: has_ioscache,
            status: if has_ioscache { "ok" } else { "missing" }.into(),
            detail: if has_ioscache {
                "Installed (libhm_ioscache.so)".into()
            } else {
                "Missing ioscache HSP".into()
            },
        });
        device_checks.push(CheckItem {
            id: "dev-datapack".into(),
            label: "Device cache-data.pack".into(),
            ok: has_remote_data_pack,
            status: if has_remote_data_pack { "ok" } else { "missing" }.into(),
            detail: if has_remote_data_pack {
                "Staged in app sandbox".into()
            } else {
                "Not staged yet (pushed once during setup)".into()
            },
        });
        device_checks.push(CheckItem {
            id: "dev-resources".into(),
            label: "iOS Fonts / SFSymbols / Metallib".into(),
            ok: has_remote_resources,
            status: if has_remote_resources { "ok" } else { "missing" }.into(),
            detail: if has_remote_resources {
                "Staged in app sandbox".into()
            } else {
                "Missing system fonts / CoreEmoji / SFSymbols".into()
            },
        });

        let ready_for_base_install = !target.is_empty() && tc.hdc.is_some() && templates_ok;
        let ready_for_ipa_install = !target.is_empty()
            && has_launcher
            && has_runtime
            && has_ioscache
            && ios_cache_path.is_some()
            && tc.guest_template_hap.is_some();

        EnvironmentReport {
            target: target.into(),
            bundle_name: bundle,
            device_udid,
            device_model,
            device_os,
            version_code,
            ready_for_base_install,
            ready_for_ipa_install,
            host_checks,
            device_checks,
            toolchain: tc,
            simulators: sims,
            profile,
            installed_apps,
            ios_cache_path,
            cache_data_pack_path,
        }
    }

    pub fn inspect_package(&self, raw_path: &str) -> Value {
        let path_str = normalize_dropped_path(raw_path);
        let path = PathBuf::from(&path_str);
        if !path.exists() {
            return json!({
                "ok": false,
                "error": format!("Path not found: {path_str}")
            });
        }
        let ext = path
            .extension()
            .and_then(|e| e.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "ipsw" {
            match inspect_ipsw(&path) {
                Ok(summary) => json!({ "ok": true, "kind": "ipsw", "ipsw": summary }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        } else {
            match inspect_ipa_or_app(&path) {
                Ok(pkg) => json!({ "ok": true, "kind": "app", "package": pkg }),
                Err(e) => json!({ "ok": false, "error": e }),
            }
        }
    }

    pub fn list_installed_apps(&self, target: &str) -> Vec<InstalledGuestApp> {
        let bundle = self.signing.lock().unwrap().bundle_name.clone();
        let dump = self
            .run_hdc(Some(target), &["shell", "bm", "dump", "-n", &bundle])
            .unwrap_or_default();
        parse_bm_dump(&dump).map(|p| p.guests).unwrap_or_default()
    }

    pub fn launch_app(&self, target: &str, module: &str, ability: &str) -> (bool, String) {
        let bundle = self.signing.lock().unwrap().bundle_name.clone();
        match self.run_hdc(
            Some(target),
            &["shell", "aa", "start", "-b", &bundle, "-m", module, "-a", ability],
        ) {
            Ok(out) => (true, out.trim().to_string()),
            Err(e) => (false, e),
        }
    }

    pub fn uninstall_app(&self, target: &str, module: &str) -> (bool, String) {
        let bundle = self.signing.lock().unwrap().bundle_name.clone();
        if !module.starts_with("guest_") {
            return (
                false,
                "Refusing to uninstall non-guest module (protects harmonios/hmruntime/ioscache)"
                    .into(),
            );
        }
        match self.run_hdc(
            Some(target),
            &["shell", "bm", "uninstall", "-n", &bundle, "-m", module],
        ) {
            Ok(out) => (true, out.trim().to_string()),
            Err(e) => (false, e),
        }
    }

    pub fn stop_host(&self, target: &str) -> (bool, String) {
        let bundle = self.signing.lock().unwrap().bundle_name.clone();
        match self.run_hdc(Some(target), &["shell", "aa", "force-stop", &bundle]) {
            Ok(out) => (true, out.trim().to_string()),
            Err(e) => (false, e),
        }
    }

    pub fn start_setup_environment(&self, target: &str, options_json: &str) -> (bool, String) {
        if target.is_empty() {
            return (false, "No device selected".into());
        }
        if let Err(e) = self.try_begin_job("setup", "Checking host toolchain & templates") {
            return (false, e);
        }
        let target = target.to_string();
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        std::thread::spawn(move || {
            let b = InstallerBackend::global();
            match b.run_setup_environment_job(&target, &opts) {
                Ok(res) => b.finish_job(true, "Base environment ready", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("Setup failed: {e}"));
                    b.finish_job(false, "Setup failed", Some(e), None);
                }
            }
        });
        (true, "Environment setup started".into())
    }

    fn run_setup_environment_job(&self, target: &str, opts: &Value) -> std::result::Result<Value, String> {
        let tc = self.toolchain();
        let sig = self.signing.lock().unwrap().clone();
        let bundle = sig.bundle_name.clone();
        let force_reinstall = opts["force"].as_bool().unwrap_or(false);

        self.push_log("info", format!("Starting base environment setup on {target}"));
        let report = self.check_environment(target);

        // 1. Install launcher + hmruntime + ioscache if missing or forced
        let need_base_pkgs = force_reinstall
            || report
                .device_checks
                .iter()
                .take(3)
                .any(|c| !c.ok);

        if need_base_pkgs {
            self.update_job("Preparing base HAP/HSP packages", 15);
            let mut to_install: Vec<PathBuf> = Vec::new();
            let ws = self.workspace_root.as_deref();

            // Prefer pre-signed outputs if signing matches, otherwise sign unsigned templates with hap-sign-tool
            let launcher = self.resolve_signed_or_sign_package(
                ws.map(|r| r.join("harmonios/build/default/outputs/default/harmonios-default-signed.hap")),
                tc.launcher_template_hap.as_deref().map(Path::new),
                "harmonios-signed.hap",
                &tc,
                &sig,
            )?;
            to_install.push(launcher);

            let runtime = self.resolve_signed_or_sign_package(
                ws.map(|r| r.join("hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp")),
                tc.runtime_template_hsp.as_deref().map(Path::new),
                "hmruntime-signed.hsp",
                &tc,
                &sig,
            )?;
            to_install.push(runtime);

            if let Some(cache_pkg) = self.resolve_ioscache_hsp(&tc, &sig, opts)? {
                to_install.push(cache_pkg);
            }

            self.update_job("Installing base HAP/HSP bundle via HDC", 40);
            let mut args: Vec<String> = vec!["install".into(), "-r".into()];
            for p in &to_install {
                self.push_log("info", format!("Installing {}", p.display()));
                args.push(p.to_string_lossy().into_owned());
            }
            let arg_refs: Vec<&str> = args.iter().map(String::as_str).collect();
            let out = self.run_hdc(Some(target), &arg_refs)?;
            self.push_log("info", format!("hdc install: {}", out.trim()));
        } else {
            self.push_log("info", "Launcher, hmruntime, and ioscache already installed; reusing.");
        }

        // 2. Stage cache-data.pack if missing on device
        self.update_job("Checking device cache-data.pack", 60);
        let remote_pack = "data/storage/el2/base/files/sysroot/cache-data.pack";
        if !self.remote_file_exists(target, &bundle, remote_pack) {
            if let Some(local_pack) = self.find_cache_data_pack_path() {
                self.push_log("info", format!("Uploading {local_pack} to device..."));
                self.stage_file_to_device(target, &bundle, Path::new(&local_pack), remote_pack)?;
                let manifest = format!("{local_pack}.json");
                if Path::new(&manifest).is_file() {
                    self.stage_file_to_device(
                        target,
                        &bundle,
                        Path::new(&manifest),
                        "data/storage/el2/base/files/sysroot/cache-data.pack.json",
                    )?;
                }
            } else {
                self.push_log(
                    "warn",
                    "Local cache-data.pack not found; extract an IPSW in the Firmware tab first.",
                );
            }
        } else {
            self.push_log("info", "cache-data.pack already staged on device.");
        }

        // 3. Stage system resources (IPSW + optional Simulator fast-path)
        self.update_job("Staging iOS fonts, CoreEmoji & SFSymbols", 80);
        let prefer_sim = opts["preferSimulator"].as_bool().unwrap_or(true);
        let staged_dir = installer_work_dir().join("sysroot-stage");
        let sim_root = if prefer_sim {
            discover_xcode_simulators()
                .first()
                .map(|s| PathBuf::from(&s.path))
        } else {
            None
        };
        let ipsw_dmg = opts["ipswDmg"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        let local_fw = opts["localFirmwareDir"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);

        let target_build = self.detect_guest_build().unwrap_or_else(|| "24A437".into());
        if ipsw_dmg.is_some() || local_fw.is_some() || sim_root.is_some() {
            let ext_rep = extract_sysroot_resources(
                &target_build,
                ipsw_dmg.as_deref(),
                local_fw.as_deref(),
                sim_root.as_deref(),
                prefer_sim,
                &staged_dir,
            )?;
            self.push_log(
                "info",
                format!(
                    "Extracted {} resources (IPSW: {}, Simulator: {}, missing: {})",
                    ext_rep.from_ipsw + ext_rep.from_simulator,
                    ext_rep.from_ipsw,
                    ext_rep.from_simulator,
                    ext_rep.missing.len()
                ),
            );
            let mut uploaded = 0usize;
            for item in &ext_rep.items {
                if let Some(ref staged) = item.staged_path {
                    let p = Path::new(staged);
                    if p.is_file() {
                        let remote = format!("data/storage/el2/base/files/sysroot/{}", item.relative_path);
                        if !self.remote_file_exists(target, &bundle, &remote) {
                            self.stage_file_to_device(target, &bundle, p, &remote)?;
                            uploaded += 1;
                        }
                    } else if p.is_dir() {
                        uploaded += self.stage_dir_to_device(
                            target,
                            &bundle,
                            p,
                            &format!("data/storage/el2/base/files/sysroot/{}", item.relative_path),
                        )?;
                    }
                }
            }
            self.push_log("info", format!("Staged {uploaded} new resource files to device"));
        }

        Ok(json!({ "ok": true, "target": target }))
    }

    pub fn start_install_package(
        &self,
        target: &str,
        raw_path: &str,
        options_json: &str,
    ) -> (bool, String) {
        if target.is_empty() {
            return (false, "No device selected".into());
        }
        let path_str = normalize_dropped_path(raw_path);
        if !Path::new(&path_str).exists() {
            return (false, format!("Package not found: {path_str}"));
        }
        if let Err(e) = self.try_begin_job("install-app", "Inspecting IPA / .app package") {
            return (false, e);
        }
        let target = target.to_string();
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        std::thread::spawn(move || {
            let b = InstallerBackend::global();
            match b.run_install_package_job(&target, Path::new(&path_str), &opts) {
                Ok(res) => b.finish_job(true, "Application installed", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("Install failed: {e}"));
                    b.finish_job(false, "Install failed", Some(e), None);
                }
            }
        });
        (true, "Application installation started".into())
    }

    fn run_install_package_job(
        &self,
        target: &str,
        pkg_path: &Path,
        opts: &Value,
    ) -> std::result::Result<Value, String> {
        let tc = self.toolchain();
        let sig = self.signing.lock().unwrap().clone();
        let launch_after = opts["launch"].as_bool().unwrap_or(true);

        self.push_log("info", format!("Inspecting {}", pkg_path.display()));
        let inspected: InspectedAppPackage = inspect_ipa_or_app(pkg_path)?;
        if !inspected.installable {
            return Err(inspected.blockers.join("; "));
        }
        self.push_log(
            "info",
            format!(
                "Verified {} ({}, v{}, {}, {})",
                inspected.name,
                inspected.bundle_id,
                inspected.version,
                inspected.architecture,
                inspected.platform
            ),
        );

        let template_hap = tc
            .guest_template_hap
            .as_deref()
            .ok_or("No prebuilt guest template HAP found. Place guest-template-unsigned.hap in tools/installer/resources/templates/")?;
        let cache_path = self
            .find_ios_cache_path()
            .ok_or("No extracted iOS 27 dyld_shared_cache_arm64e found. Extract an IPSW in the Firmware tab first.")?;

        // Check device versionCode so feature HAP matches installed host
        let env = self.check_environment(target);
        let version_code = env.version_code.unwrap_or(DEFAULT_VERSION_CODE);

        // 1. Pure-Rust ELF64 generation + zero-hvigor HAP template repacking
        self.update_job("Compiling Mach-O to ELF64 & repacking guest HAP (Pure Rust)", 35);
        let out_dir = installer_work_dir().join("repacked");
        let unsigned_hap = out_dir.join(format!("{}-unsigned.hap", inspected.bundle_id));
        let signed_hap = out_dir.join(format!("{}-signed.hap", inspected.bundle_id));

        let repacked = repack_guest_hap(
            Path::new(template_hap),
            pkg_path,
            Path::new(&cache_path),
            &sig.bundle_name,
            version_code,
            &unsigned_hap,
        )?;
        self.push_log(
            "info",
            format!(
                "Pure-Rust ELF64 ({} bytes) + zero-hvigor HAP repacked: module={} ability={}",
                repacked.target_so_bytes, repacked.module_name, repacked.ability_name
            ),
        );

        // 2. Sign with hap-sign-tool.jar
        self.update_job("Signing guest HAP via hap-sign-tool", 60);
        let java = tc
            .java
            .as_deref()
            .ok_or("Java runtime not found for hap-sign-tool.jar")?;
        let jar = tc
            .hap_sign_tool_jar
            .as_deref()
            .ok_or("hap-sign-tool.jar not found")?;
        if sig.keystore_file.is_empty()
            || sig.app_cert_file.is_empty()
            || sig.profile_file.is_empty()
        {
            return Err("Signing credentials (.p12 / .cer / .p7b) are not configured. Set them in the Signing tab.".into());
        }
        if sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty() {
            return Err(
                "Standalone hap-sign-tool requires plaintext keystore/key passwords (DevEco build-profile.json5 stores encrypted 0000001B... strings). Enter your .p12 passwords in the Signing tab."
                    .into(),
            );
        }
        let material = SigningMaterial {
            keystore_file: sig.keystore_file.clone(),
            keystore_pwd: sig.keystore_pwd.clone(),
            key_alias: sig.key_alias.clone(),
            key_pwd: sig.key_pwd.clone(),
            app_cert_file: sig.app_cert_file.clone(),
            profile_file: sig.profile_file.clone(),
            sign_alg: sig.sign_alg.clone(),
            compatible_version: sig.compatible_version,
        };
        let sign_out = sign_hap_or_hsp(
            Path::new(java),
            Path::new(jar),
            &material,
            &unsigned_hap,
            &signed_hap,
        )?;
        self.push_log("info", format!("Signed guest HAP: {}", sign_out.lines().last().unwrap_or("ok")));

        // 3. Uninstall any stale module for the same Bundle ID so no duplicates accumulate
        self.update_job("Deploying guest HAP to device via HDC", 80);
        for existing in &env.installed_apps {
            if existing.bundle_id == inspected.bundle_id {
                self.push_log(
                    "info",
                    format!("Removing previous module {} for {}", existing.module_name, existing.bundle_id),
                );
                let _ = self.uninstall_app(target, &existing.module_name);
            }
        }

        let install_out = self.run_hdc(
            Some(target),
            &["install", "-r", &signed_hap.to_string_lossy()],
        )?;
        self.push_log("info", format!("hdc install: {}", install_out.trim()));
        if install_out.contains("error:") || install_out.contains("failed") {
            return Err(format!("Device rejected guest HAP: {}", install_out.trim()));
        }

        // 4. Optional launch
        if launch_after {
            self.update_job("Launching application on device", 95);
            let (ok, msg) = self.launch_app(target, &repacked.module_name, &repacked.ability_name);
            self.push_log(
                if ok { "info" } else { "warn" },
                format!("Launch {}: {msg}", repacked.app_name),
            );
        }

        Ok(json!({
            "moduleName": repacked.module_name,
            "abilityName": repacked.ability_name,
            "bundleId": repacked.bundle_id,
            "appName": repacked.app_name,
            "signedHap": signed_hap,
        }))
    }

    pub fn start_extract_firmware(&self, options_json: &str) -> (bool, String) {
        if let Err(e) = self.try_begin_job("extract-firmware", "Opening firmware image (Zero-hdiutil APFS)") {
            return (false, e);
        }
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        std::thread::spawn(move || {
            let b = InstallerBackend::global();
            match b.run_extract_firmware_job(&opts) {
                Ok(res) => b.finish_job(true, "Firmware extraction complete", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("Extraction failed: {e}"));
                    b.finish_job(false, "Extraction failed", Some(e), None);
                }
            }
        });
        (true, "Firmware extraction started".into())
    }

    fn run_extract_firmware_job(&self, opts: &Value) -> std::result::Result<Value, String> {
        let dmg_raw = opts["dmgPath"].as_str().unwrap_or("");
        let dmg_path = normalize_dropped_path(dmg_raw);
        let prefer_sim = opts["preferSimulator"].as_bool().unwrap_or(true);
        let extract_cache = opts["extractCache"].as_bool().unwrap_or(true);
        let target_build = opts["targetBuild"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(str::to_string)
            .or_else(|| self.detect_guest_build())
            .unwrap_or_else(|| "24A437".into());

        let out_dir = installer_work_dir().join("firmware-extracted");
        let dmg_opt = if !dmg_path.is_empty() && Path::new(&dmg_path).is_file() {
            Some(PathBuf::from(&dmg_path))
        } else {
            None
        };
        let sim_opt = if prefer_sim {
            discover_xcode_simulators()
                .first()
                .map(|s| PathBuf::from(&s.path))
        } else {
            None
        };

        let mut cache_files = 0usize;
        if extract_cache {
            if let Some(ref dmg) = dmg_opt {
                self.update_job("Extracting dyld_shared_cache via pure-Rust APFS", 30);
                self.push_log("info", format!("Reading APFS image {} without hdiutil", dmg.display()));
                let extracted = extract_cache_from_dmg_no_hdiutil(dmg, &out_dir)?;
                cache_files = extracted.len();
                self.push_log("info", format!("Extracted {cache_files} cache/dyld files via pure-Rust APFS"));
            }
        }

        self.update_job("Extracting iOS system resources (IPSW + Simulator dual-source)", 70);
        let res_dir = out_dir.join("sysroot");
        let rep = extract_sysroot_resources(
            &target_build,
            dmg_opt.as_deref(),
            None,
            sim_opt.as_deref(),
            prefer_sim,
            &res_dir,
        )?;
        self.push_log(
            "info",
            format!(
                "Sysroot resources ready: {} from IPSW, {} from Simulator, {} missing",
                rep.from_ipsw,
                rep.from_simulator,
                rep.missing.len()
            ),
        );
        Ok(json!({
            "cacheFiles": cache_files,
            "sysroot": rep,
        }))
    }

    pub fn start_download_ipsw_member(&self, url: &str, member: &str, out_path: &str) -> (bool, String) {
        if url.trim().is_empty() || member.trim().is_empty() {
            return (false, "IPSW URL and ZIP member name are required".into());
        }
        if let Err(e) = self.try_begin_job("download-ipsw", "Starting HTTP Range download") {
            return (false, e);
        }
        let url = url.trim().to_string();
        let member = member.trim().to_string();
        let out = if out_path.trim().is_empty() {
            installer_work_dir().join("downloads").join(&member)
        } else {
            PathBuf::from(out_path.trim())
        };
        std::thread::spawn(move || {
            let b = InstallerBackend::global();
            b.push_log("info", format!("HTTP Range downloading {member} -> {}", out.display()));
            b.update_job(format!("Downloading {member}"), 25);
            match download::download(&url, &member, &out, 8) {
                Ok(()) => {
                    b.push_log("info", format!("Downloaded & CRC32-verified: {}", out.display()));
                    b.finish_job(
                        true,
                        "Download complete",
                        None,
                        Some(json!({ "path": out })),
                    );
                }
                Err(e) => {
                    b.push_log("error", format!("Download failed: {e}"));
                    b.finish_job(false, "Download failed", Some(e), None);
                }
            }
        });
        (true, "IPSW Range download started".into())
    }

    fn resolve_signed_or_sign_package(
        &self,
        presigned: Option<PathBuf>,
        unsigned_template: Option<&Path>,
        signed_name: &str,
        tc: &ToolchainPaths,
        sig: &SavedSigningConfig,
    ) -> std::result::Result<PathBuf, String> {
        if let Some(p) = presigned {
            if p.is_file() && (sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty()) {
                return Ok(p);
            }
        }
        let tmpl = unsigned_template.ok_or_else(|| format!("Missing template for {signed_name}"))?;
        if sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty() {
            return Ok(tmpl.to_path_buf());
        }
        let java = tc.java.as_deref().ok_or("Missing java for signing")?;
        let jar = tc
            .hap_sign_tool_jar
            .as_deref()
            .ok_or("Missing hap-sign-tool.jar")?;
        let out = installer_work_dir().join("signed").join(signed_name);
        let material = SigningMaterial {
            keystore_file: sig.keystore_file.clone(),
            keystore_pwd: sig.keystore_pwd.clone(),
            key_alias: sig.key_alias.clone(),
            key_pwd: sig.key_pwd.clone(),
            app_cert_file: sig.app_cert_file.clone(),
            profile_file: sig.profile_file.clone(),
            sign_alg: sig.sign_alg.clone(),
            compatible_version: sig.compatible_version,
        };
        sign_hap_or_hsp(Path::new(java), Path::new(jar), &material, tmpl, &out)?;
        Ok(out)
    }

    fn resolve_ioscache_hsp(
        &self,
        tc: &ToolchainPaths,
        sig: &SavedSigningConfig,
        opts: &Value,
    ) -> std::result::Result<Option<PathBuf>, String> {
        // If user supplied a freshly built pure-Rust libhm_ioscache.so, repack into ioscache template HSP
        if let Some(custom_so) = opts["cacheSo"].as_str().filter(|s| !s.is_empty()) {
            let tmpl = tc
                .ioscache_template_hsp
                .as_deref()
                .ok_or("Missing ioscache template HSP")?;
            let unsigned = installer_work_dir().join("repacked/ioscache-unsigned.hsp");
            repack_ioscache_hsp(
                Path::new(tmpl),
                Path::new(custom_so),
                &sig.bundle_name,
                DEFAULT_VERSION_CODE,
                &unsigned,
            )?;
            let signed = self.resolve_signed_or_sign_package(
                None,
                Some(&unsigned),
                "ioscache-signed.hsp",
                tc,
                sig,
            )?;
            return Ok(Some(signed));
        }
        if let Some(ref p) = tc.ioscache_template_hsp {
            return Ok(Some(PathBuf::from(p)));
        }
        Ok(None)
    }

    fn remote_file_exists(&self, target: &str, bundle: &str, remote: &str) -> bool {
        match self.run_hdc(Some(target), &["shell", "-b", bundle, "ls", remote]) {
            Ok(out) => !out.contains("No such file or directory") && !out.starts_with("ls:"),
            Err(_) => false,
        }
    }

    fn stage_file_to_device(
        &self,
        target: &str,
        bundle: &str,
        local: &Path,
        remote: &str,
    ) -> std::result::Result<(), String> {
        if let Some((parent, _)) = remote.rsplit_once('/') {
            let _ = self.run_hdc(Some(target), &["shell", "-b", bundle, "mkdir", "-p", parent]);
        }
        self.run_hdc(
            Some(target),
            &[
                "file",
                "send",
                "-b",
                bundle,
                "-z",
                &local.to_string_lossy(),
                remote,
            ],
        )?;
        Ok(())
    }

    fn stage_dir_to_device(
        &self,
        target: &str,
        bundle: &str,
        local_dir: &Path,
        remote_dir: &str,
    ) -> std::result::Result<usize, String> {
        let mut count = 0usize;
        let Ok(rd) = fs::read_dir(local_dir) else {
            return Ok(0);
        };
        for entry in rd.flatten() {
            let p = entry.path();
            let name = entry.file_name().to_string_lossy().into_owned();
            let remote = format!("{remote_dir}/{name}");
            if p.is_dir() {
                count += self.stage_dir_to_device(target, bundle, &p, &remote)?;
            } else if p.is_file() && !self.remote_file_exists(target, bundle, &remote) {
                self.stage_file_to_device(target, bundle, &p, &remote)?;
                count += 1;
            }
        }
        Ok(count)
    }

    fn find_ios_cache_path(&self) -> Option<String> {
        let mut cands = vec![installer_work_dir().join("firmware-extracted/cache/dyld_shared_cache_arm64e")];
        if let Some(ref ws) = self.workspace_root {
            cands.push(ws.join("artifacts/ios27-system/cache/dyld_shared_cache_arm64e"));
        }
        cands
            .into_iter()
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn find_cache_data_pack_path(&self) -> Option<String> {
        let mut cands = vec![installer_work_dir().join("cache-data.pack")];
        if let Some(ref ws) = self.workspace_root {
            cands.push(ws.join("artifacts/ios27-data/cache-data.pack"));
        }
        cands
            .into_iter()
            .find(|p| p.is_file())
            .map(|p| p.to_string_lossy().into_owned())
    }

    fn detect_guest_build(&self) -> Option<String> {
        let ws = self.workspace_root.as_ref()?;
        let p = ws.join("runtime/sysroot/SystemVersion.plist");
        harmonios_converter::toolkit::ipsw_fs::read_system_version(&p)
            .ok()
            .map(|(_, b)| b)
            .filter(|b| !b.is_empty())
    }
}

struct ParsedBmDump {
    version_code: Option<u32>,
    modules: Vec<String>,
    guests: Vec<InstalledGuestApp>,
}

fn parse_bm_dump(raw: &str) -> Option<ParsedBmDump> {
    let start = raw.find('{')?;
    let val: Value = serde_json::from_str(&raw[start..]).ok()?;
    let version_code = val["applicationInfo"]["versionCode"]
        .as_u64()
        .or_else(|| val["versionCode"].as_u64())
        .map(|v| v as u32);
    let mut modules = Vec::new();
    let mut guests = Vec::new();
    if let Some(map) = val["hapModuleInfos"].as_array() {
        for m in map {
            let mod_name = m["name"]
                .as_str()
                .or_else(|| m["moduleName"].as_str())
                .unwrap_or("")
                .to_string();
            if !mod_name.is_empty() {
                modules.push(mod_name.clone());
            }
            if let Some(metas) = m["metadata"].as_array() {
                for meta in metas {
                    if meta["name"].as_str() == Some("harmonios.guest") {
                        if let Some(v) = meta["value"].as_str() {
                            if let Ok(g) = serde_json::from_str::<Value>(v) {
                                guests.push(InstalledGuestApp {
                                    name: g["name"].as_str().unwrap_or(&mod_name).into(),
                                    bundle_id: g["bundleId"].as_str().unwrap_or("").into(),
                                    module_name: g["moduleName"].as_str().unwrap_or(&mod_name).into(),
                                    ability_name: g["abilityName"].as_str().unwrap_or("").into(),
                                    version: g["version"].as_str().unwrap_or("1.0").into(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    Some(ParsedBmDump {
        version_code,
        modules,
        guests,
    })
}

fn parse_udid(raw: &str) -> String {
    for line in raw.lines() {
        let t = line.trim();
        if t.len() >= 32 && t.chars().all(|c| c.is_ascii_hexdigit() || c == '-') {
            return t.to_string();
        }
    }
    String::new()
}

pub fn normalize_dropped_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let stripped = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    percent_decode(stripped)
}

fn percent_decode(input: &str) -> String {
    let bytes = input.as_bytes();
    let mut out = Vec::with_capacity(bytes.len());
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'%' && i + 2 < bytes.len() {
            if let Ok(hex) = std::str::from_utf8(&bytes[i + 1..i + 3]) {
                if let Ok(val) = u8::from_str_radix(hex, 16) {
                    out.push(val);
                    i += 3;
                    continue;
                }
            }
        }
        out.push(bytes[i]);
        i += 1;
    }
    String::from_utf8_lossy(&out).into_owned()
}

fn installer_work_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".harmonios-installer")
}

fn signing_config_file_path() -> Option<PathBuf> {
    Some(installer_work_dir().join("signing.json"))
}

fn detect_workspace_root() -> Option<PathBuf> {
    let mut cur = std::env::current_dir().ok()?;
    for _ in 0..6 {
        if cur.join("build-profile.json5").is_file() && cur.join("tools/converter").is_dir() {
            return Some(cur);
        }
        if !cur.pop() {
            break;
        }
    }
    let manifest_guess = Path::new(env!("CARGO_MANIFEST_DIR"))
        .join("../../../..")
        .canonicalize()
        .ok();
    manifest_guess.filter(|p| p.join("tools/converter").is_dir())
}

fn load_initial_signing_config(ws: Option<&Path>) -> SavedSigningConfig {
    if let Some(path) = signing_config_file_path() {
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(cfg) = serde_json::from_slice::<SavedSigningConfig>(&bytes) {
                return cfg;
            }
        }
    }
    let mut cfg = SavedSigningConfig::default();
    if let Some(root) = ws {
        if let Ok(text) = fs::read_to_string(root.join("build-profile.json5")) {
            let pick = |key: &str| -> Option<String> {
                let needle = format!("\"{key}\"");
                let pos = text.find(&needle)?;
                let after = &text[pos + needle.len()..];
                let colon = after.find(':')?;
                let rest = after[colon + 1..].trim_start();
                let rest = rest.strip_prefix('"')?;
                let end = rest.find('"')?;
                Some(rest[..end].to_string())
            };
            if let Some(v) = pick("certpath") {
                cfg.app_cert_file = v;
            }
            if let Some(v) = pick("profile") {
                cfg.profile_file = v;
            }
            if let Some(v) = pick("storeFile") {
                cfg.keystore_file = v;
            }
            if let Some(v) = pick("keyAlias") {
                cfg.key_alias = v;
            }
            if let Some(v) = pick("signAlg") {
                cfg.sign_alg = v;
            }
            if let Some(v) = pick("storePassword") {
                cfg.password_is_deveco_encrypted = v.starts_with("0000001B");
                if !cfg.password_is_deveco_encrypted {
                    cfg.keystore_pwd = v;
                }
            }
            if let Some(v) = pick("keyPassword") {
                if !v.starts_with("0000001B") {
                    cfg.key_pwd = v;
                }
            }
        }
    }
    cfg
}

fn now_hhmmss() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs())
        .unwrap_or(0);
    let s = secs % 60;
    let m = (secs / 60) % 60;
    let h = (secs / 3600) % 24;
    format!("{h:02}:{m:02}:{s:02}")
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn decodes_file_uris_with_spaces_and_utf8() {
        assert_eq!(
            normalize_dropped_path("file:///Users/demo/My%20Apps/%E6%B5%8B%E8%AF%95.ipa"),
            "/Users/demo/My Apps/测试.ipa"
        );
        assert_eq!(
            normalize_dropped_path("  '/tmp/Hello.app'  "),
            "/tmp/Hello.app"
        );
    }

    #[test]
    fn parses_bm_dump_guest_metadata() {
        let sample = r#"fun.oboard.hamintosh:
        {
          "versionCode": 1000041,
          "hapModuleInfos": [
            { "name": "harmonios", "metadata": [] },
            { "name": "hmruntime", "metadata": [] },
            { "name": "ioscache", "metadata": [] },
            {
              "name": "guest_packing_list_1bc4f62d",
              "metadata": [
                {
                  "name": "harmonios.guest",
                  "value": "{\"abilityName\":\"Guest_f5628232Ability\",\"bundleId\":\"org.harmonios.tasklist.swiftui\",\"moduleName\":\"guest_packing_list_1bc4f62d\",\"name\":\"Packing List\",\"version\":\"1.0\"}"
                }
              ]
            }
          ]
        }"#;
        let parsed = parse_bm_dump(sample).unwrap();
        assert_eq!(parsed.version_code, Some(1000041));
        assert_eq!(parsed.modules.len(), 4);
        assert_eq!(parsed.guests.len(), 1);
        assert_eq!(parsed.guests[0].name, "Packing List");
        assert_eq!(parsed.guests[0].ability_name, "Guest_f5628232Ability");
    }
}

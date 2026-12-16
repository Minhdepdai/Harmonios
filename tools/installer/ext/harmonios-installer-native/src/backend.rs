//! Core Rust backend for Harmonios Installer.
//!
//! Orchestrates `hdc`, `hap-sign-tool.jar`, ELF64 target/cache generation,
//! zero-`hvigorw` HAP/HSP template repacking, and zero-`hdiutil` IPSW/APFS +
//! optional Xcode Simulator extraction.

use crate::native_sign::sign_hap_native;
use crate::huawei_sign::{
    auth_status_from_cache, clear_token_cache, execute_huawei_auto_sign, HuaweiEndpoints,
};
use harmonios_converter::toolkit::download;
use harmonios_converter::toolkit::{cache_pack, data_pack};
use harmonios_converter::toolkit::hap_repack::{
    discover_toolchain, fast_file_fingerprint, inspect_ipa_or_app, inspect_p7b_profile,
    read_package_build_info, repack_base_hap_or_hsp, repack_guest_hap, repack_ioscache_hsp,
    InspectedAppPackage, ModuleBuildInfo, ProfileInspection, SigningMaterial,
    ToolchainPaths,
};
use harmonios_converter::toolkit::ipsw_fs::{
    discover_xcode_simulators, extract_cache_from_dmg_no_hdiutil, extract_ipsw_member,
    extract_sysroot_resources, inspect_ipsw, verify_ipsw_integrity, SimulatorRuntimeInfo,
    COMMON_SYSTEM_RESOURCE_FILES,
};
use serde::{Deserialize, Serialize};
use serde_json::{json, Value};
use sha2::{Digest, Sha256};
use std::collections::{HashMap, VecDeque};
use std::fs;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_BUNDLE: &str = "fun.oboard.harmonios";
const DEFAULT_VERSION_CODE: u32 = 1000041;
const MAX_LOGS: usize = 600;
/// Feature switches + build-specific instruction patches used to generate ioscache.
const CACHE_DEMAND_OVERRIDES: &str = include_str!("../../../../cache-demand-overrides.json");
/// Cache UUID the build-specific overrides (pages/ranges/instructionPatches) were made for
/// (iOS 27.0 24A437 `dyld_shared_cache_arm64e`). Other images only use the feature switches.
const CACHE_DEMAND_OVERRIDES_UUID: &str = "55c72a0a0bfa3cd1b18ca83ff3411ac3";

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
pub struct ModuleVersionStatus {
    pub module: String,
    pub installed: bool,
    pub device_version_code: Option<u32>,
    pub bundled_version_code: Option<u32>,
    pub device_version_name: String,
    pub bundled_version_name: String,
    pub device_build_hash: String,
    pub bundled_build_hash: String,
    pub update_available: bool,
    pub reason: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct EnvironmentReport {
    pub target: String,
    pub bundle_name: String,
    pub device_udid: String,
    pub device_model: String,
    pub device_os: String,
    pub device_free_bytes: Option<u64>,
    pub version_code: Option<u32>,
    pub device_fingerprint: String,
    pub local_cert_fingerprint: String,
    pub signature_mismatch: bool,
    pub launcher_version: ModuleVersionStatus,
    pub runtime_version: ModuleVersionStatus,
    pub ioscache_version: ModuleVersionStatus,
    pub runtime_update_available: bool,
    pub ioscache_update_available: bool,
    /// A `libhm_ioscache.so` generated from the user's iOS image exists on this computer.
    pub local_ioscache_ready: bool,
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
pub struct SigningProfileItem {
    pub id: String,
    pub name: String,
    pub source: String,
    pub bundle_name: String,
    pub fingerprint: String,
    pub keystore_file: String,
    pub keystore_pwd: String,
    pub key_alias: String,
    pub key_pwd: String,
    pub app_cert_file: String,
    pub profile_file: String,
    pub password_is_deveco_encrypted: bool,
    pub needs_password: bool,
    pub active: bool,
    pub matches_device: bool,
    pub device_authorized: Option<bool>,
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
    pub downloaded_bytes: u64,
    pub total_bytes: u64,
    pub speed_bytes_per_sec: u64,
    pub download_path: Option<String>,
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
    downloaded_bytes: u64,
    total_bytes: u64,
    speed_bytes_per_sec: u64,
    download_path: Option<String>,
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
            downloaded_bytes: 0,
            total_bytes: 0,
            speed_bytes_per_sec: 0,
            download_path: None,
            next_seq: 1,
            logs: VecDeque::with_capacity(MAX_LOGS),
        }
    }
}

pub struct InstallerBackend {
    workspace_root: Option<PathBuf>,
    job: Mutex<JobState>,
    signing: Mutex<SavedSigningConfig>,
    huawei_cancel: Arc<AtomicBool>,
    download_cancel: Arc<AtomicBool>,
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
            huawei_cancel: Arc::new(AtomicBool::new(false)),
            download_cancel: Arc::new(AtomicBool::new(false)),
        }
    }

    fn toolchain(&self) -> ToolchainPaths {
        discover_toolchain(self.workspace_root.as_deref())
    }

    fn hdc_bin(&self) -> String {
        "built-in muka_rust_hdc (3.2.0f)".to_string()
    }

    fn run_hdc(&self, target: Option<&str>, args: &[&str]) -> std::result::Result<String, String> {
        let hdc = muka_hdc::EmbeddedHdc::global(None)?;
        let out = hdc.run(target, args)?;
        let trimmed = out.trim();
        if trimmed.starts_with("[Fail]") {
            return Err(trimmed.to_string());
        }
        Ok(out)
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

    fn update_download_progress(
        &self,
        stage: impl Into<String>,
        downloaded: u64,
        total: u64,
        speed: u64,
        path: &Path,
    ) {
        let mut st = self.job.lock().unwrap();
        st.stage = stage.into();
        st.downloaded_bytes = downloaded;
        st.total_bytes = total;
        st.speed_bytes_per_sec = speed;
        st.download_path = Some(path.to_string_lossy().into_owned());
        st.progress = if total > 0 {
            ((downloaded.saturating_mul(100)) / total).min(100) as u8
        } else {
            0
        };
    }

    fn finish_job(&self, ok: bool, stage: impl Into<String>, err: Option<String>, res: Option<Value>) {
        let mut st = self.job.lock().unwrap();
        st.running = false;
        st.stage = stage.into();
        st.progress = if ok { 100 } else { st.progress };
        st.speed_bytes_per_sec = 0;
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
        st.progress = 0;
        st.succeeded = None;
        st.error = None;
        st.result = None;
        st.downloaded_bytes = 0;
        st.total_bytes = 0;
        st.speed_bytes_per_sec = 0;
        st.download_path = None;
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
            downloaded_bytes: st.downloaded_bytes,
            total_bytes: st.total_bytes,
            speed_bytes_per_sec: st.speed_bytes_per_sec,
            download_path: st.download_path.clone(),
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
            Err(e) => return (false, format!("签名配置 JSON 格式无效: {e}")),
        };
        if is_deveco_encrypted_password(&parsed.keystore_pwd) {
            if let Some(plain) = decrypt_deveco_for_keystore(&parsed.keystore_file, &parsed.keystore_pwd) {
                parsed.keystore_pwd = plain;
            }
        }
        if is_deveco_encrypted_password(&parsed.key_pwd) {
            if let Some(plain) = decrypt_deveco_for_keystore(&parsed.keystore_file, &parsed.key_pwd) {
                parsed.key_pwd = plain;
            }
        }
        if parsed.keystore_pwd.starts_with("0000001B") || parsed.key_pwd.starts_with("0000001B") {
            return (
                false,
                "你填入的是 DevEco 的加密密文 (0000001B...)，不是 .p12 明文密码。请点「一键生成密钥与 CSR」后去华为 AGC 下载配套 .cer/.p7b，或输入你手动创建 .p12 时设置的明文密码。"
                    .into(),
            );
        }
        if parsed.key_pwd.is_empty() && !parsed.keystore_pwd.is_empty() {
            parsed.key_pwd = parsed.keystore_pwd.clone();
        }
        if !parsed.profile_file.is_empty() {
            if let Ok(info) = inspect_p7b_profile(Path::new(&parsed.profile_file), None) {
                if !info.bundle_name.is_empty() {
                    parsed.bundle_name = info.bundle_name;
                }
            }
        }
        if !parsed.keystore_file.is_empty() && !parsed.keystore_pwd.is_empty() {
            let ks = Path::new(&parsed.keystore_file);
            if ks.is_file() {
                let detected_alias = detect_p12_alias(
                    None,
                    ks,
                    &parsed.keystore_pwd,
                );
                if detected_alias.is_none() {
                    return (
                        false,
                        "该密码无法解锁当前 .p12 密钥库（请确认输入的是该 .p12 的明文密码，而不是 DevEco 加密串或其它密钥库密码）。"
                            .into(),
                    );
                }
                if parsed.key_alias.trim().is_empty() {
                    if let Some(alias) = detected_alias {
                        parsed.key_alias = alias;
                    }
                }
            }
        }
        parsed.password_is_deveco_encrypted = false;
        if let Some(path) = signing_config_file_path() {
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            if let Ok(bytes) = serde_json::to_vec_pretty(&parsed) {
                let _ = fs::write(&path, bytes);
            }
        }
        *self.signing.lock().unwrap() = parsed.clone();
        if !parsed.keystore_file.is_empty()
            && !parsed.app_cert_file.is_empty()
            && !parsed.profile_file.is_empty()
        {
            let _ = archive_signing_profile(
                &installer_work_dir().join("signing"),
                &parsed,
                "手动导入",
                None,
            );
        }
        (true, "签名配置已保存".into())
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
            label: "Built-in HDC Bridge".into(),
            ok: true,
            status: "ok".into(),
            detail: "muka_rust_hdc (HDC 3.2.0f, USB + Wi-Fi)".into(),
        });
        host_checks.push(CheckItem {
            id: "signer".into(),
            label: "Built-in HAP signer".into(),
            ok: true,
            status: "ok".into(),
            detail: "hapsigner-rs (HAP signing block V2/V3 + fs-verity code signing)".into(),
        });
        let sig_files_present = !sig.keystore_file.is_empty()
            && !sig.app_cert_file.is_empty()
            && !sig.profile_file.is_empty()
            && !sig.password_is_deveco_encrypted
            && !sig.keystore_pwd.is_empty();
        let pair_error = if sig_files_present {
            verify_p12_matches_cer(
                None,
                Path::new(&sig.keystore_file),
                &sig.key_alias,
                &sig.keystore_pwd,
                Path::new(&sig.app_cert_file),
            )
            .err()
        } else {
            None
        };
        let sig_ready = sig_files_present && pair_error.is_none();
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
            } else if pair_error.is_some() || !udid_ok {
                "warn"
            } else if !sig.profile_file.is_empty() && sig.password_is_deveco_encrypted {
                "warn"
            } else {
                "missing"
            }
            .into(),
            detail: if let Some(ref err) = pair_error {
                err.clone()
            } else if !udid_ok {
                format!("当前设备 UDID ({device_udid}) 尚未加入调试 Profile (.p7b)")
            } else if sig.password_is_deveco_encrypted {
                "当前密码是 DevEco 加密密文 (0000001B...)，本机未找到可解密它的 DevEco 签名材料（~/.ohos/config/material）；请输入该 .p12 的明文密码，或使用华为账号自动签名".into()
            } else if sig_ready {
                format!("{} ({})", sig.key_alias, sig.bundle_name)
            } else if !sig.keystore_file.is_empty() && (sig.app_cert_file.is_empty() || sig.profile_file.is_empty()) {
                "密钥库 (.p12) 已就绪；请上传对应 .csr 到华为 AGC 下载配套 .cer 和 .p7b 并拖入下方".into()
            } else {
                "请配置配套的 .p12 / .cer / .p7b 调试签名".into()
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
        let mut device_version_name = String::new();
        let mut device_fingerprint = String::new();
        let mut device_module_builds: HashMap<String, ModuleBuildInfo> = HashMap::new();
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
                device_version_name = parsed.version_name.unwrap_or_default();
                device_fingerprint = parsed.fingerprint.unwrap_or_default();
                device_module_builds = parsed.module_builds;
                has_launcher = parsed.modules.iter().any(|m| m == "harmonios");
                has_runtime = parsed.modules.iter().any(|m| m == "hmruntime");
                has_ioscache = parsed.modules.iter().any(|m| m == "ioscache");
                installed_apps = parsed.guests;
            }
            if has_launcher {
                let p_pack = "data/storage/el2/base/files/sysroot/cache-data.pack";
                let p_cache = "data/storage/el2/base/files/sysroot/System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e";
                let p_sysver = "data/storage/el2/base/files/sysroot/System/Library/CoreServices/SystemVersion.plist";
                let p_pingfang = format!(
                    "data/storage/el2/base/files/sysroot/{}",
                    COMMON_SYSTEM_RESOURCE_FILES[0]
                );
                let p_font_asset = "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/FontServices.framework/FontAssetInfo.plist";
                let p_sfsymbols = "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist";
                let p_emoji = "data/storage/el2/base/files/sysroot/System/Library/Fonts/CoreAddition/AppleColorEmoji-160px.ttc";
                let p_coreui = "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/CoreUI.framework/Info.plist";
                let ls_out = self
                    .run_hdc(
                        Some(target),
                        &[
                            "shell",
                            "-b",
                            &bundle,
                            "ls",
                            p_pack,
                            p_cache,
                            p_sysver,
                            &p_pingfang,
                            p_font_asset,
                            p_sfsymbols,
                            p_emoji,
                            p_coreui,
                        ],
                    )
                    .unwrap_or_default();
                has_remote_data_pack = parse_remote_ls_exists(&ls_out, p_pack);
                has_remote_resources = [
                    p_cache,
                    p_sysver,
                    p_pingfang.as_str(),
                    p_font_asset,
                    p_sfsymbols,
                    p_emoji,
                    p_coreui,
                ]
                .iter()
                .all(|p| parse_remote_ls_exists(&ls_out, p));
            }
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

        let bundled_launcher_meta = tc
            .launcher_template_hap
            .as_deref()
            .and_then(|p| read_package_build_info(Path::new(p)).ok());
        let bundled_runtime_meta = tc
            .runtime_template_hsp
            .as_deref()
            .and_then(|p| read_package_build_info(Path::new(p)).ok());
        let bundled_ioscache_meta = {
            let shell_meta = tc
                .ioscache_template_hsp
                .as_deref()
                .and_then(|p| read_package_build_info(Path::new(p)).ok());
            let base_vc = shell_meta
                .as_ref()
                .map(|m| m.version_code)
                .or_else(|| bundled_runtime_meta.as_ref().map(|m| m.version_code))
                .unwrap_or(DEFAULT_VERSION_CODE);
            let base_vname = shell_meta
                .as_ref()
                .map(|m| m.version_name.clone())
                .unwrap_or_else(|| "1.0.0".into());
            if let Some(local_so) = self.find_local_ioscache_so_path() {
                fast_file_fingerprint(Path::new(&local_so))
                    .ok()
                    .map(|fp| ModuleBuildInfo {
                        module: "ioscache".into(),
                        version_code: base_vc,
                        version_name: base_vname,
                        payload_sha256: fp,
                    })
            } else {
                // Only compare versionCode when no local libhm_ioscache.so is built yet
                shell_meta.map(|mut m| {
                    m.payload_sha256.clear();
                    m
                })
            }
        };

        let launcher_version = compare_module_version(
            "harmonios",
            has_launcher,
            version_code,
            &device_version_name,
            device_module_builds.get("harmonios"),
            bundled_launcher_meta.as_ref(),
        );
        let runtime_version = compare_module_version(
            "hmruntime",
            has_runtime,
            version_code,
            &device_version_name,
            device_module_builds.get("hmruntime"),
            bundled_runtime_meta.as_ref(),
        );
        let ioscache_version = compare_module_version(
            "ioscache",
            has_ioscache,
            version_code,
            &device_version_name,
            device_module_builds.get("ioscache"),
            bundled_ioscache_meta.as_ref(),
        );
        let runtime_update_available =
            launcher_version.update_available || runtime_version.update_available;
        let ioscache_update_available = ioscache_version.update_available;

        let local_cert_fingerprint = if !sig.app_cert_file.is_empty() {
            cert_leaf_sha256(Path::new(&sig.app_cert_file)).unwrap_or_default()
        } else {
            String::new()
        };
        let signature_mismatch = has_launcher
            && !device_fingerprint.is_empty()
            && !local_cert_fingerprint.is_empty()
            && !device_fingerprint.eq_ignore_ascii_case(&local_cert_fingerprint);

        if signature_mismatch {
            device_checks.push(CheckItem {
                id: "dev-signature".into(),
                label: "签名一致性校验".into(),
                ok: false,
                status: "warn".into(),
                detail: format!(
                    "当前证书 ({}) 与手机已有环境 ({}) 签名不一致，需切换已有证书或卸载重装基础环境",
                    short_fp(&local_cert_fingerprint),
                    short_fp(&device_fingerprint)
                ),
            });
        }

        let local_ioscache_ready = self.find_local_ioscache_so_path().is_some();
        // Base runtime can only be installed once ioscache is on the device or can be
        // installed in the same batch (generated from the iOS image).
        let ready_for_base_install = !target.is_empty()
            && templates_ok
            && ((has_ioscache && !signature_mismatch) || local_ioscache_ready);
        let ready_for_ipa_install = !target.is_empty()
            && has_launcher
            && has_runtime
            && has_ioscache
            && !signature_mismatch
            && ios_cache_path.is_some()
            && tc.guest_template_hap.is_some();

        let device_free_bytes = if !target.is_empty() {
            self.query_device_free_bytes(target)
        } else {
            None
        };

        EnvironmentReport {
            target: target.into(),
            bundle_name: bundle,
            device_udid,
            device_model,
            device_os,
            device_free_bytes,
            version_code,
            device_fingerprint,
            local_cert_fingerprint,
            signature_mismatch,
            launcher_version,
            runtime_version,
            ioscache_version,
            runtime_update_available,
            ioscache_update_available,
            local_ioscache_ready,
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
                Ok(summary) => {
                    if let Some(parent) = last_ipsw_path_record().parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let _ = fs::write(
                        last_ipsw_path_record(),
                        path.to_string_lossy().as_ref(),
                    );
                    json!({ "ok": true, "kind": "ipsw", "ipsw": summary })
                }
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
        spawn_guarded_job(move |b| {
            match b.run_setup_environment_job(&target, &opts) {
                Ok(res) => b.finish_job(true, "基础环境安装完成", None, Some(res)),
                Err(e) => {
                    let is_mismatch = is_sign_inconsistent_error(&e);
                    let meta = if is_mismatch {
                        let rep = b.check_environment(&target);
                        Some(json!({
                            "signMismatch": true,
                            "code": 9568332,
                            "deviceFingerprint": rep.device_fingerprint,
                            "localCertFingerprint": rep.local_cert_fingerprint,
                        }))
                    } else {
                        None
                    };
                    b.push_log("error", format!("Setup failed: {e}"));
                    b.finish_job(
                        false,
                        if is_mismatch {
                            "签名不一致，需要重装环境或切换已有证书"
                        } else {
                            "安装基础环境失败"
                        },
                        Some(e),
                        meta,
                    );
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
        let reinstall_clean = opts["reinstallClean"].as_bool().unwrap_or(false);
        let upgrade_ioscache_only = opts["upgradeIoscacheOnly"].as_bool().unwrap_or(false);

        self.push_log("info", format!("Starting base environment setup on {target}"));
        {
            let sig_ready = !sig.keystore_file.is_empty()
                && !sig.app_cert_file.is_empty()
                && !sig.profile_file.is_empty()
                && !sig.password_is_deveco_encrypted
                && !sig.keystore_pwd.is_empty();
            if !sig_ready {
                return Err(
                    "请先在「签名配置」步骤完成调试签名：ioscache 与运行时需要用同一证书签名后才能安装。"
                        .into(),
                );
            }
        }
        let report = self.check_environment(target);

        let bundled_vc = report
            .runtime_version
            .bundled_version_code
            .or(report.launcher_version.bundled_version_code)
            .unwrap_or(DEFAULT_VERSION_CODE);
        let need_uninstall_for_sig = reinstall_clean && report.signature_mismatch;
        let target_version_code = if need_uninstall_for_sig {
            bundled_vc
        } else {
            report.version_code.unwrap_or(bundled_vc).max(bundled_vc)
        };

        // Dependency order: harmonios (HAP) and hmruntime (HSP) both declare `ioscache`
        // as a dependent shared module, and ioscache is generated from the user's iOS
        // image. The device rejects harmonios/hmruntime with code:9568305 unless
        // ioscache is already installed OR is installed in the same `hdc install` batch.
        let local_ioscache_available = opts["cacheSo"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(|s| Path::new(s).is_file())
            .unwrap_or(false)
            || self.find_local_ioscache_so_path().is_some();
        let plan = plan_base_install(&BaseInstallInputs {
            force_reinstall,
            reinstall_clean,
            upgrade_ioscache_only,
            explicit_cache_so: opts["cacheSo"].as_str().is_some_and(|s| !s.is_empty()),
            signature_mismatch: report.signature_mismatch,
            runtime_update_available: report.runtime_update_available,
            ioscache_update_available: report.ioscache_update_available,
            launcher_installed: report.launcher_version.installed,
            runtime_installed: report.runtime_version.installed,
            ioscache_installed: report.ioscache_version.installed,
            local_ioscache_available,
        })?;
        let need_runtime_pkgs = plan.install_runtime;
        let need_ioscache_pkg = plan.install_ioscache;

        // Pre-flight device free storage check BEFORE spending minutes signing/pushing 2.5 GB
        if need_ioscache_pkg || need_runtime_pkgs {
            let remote_pack = "data/storage/el2/base/files/sysroot/cache-data.pack";
            let need_pack = !self.remote_file_exists(target, &bundle, remote_pack);
            let required_bytes: u64 = if need_ioscache_pkg {
                let base = 3_500_000_000u64;
                if need_pack { base + 2_400_000_000u64 } else { base }
            } else if need_pack {
                2_600_000_000u64
            } else {
                300_000_000u64
            };
            if let Some(free_bytes) = self.query_device_free_bytes(target) {
                self.push_log(
                    "info",
                    format!(
                        "设备剩余空间: {:.2} GB（本次安装预计需要 {:.1} GB）",
                        free_bytes as f64 / 1_073_741_824.0,
                        required_bytes as f64 / 1_073_741_824.0
                    ),
                );
                if free_bytes < required_bytes {
                    return Err(format!(
                        "设备存储空间不足：当前仅剩 {:.2} GB，本次安装至少需要 {:.1} GB。请先清理设备存储空间，或如使用模拟器请在 DevEco Device Manager 中调大磁盘容量后重试。",
                        free_bytes as f64 / 1_073_741_824.0,
                        required_bytes as f64 / 1_073_741_824.0
                    ));
                }
            }
        }

        if need_uninstall_for_sig {
            self.update_job("检测到签名变化，正在卸载旧签名环境...", 10);
            self.push_log(
                "info",
                format!("Uninstalling previous {bundle} due to signature mismatch before reinstall"),
            );
            let _ = self.run_hdc(Some(target), &["shell", "aa", "force-stop", &bundle]);
            match self.run_hdc(Some(target), &["uninstall", &bundle]) {
                Ok(out) => self.push_log("info", format!("hdc uninstall: {}", out.trim())),
                Err(e) => self.push_log("warn", format!("hdc uninstall note: {e}")),
            }
        } else if reinstall_clean {
            self.push_log(
                "info",
                format!("Signature matches existing {bundle}; replacing in-place via hdc install -r to preserve launcher icon position"),
            );
        }

        if need_runtime_pkgs || need_ioscache_pkg {
            self.update_job("正在使用当前证书签名 ioscache 与运行时包...", 20);
            // ioscache first: dependency of hmruntime and harmonios.
            let mut to_install: Vec<PathBuf> = Vec::new();
            let ws = self.workspace_root.as_deref();

            if need_ioscache_pkg {
                self.update_job("正在打包并签名 ioscache（iOS 系统框架缓存）...", 22);
                if let Some(cache_pkg) =
                    self.resolve_ioscache_hsp(&tc, &sig, target_version_code, opts)?
                {
                    to_install.push(cache_pkg);
                }
            }

            if need_runtime_pkgs {
                let runtime = self.resolve_signed_or_sign_package(
                    if reinstall_clean || force_reinstall || report.runtime_update_available {
                        None
                    } else {
                        ws.map(|r| r.join("hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp"))
                    },
                    tc.runtime_template_hsp.as_deref().map(Path::new),
                    "hmruntime-signed.hsp",
                    target_version_code,
                    &tc,
                    &sig,
                )?;
                to_install.push(runtime);

                let launcher = self.resolve_signed_or_sign_package(
                    if reinstall_clean || force_reinstall || report.runtime_update_available {
                        None
                    } else {
                        ws.map(|r| r.join("harmonios/build/default/outputs/default/harmonios-default-signed.hap"))
                    },
                    tc.launcher_template_hap.as_deref().map(Path::new),
                    "harmonios-signed.hap",
                    target_version_code,
                    &tc,
                    &sig,
                )?;
                to_install.push(launcher);
            }

            if !to_install.is_empty() {
                // Install strictly one-by-one in dependency order:
                //   1. ioscache-signed.hsp
                //   2. hmruntime-signed.hsp (depends on ioscache)
                //   3. harmonios-signed.hap (depends on ioscache + hmruntime)
                // Windows hdc.exe executes multi-file `hdc install -r a b c` out-of-order
                // (installing hmruntime/harmonios before ioscache and failing with code:9568305).
                let total_pkgs = to_install.len();
                for (idx, pkg_path) in to_install.iter().enumerate() {
                    let pkg_name = pkg_path
                        .file_name()
                        .and_then(|s| s.to_str())
                        .unwrap_or("package");
                    let pct = 35u8 + (((idx + 1) * 20) / total_pkgs.max(1)) as u8;
                    self.update_job(
                        format!(
                            "正在按顺序安装 ({}/{total_pkgs}): {pkg_name}...",
                            idx + 1
                        ),
                        pct.min(58),
                    );
                    self.push_log("info", format!("Installing ({}/{total_pkgs}) {}", idx + 1, pkg_path.display()));
                    let pkg_str = pkg_path.to_string_lossy().into_owned();
                    let out = self.run_hdc(Some(target), &["install", "-r", &pkg_str])?;
                    self.push_log("info", format!("hdc install ({pkg_name}): {}", out.trim()));
                    if out.contains("error:") || out.contains("failed") {
                        return Err(format_hdc_install_error(
                            &format!("设备拒绝安装 {pkg_name}"),
                            &out,
                        ));
                    }
                }
            }
        } else {
            self.push_log("info", "Launcher, hmruntime, and ioscache are already up to date; reusing.");
        }

        // 1.5 Ensure the installed Harmonios sandbox is initialized before `hdc shell -b` / `hdc file send -b`
        self.update_job("正在初始化应用沙箱目录...", 58);
        self.ensure_host_sandbox_ready(target, &bundle)?;

        // 2. Stage cache-data.pack if missing on device
        self.update_job("Checking device cache-data.pack", 60);
        let remote_pack = "data/storage/el2/base/files/sysroot/cache-data.pack";
        if !self.remote_file_exists(target, &bundle, remote_pack) {
            let local_pack = match self.find_cache_data_pack_path() {
                Some(p) => Some(p),
                None => self
                    .find_ios_cache_path()
                    .and_then(|c| self.ensure_local_data_pack(Path::new(&c)).ok())
                    .map(|p| p.to_string_lossy().into_owned()),
            };
            if let Some(local_pack) = local_pack {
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
                return Err(
                    "本机缺少 cache-data.pack，无法推送系统数据包；请先回到第 4 步「生成缓存」重新处理 iOS 镜像。"
                        .into(),
                );
            }
        } else {
            self.push_log("info", "cache-data.pack already staged on device.");
        }

        // 3. Stage system resources (IPSW RootFS + optional Simulator fast-path)
        self.update_job("正在准备 iOS 字体、CoreEmoji、UIKit 与 SFSymbols 系统资源...", 76);
        let target_build = self.detect_guest_build().unwrap_or_else(|| "24A437".into());
        let rootfs_stage = rootfs_sysroot_dir();
        let mut rootfs_err: Option<String> = None;
        let explicit_local_fw = opts["localFirmwareDir"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        if explicit_local_fw.is_none() && !is_rootfs_sysroot_complete(&rootfs_stage) {
            if let Some(ipsw_path) = self.find_local_ipsw_path() {
                self.push_log(
                    "info",
                    format!("本机缺少完整 RootFS 系统资源（字体/SFSymbols/UIKit），正在从 {} 自动提取...", ipsw_path.display()),
                );
                if let Err(e) = self.ensure_rootfs_sysroot_from_ipsw(&ipsw_path, &target_build) {
                    self.push_log("warn", format!("从 IPSW RootFS 提取系统资源失败: {e}"));
                    rootfs_err = Some(e);
                }
            } else {
                let msg = "未找到原始 .ipsw 镜像路径（若镜像存放在外部目录且使用旧版安装器导入过，请先回到第 3 步「下载镜像」重新选择一次 .ipsw 文件，再回到本页点击「补全运行环境」）".to_string();
                self.push_log("warn", &msg);
                rootfs_err = Some(msg);
            }
        }
        let has_complete_rootfs = explicit_local_fw.is_some() || is_rootfs_sysroot_complete(&rootfs_stage);
        let prefer_sim = if has_complete_rootfs {
            false
        } else {
            opts["preferSimulator"].as_bool().unwrap_or(true)
        };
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
            .map(PathBuf::from)
            .or_else(|| {
                // SystemOS DMG remembered by step 3 (「iOS 镜像」)
                fs::read_to_string(last_firmware_dmg_record())
                    .ok()
                    .map(|s| PathBuf::from(s.trim()))
                    .filter(|p| p.is_file())
            });
        let local_fw = opts["localFirmwareDir"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| has_complete_rootfs.then_some(rootfs_stage.clone()))
            .or_else(|| {
                let extracted = installer_work_dir().join("firmware-extracted");
                extracted.is_dir().then_some(extracted)
            });

        self.update_job("正在推送 iOS 字体、CoreEmoji 与 SFSymbols 到手机...", 82);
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

        // Always guarantee the primary dyld_shared_cache backing file exists in sysroot
        // (required by hm_prepare_cache_dynamic_data; missing it causes `cache-backing-file-missing`).
        let remote_cache_backing =
            "data/storage/el2/base/files/sysroot/System/Cryptexes/OS/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e";
        if !self.remote_file_exists(target, &bundle, remote_cache_backing) {
            if let Some(local_cache) = self.find_ios_cache_path() {
                self.push_log(
                    "info",
                    format!("Uploading cache backing file {local_cache} -> {remote_cache_backing}..."),
                );
                self.stage_file_to_device(target, &bundle, Path::new(&local_cache), remote_cache_backing)?;
            } else {
                self.push_log(
                    "warn",
                    "未在本机找到 dyld_shared_cache_arm64e，无法推送 cache backing file；请先在第 3/4 步重新选择 .ipsw 镜像。",
                );
            }
        }

        // 4. Verify the dependency chain actually landed on the phone
        self.update_job("正在校验手机上的运行环境...", 95);
        let after = self.check_environment(target);
        let mut missing = Vec::new();
        if !after.ioscache_version.installed {
            missing.push("ioscache");
        }
        if !after.runtime_version.installed {
            missing.push("hmruntime");
        }
        if !after.launcher_version.installed {
            missing.push("harmonios");
        }
        if !self.remote_file_exists(target, &bundle, remote_pack) {
            missing.push("cache-data.pack");
        }
        if !self.remote_file_exists(target, &bundle, remote_cache_backing) {
            missing.push("dyld_shared_cache_arm64e");
        }
        if !self.remote_file_exists(
            target,
            &bundle,
            "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist",
        ) {
            missing.push("SFSymbols");
        }
        if !self.remote_file_exists(
            target,
            &bundle,
            "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/FontServices.framework/FontAssetInfo.plist",
        ) {
            missing.push("FontServices/字体资源");
        }
        if !missing.is_empty() {
            let suffix = rootfs_err
                .map(|e| format!("（RootFS 提取失败：{e}）"))
                .unwrap_or_default();
            return Err(format!(
                "安装后校验失败：手机上仍缺少 {}{suffix}",
                missing.join(" / ")
            ));
        }

        Ok(json!({ "ok": true, "target": target, "verified": after.ready_for_ipa_install }))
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
        spawn_guarded_job(move |b| {
            match b.run_install_package_job(&target, Path::new(&path_str), &opts) {
                Ok(res) => b.finish_job(true, "应用安装完成", None, Some(res)),
                Err(e) => {
                    let is_mismatch = is_sign_inconsistent_error(&e);
                    let meta = if is_mismatch {
                        let rep = b.check_environment(&target);
                        Some(json!({
                            "signMismatch": true,
                            "code": 9568332,
                            "deviceFingerprint": rep.device_fingerprint,
                            "localCertFingerprint": rep.local_cert_fingerprint,
                            "sourcePath": path_str,
                        }))
                    } else {
                        None
                    };
                    b.push_log("error", format!("Install failed: {e}"));
                    b.finish_job(
                        false,
                        if is_mismatch {
                            "签名发生变化，需要重装环境或切换已有证书"
                        } else {
                            "安装失败"
                        },
                        Some(e),
                        meta,
                    );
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

        // 1. ELF64 generation + zero-hvigor HAP template repacking
        self.update_job("Compiling Mach-O to ELF64 & repacking guest HAP", 35);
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
                "ELF64 ({} bytes) + zero-hvigor HAP repacked: module={} ability={}",
                repacked.target_so_bytes, repacked.module_name, repacked.ability_name
            ),
        );

        // 2. Sign with the built-in signer
        self.update_job("正在签名应用", 60);
        if sig.keystore_file.is_empty()
            || sig.app_cert_file.is_empty()
            || sig.profile_file.is_empty()
        {
            return Err("Signing credentials (.p12 / .cer / .p7b) are not configured. Set them in the Signing tab.".into());
        }
        if sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty() {
            return Err(
                "未设置 .p12 明文密码：请在「2. 检查环境 → 鸿蒙调试签名」中输入密码或一键生成新密钥。"
                    .into(),
            );
        }
        verify_p12_matches_cer(
            None,
            Path::new(&sig.keystore_file),
            &sig.key_alias,
            &sig.keystore_pwd,
            Path::new(&sig.app_cert_file),
        )?;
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
        sign_hap_native(&material, &unsigned_hap, &signed_hap)?;
        self.push_log("info", format!("Signed guest HAP: {}", signed_hap.display()));

        // 3. Install guest HAP in-place (`-r`), then remove any legacy differently-named
        //    modules sharing the same iOS Bundle ID so no duplicates coexist.
        self.update_job("Deploying guest HAP to device via HDC", 80);
        let install_out = self.run_hdc(
            Some(target),
            &["install", "-r", &signed_hap.to_string_lossy()],
        )?;
        self.push_log("info", format!("hdc install: {}", install_out.trim()));
        if install_out.contains("error:") || install_out.contains("failed") {
            return Err(format_hdc_install_error("设备拒绝安装应用", &install_out));
        }

        for existing in &env.installed_apps {
            if existing.bundle_id == inspected.bundle_id
                && existing.module_name != repacked.module_name
            {
                self.push_log(
                    "info",
                    format!(
                        "Removing previous module {} for {}",
                        existing.module_name, existing.bundle_id
                    ),
                );
                let _ = self.uninstall_app(target, &existing.module_name);
            }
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
                self.update_job("Extracting dyld_shared_cache via APFS", 30);
                self.push_log("info", format!("Reading APFS image {} without hdiutil", dmg.display()));
                let extracted = extract_cache_from_dmg_no_hdiutil(dmg, &out_dir)?;
                cache_files = extracted.len();
                self.push_log("info", format!("Extracted {cache_files} cache/dyld files via APFS"));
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
        version_code: u32,
        _tc: &ToolchainPaths,
        sig: &SavedSigningConfig,
    ) -> std::result::Result<PathBuf, String> {
        if let Some(p) = presigned {
            if p.is_file() && (sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty()) {
                return Ok(p);
            }
        }
        let tmpl = unsigned_template.ok_or_else(|| format!("Missing template for {signed_name}"))?;
        if sig.password_is_deveco_encrypted || sig.keystore_pwd.is_empty() {
            return Err(format!(
                "Cannot sign bundled template {} without plaintext .p12 passwords. Enter your keystore/key passwords in Signing & Logs.",
                tmpl.display()
            ));
        }
        let repacked = installer_work_dir()
            .join("repacked")
            .join(format!("base-{signed_name}"));
        repack_base_hap_or_hsp(tmpl, &sig.bundle_name, version_code, &repacked)?;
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
        sign_hap_native(&material, &repacked, &out)?;
        Ok(out)
    }

    fn find_local_ioscache_so_path(&self) -> Option<String> {
        let built_so = installer_work_dir().join("ioscache-build/libhm_ioscache.so");
        if built_so.is_file() {
            return Some(built_so.to_string_lossy().into_owned());
        }
        let work_so = installer_work_dir().join("libhm_ioscache.so");
        if work_so.is_file() {
            return Some(work_so.to_string_lossy().into_owned());
        }
        if let Some(ref ws) = self.workspace_root {
            let ws_so = ws.join("artifacts/ios27-aot/libhm_ioscache.so");
            if ws_so.is_file() {
                return Some(ws_so.to_string_lossy().into_owned());
            }
        }
        None
    }

    /// Generate the device-wide `libhm_ioscache.so` from the iOS image's
    /// `dyld_shared_cache_arm64e` (pure Rust, no clang). Reuses a previous
    /// build when it was produced from the same cache UUID.
    fn ensure_local_ioscache_from_cache(
        &self,
        primary: &Path,
    ) -> std::result::Result<PathBuf, String> {
        let out_dir = installer_work_dir().join("ioscache-build");
        let library = out_dir.join("libhm_ioscache.so");
        let uuid = cache_pack::cache_primary_uuid(primary)?;
        let previous_meta = fs::read_to_string(out_dir.join("package.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok());
        let previous_uuid = previous_meta
            .as_ref()
            .and_then(|v| v["primaryUUID"].as_str().map(str::to_string));
        let previous_pac_export = previous_meta
            .as_ref()
            .and_then(|v| v["elfPacModeExport"].as_bool())
            .unwrap_or(false);
        if library.is_file()
            && previous_pac_export
            && previous_uuid
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
        {
            self.push_log(
                "info",
                format!("复用已生成的 ioscache（镜像 UUID {uuid}）: {}", library.display()),
            );
            return Ok(library);
        }
        let _ = fs::remove_dir_all(&out_dir);
        let mut overrides: Value =
            serde_json::from_str(CACHE_DEMAND_OVERRIDES).unwrap_or_else(|_| json!({}));
        overrides["primaryUUID"] = json!(CACHE_DEMAND_OVERRIDES_UUID);
        self.push_log(
            "info",
            format!("正在由 iOS 镜像生成 ioscache（镜像 UUID {uuid}）→ {}", out_dir.display()),
        );
        let manifest = cache_pack::build_standard_ioscache(primary, &out_dir, Some(&overrides))?;
        if !library.is_file() {
            return Err("ioscache 生成完成但未找到 libhm_ioscache.so".into());
        }
        self.push_log(
            "info",
            format!(
                "ioscache 已生成：{} 字节（框架 {} 个）",
                manifest["selectedBytes"],
                manifest["demandImages"].as_array().map(|a| a.len()).unwrap_or(0)
            ),
        );
        Ok(library)
    }

    /// Generate `cache-data.pack` (non-executable cache data) from the same cache.
    fn ensure_local_data_pack(&self, primary: &Path) -> std::result::Result<PathBuf, String> {
        let out = installer_work_dir().join("cache-data.pack");
        let uuid = cache_pack::cache_primary_uuid(primary)?;
        let previous_uuid = fs::read_to_string(installer_work_dir().join("cache-data.pack.json"))
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["primaryUUID"].as_str().map(str::to_string));
        if out.is_file()
            && previous_uuid
                .as_deref()
                .is_some_and(|u| u.eq_ignore_ascii_case(&uuid))
        {
            return Ok(out);
        }
        data_pack::pack(primary, &out)?;
        Ok(out)
    }

    fn resolve_ioscache_hsp(
        &self,
        tc: &ToolchainPaths,
        sig: &SavedSigningConfig,
        version_code: u32,
        opts: &Value,
    ) -> std::result::Result<Option<PathBuf>, String> {
        let cache_so_path = opts["cacheSo"]
            .as_str()
            .filter(|s| !s.is_empty())
            .map(PathBuf::from)
            .or_else(|| self.find_local_ioscache_so_path().map(PathBuf::from));
        // Only repack & sign ioscache when a compiled libhm_ioscache.so exists.
        // Never send the raw unsigned shell template (`ioscache-shell-unsigned.hsp`) directly to hdc!
        if let Some(so_path) = cache_so_path.filter(|p| p.is_file()) {
            let tmpl = tc
                .ioscache_template_hsp
                .as_deref()
                .ok_or("Missing ioscache shell template HSP")?;
            let unsigned = installer_work_dir().join("repacked/ioscache-unsigned.hsp");
            repack_ioscache_hsp(
                Path::new(tmpl),
                &so_path,
                &sig.bundle_name,
                version_code,
                &unsigned,
            )?;
            let out = installer_work_dir().join("signed/ioscache-signed.hsp");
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
            sign_hap_native(&material, &unsigned, &out)?;
            return Ok(Some(out));
        }
        Ok(None)
    }

    fn query_device_free_bytes(&self, target: &str) -> Option<u64> {
        let out = self.run_hdc(Some(target), &["shell", "df -k /data"]).ok()?;
        parse_df_k_available_bytes(&out)
    }

    fn is_host_sandbox_ready(&self, target: &str, bundle: &str) -> bool {
        match self.run_hdc(Some(target), &["shell", "-b", bundle, "pwd"]) {
            Ok(out) => {
                let t = out.trim();
                !t.is_empty()
                    && !t.contains("[Fail]")
                    && !t.contains("Invalid bundle")
                    && !t.to_ascii_lowercase().contains("error:")
                    && t.contains('/')
            }
            Err(_) => false,
        }
    }

    fn ensure_host_sandbox_ready(
        &self,
        target: &str,
        bundle: &str,
    ) -> std::result::Result<(), String> {
        if self.is_host_sandbox_ready(target, bundle) {
            return Ok(());
        }
        self.push_log(
            "info",
            format!("应用沙箱尚未就绪，正在启动 {bundle} 初始化沙箱目录..."),
        );
        let _ = self.run_hdc(
            Some(target),
            &[
                "shell",
                "aa",
                "start",
                "-b",
                bundle,
                "-m",
                "harmonios",
                "-a",
                "HarmoniosAbility",
            ],
        );
        for _ in 0..8 {
            std::thread::sleep(std::time::Duration::from_secs(1));
            if self.is_host_sandbox_ready(target, bundle) {
                self.push_log("info", format!("应用沙箱 {bundle} 已就绪。"));
                return Ok(());
            }
        }
        Err(format!(
            "应用沙箱 {bundle} 初始化超时（hdc shell -b 仍不可访问）。请先在手机桌面手动打开一次 Harmonios，然后重试「安装环境」。"
        ))
    }

    fn remote_file_exists(&self, target: &str, bundle: &str, remote: &str) -> bool {
        match self.run_hdc(Some(target), &["shell", "-b", bundle, "ls", remote]) {
            Ok(out) => parse_remote_ls_exists(&out, remote),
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
            let mk = self.run_hdc(Some(target), &["shell", "-b", bundle, "mkdir", "-p", parent])?;
            if mk.contains("[Fail]") {
                return Err(format!("在手机创建目录 {parent} 失败: {}", mk.trim()));
            }
        }
        #[cfg(target_os = "windows")]
        let local_arg = local.to_string_lossy().replace('/', "\\");
        #[cfg(not(target_os = "windows"))]
        let local_arg = local.to_string_lossy().into_owned();
        let out = self.run_hdc(
            Some(target),
            &[
                "file",
                "send",
                "-b",
                bundle,
                "-z",
                &local_arg,
                remote,
            ],
        )?;
        let low = out.to_ascii_lowercase();
        let finished_ok = out.contains("FileTransfer finish");
        if out.contains("[Fail]")
            || (!finished_ok && (low.contains("error") || low.contains("fail") || low.contains("not exist")))
        {
            return Err(format!(
                "推送文件到手机失败 ({local_arg} -> {remote}): {}",
                out.trim()
            ));
        }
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

    fn find_local_ipsw_path(&self) -> Option<PathBuf> {
        if let Ok(saved) = fs::read_to_string(last_ipsw_path_record()) {
            let p = PathBuf::from(saved.trim());
            if p.is_file() {
                return Some(p);
            }
        }
        let dl_dir = installer_work_dir().join("downloads");
        if let Ok(rd) = fs::read_dir(&dl_dir) {
            let mut ipsws: Vec<PathBuf> = rd
                .flatten()
                .map(|e| e.path())
                .filter(|p| {
                    p.is_file()
                        && p.extension()
                            .and_then(|s| s.to_str())
                            .map(|s| s.eq_ignore_ascii_case("ipsw"))
                            .unwrap_or(false)
                })
                .collect();
            ipsws.sort();
            if let Some(p) = ipsws.pop() {
                return Some(p);
            }
        }
        None
    }

    /// Extract the full iOS RootFS (`OS`, e.g. `043-69946-658.dmg.aea`) from an IPSW,
    /// decrypt it with our built-in AEA decryptor, extract all fonts / FontServices /
    /// CoreText / CoreEmoji / SFSymbols / UIKitCore / CoreUI into `rootfs-sysroot/`,
    /// and immediately delete the temporary RootFS `.dmg.aea` and `.dmg` to save disk space.
    pub fn ensure_rootfs_sysroot_from_ipsw(
        &self,
        ipsw_path: &Path,
        target_build: &str,
    ) -> std::result::Result<PathBuf, String> {
        let out_sysroot = rootfs_sysroot_dir();
        if is_rootfs_sysroot_complete(&out_sysroot) {
            return Ok(out_sysroot);
        }
        let summary = inspect_ipsw(ipsw_path)?;
        let Some(member_name) = summary.rootfs_member else {
            return Err("IPSW BuildManifest.plist 未包含 RootFS (OS) 镜像条目".into());
        };
        let work = installer_work_dir().join("firmware-extracted");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let leaf = Path::new(&member_name)
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("RootFS.dmg.aea");
        let extracted_member = work.join(leaf);
        let is_aea = leaf.ends_with(".aea");
        let dec_dmg = if is_aea {
            work.join(leaf.trim_end_matches(".aea"))
        } else {
            extracted_member.clone()
        };

        if !dec_dmg.is_file() {
            if !extracted_member.is_file() {
                self.push_log(
                    "info",
                    format!("正在从 IPSW 提取 RootFS ({member_name}) 以获取完整字体与 SFSymbols..."),
                );
                extract_ipsw_member(ipsw_path, &member_name, &extracted_member)?;
            }
            if is_aea {
                let fcs_cache = installer_work_dir().join("fcs-keys");
                self.push_log(
                    "info",
                    format!("正在内置解密 RootFS AEA 镜像: {}...", extracted_member.display()),
                );
                let bytes = crate::aea_decrypt::decrypt_aea_file(
                    &extracted_member,
                    &dec_dmg,
                    &fcs_cache,
                    |written, total| {
                        let pct = if total > 0 {
                            76 + ((written.saturating_mul(6)) / total).min(6) as u8
                        } else {
                            79
                        };
                        self.update_job(
                            format!(
                                "正在解密 iOS RootFS 系统资源 ({:.0} MB / {:.0} MB)...",
                                written as f64 / 1_048_576.0,
                                total as f64 / 1_048_576.0
                            ),
                            pct,
                        );
                    },
                )?;
                self.push_log(
                    "info",
                    format!("RootFS AEA 解密完成：{:.1} MB", bytes as f64 / 1_048_576.0),
                );
                // Immediately reclaim ~7.9 GB compressed AEA temporary file
                let _ = fs::remove_file(&extracted_member);
            }
        }

        self.push_log("info", "正在从 RootFS APFS 提取字体、CoreEmoji、UIKit 与 SFSymbols...");
        let rep = extract_sysroot_resources(
            target_build,
            Some(&dec_dmg),
            None,
            None,
            false,
            &out_sysroot,
        )?;
        self.push_log(
            "info",
            format!(
                "RootFS 系统资源提取完成：共 {} 项（缺失 {} 项）",
                rep.from_ipsw,
                rep.missing.len()
            ),
        );
        // Immediately reclaim ~10-12 GB decrypted RootFS DMG temporary file
        let _ = fs::remove_file(&dec_dmg);
        Ok(out_sysroot)
    }

    fn find_ios_cache_path(&self) -> Option<String> {
        let mut cands = vec![installer_work_dir()
            .join("firmware-extracted")
            .join("cache")
            .join("dyld_shared_cache_arm64e")];
        if let Some(ref ws) = self.workspace_root {
            cands.push(
                ws.join("artifacts")
                    .join("ios27-system")
                    .join("cache")
                    .join("dyld_shared_cache_arm64e"),
            );
        }
        cands
            .into_iter()
            .find(|p| p.is_file() && !is_sparse_zeroed_cache(p))
            .map(|p| p.to_string_lossy().into_owned())
    }
}

/// Detect stripped/sparse developer workspace caches whose `.01` code subcache has
/// zeroed executable pages (e.g. `0x2d8000..0x2d9000` all zero). A pristine Apple
/// iOS 27 `dyld_shared_cache_arm64e.01` always has live ARM64e code at `0x2d8d68`.
fn is_sparse_zeroed_cache(primary: &Path) -> bool {
    use std::io::{Read, Seek};
    let sub01 = primary.with_file_name(format!(
        "{}.01",
        primary.file_name().and_then(|n| n.to_str()).unwrap_or("")
    ));
    let Ok(mut f) = fs::File::open(&sub01) else {
        return false;
    };
    let mut buf = [0u8; 4096];
    if f.seek(std::io::SeekFrom::Start(0x2d8000)).is_err() || f.read_exact(&mut buf).is_err() {
        return false;
    }
    buf.iter().all(|&b| b == 0)
}

impl InstallerBackend {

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

    pub fn pick_files(&self, kind: &str) -> String {
        match run_native_file_picker(kind) {
            Ok(paths) if !paths.is_empty() => {
                json!({ "ok": true, "cancelled": false, "paths": paths }).to_string()
            }
            Ok(_) => json!({ "ok": false, "cancelled": true, "paths": [] }).to_string(),
            Err(e) => {
                json!({ "ok": false, "cancelled": false, "paths": [], "error": e }).to_string()
            }
        }
    }

    pub fn pick_directory(&self) -> String {
        match run_native_directory_picker() {
            Ok(Some(path)) if !path.is_empty() => {
                json!({ "ok": true, "cancelled": false, "path": path }).to_string()
            }
            Ok(_) => json!({ "ok": false, "cancelled": true, "path": "" }).to_string(),
            Err(e) => {
                json!({ "ok": false, "cancelled": false, "path": "", "error": e }).to_string()
            }
        }
    }

    pub fn get_data_dir_info(&self) -> String {
        let cur = installer_work_dir();
        let def = default_installer_work_dir();
        let (existing_bytes, existing_items) = dir_usage_stats(&cur);
        json!({
            "dataDir": cur.to_string_lossy(),
            "defaultDataDir": def.to_string_lossy(),
            "isCustom": cur != def,
            "existingBytes": existing_bytes,
            "existingItems": existing_items,
        })
        .to_string()
    }

    pub fn set_data_dir(&self, options_json: &str) -> (bool, String) {
        {
            let st = self.job.lock().unwrap();
            if st.running {
                return (false, "当前有后台任务正在运行，请等待完成后再修改数据目录".into());
            }
        }
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        let raw_dir = opts["dataDir"].as_str().unwrap_or("").trim();
        let migrate = opts["migrateExisting"].as_bool().unwrap_or(false);
        if raw_dir.is_empty() {
            return (false, "请选择有效的数据存储目录".into());
        }
        let normalized = normalize_dropped_path(raw_dir);
        let new_dir = PathBuf::from(&normalized);
        let old_dir = installer_work_dir();
        if is_same_or_nested_dir(&old_dir, &new_dir) {
            return (
                false,
                "新数据目录不能与当前目录相同，也不能是当前目录的子目录或父目录".into(),
            );
        }
        if let Err(e) = fs::create_dir_all(&new_dir) {
            return (false, format!("无法创建目标目录 {}: {e}", new_dir.display()));
        }
        let probe = new_dir.join(format!(".hm-write-probe-{}", std::process::id()));
        if let Err(e) = fs::write(&probe, b"ok") {
            return (false, format!("目标目录不可写 {}: {e}", new_dir.display()));
        }
        let _ = fs::remove_file(&probe);

        if !migrate {
            if let Err(e) = persist_data_dir(&new_dir) {
                return (false, e);
            }
            self.reload_signing_from_work_dir();
            self.push_log("info", format!("已切换数据目录至 {}", new_dir.display()));
            return (true, format!("已切换数据目录至 {}", new_dir.display()));
        }

        if let Err(e) = self.try_begin_job("migrate-data-dir", "正在准备迁移数据文件...") {
            return (false, e);
        }
        let old_clone = old_dir.clone();
        let new_clone = new_dir.clone();
        spawn_guarded_job(move |me| {
            me.push_log(
                "info",
                format!("开始迁移数据目录: {} -> {}", old_clone.display(), new_clone.display()),
            );
            let (total_bytes, _) = dir_usage_stats(&old_clone);
            let mut moved_bytes = 0u64;
            let res = migrate_directory_contents(&old_clone, &new_clone, &mut |delta| {
                moved_bytes = moved_bytes.saturating_add(delta);
                let pct = if total_bytes > 0 {
                    (5 + ((moved_bytes.saturating_mul(85)) / total_bytes).min(85)) as u8
                } else {
                    50
                };
                me.update_job(
                    format!(
                        "正在迁移数据文件 ({:.1} MB / {:.1} MB)...",
                        moved_bytes as f64 / 1_048_576.0,
                        total_bytes as f64 / 1_048_576.0
                    ),
                    pct,
                );
            });
            match res {
                Ok(count) => {
                    me.update_job("正在更新配置文件路径...", 94);
                    rewrite_migrated_paths(&old_clone, &new_clone);
                    if let Err(e) = persist_data_dir(&new_clone) {
                        me.push_log("error", format!("保存新数据目录配置失败: {e}"));
                        me.finish_job(false, "保存配置失败", Some(e), None);
                        return;
                    }
                    me.reload_signing_from_work_dir();
                    me.push_log(
                        "info",
                        format!("数据目录迁移完成（共处理 {count} 项）-> {}", new_clone.display()),
                    );
                    me.finish_job(
                        true,
                        "数据目录迁移完成",
                        None,
                        Some(json!({
                            "ok": true,
                            "dataDir": new_clone.to_string_lossy(),
                            "migrated": true,
                            "count": count
                        })),
                    );
                }
                Err(e) => {
                    me.push_log("error", format!("迁移数据目录失败: {e}"));
                    me.finish_job(false, "迁移数据目录失败", Some(e), None);
                }
            }
        });
        (true, "已开始迁移数据文件".into())
    }

    fn reload_signing_from_work_dir(&self) {
        let cfg = signing_config_file_path()
            .and_then(|p| fs::read_to_string(p).ok())
            .and_then(|s| serde_json::from_str::<SavedSigningConfig>(&s).ok())
            .unwrap_or_default();
        *self.signing.lock().unwrap() = cfg;
    }

    pub fn open_external(&self, target: &str) -> (bool, String) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return (false, "Empty target".into());
        }
        let is_url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
        #[cfg(target_os = "macos")]
        {
            let status = if is_url {
                Command::new("open").arg(trimmed).status()
            } else {
                Command::new("open").args(["-R", trimmed]).status()
            };
            match status {
                Ok(s) if s.success() => (true, "Opened".into()),
                Ok(s) => (false, format!("Open command exited with {s}")),
                Err(e) => (false, format!("Failed to open: {e}")),
            }
        }
        #[cfg(target_os = "windows")]
        {
            if is_url {
                // Use Win32 ShellExecuteW directly instead of `cmd /c start`:
                // `cmd.exe` splits unquoted `&` query params (like `?port=..&appid=..&code=..`),
                // truncating the OAuth URL and returning exit code 1!
                match windows_shell_open(trimmed) {
                    Ok(()) => (true, "Opened".into()),
                    Err(e) => (false, e),
                }
            } else {
                // `explorer.exe /select,<path>` notoriously exits with code 1 even on success;
                // spawn it directly without cmd.exe and report spawn success.
                use std::os::windows::process::CommandExt;
                const CREATE_NO_WINDOW: u32 = 0x0800_0000;
                match Command::new("explorer.exe")
                    .arg(format!("/select,{}", trimmed))
                    .creation_flags(CREATE_NO_WINDOW)
                    .spawn()
                {
                    Ok(_) => (true, "Opened".into()),
                    Err(e) => (false, format!("Failed to open Explorer: {e}")),
                }
            }
        }
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        {
            let p = if is_url {
                trimmed.to_string()
            } else {
                Path::new(trimmed)
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_else(|| trimmed.to_string())
            };
            match Command::new("xdg-open").arg(p).status() {
                Ok(s) if s.success() => (true, "Opened".into()),
                Ok(s) => (false, format!("Open command exited with {s}")),
                Err(e) => (false, format!("Failed to open: {e}")),
            }
        }
    }

    pub fn copy_to_clipboard(&self, text: &str) -> (bool, String) {
        use std::io::Write as _;
        use std::process::Stdio;
        #[cfg(target_os = "macos")]
        let cmd = Command::new("pbcopy").stdin(Stdio::piped()).spawn();
        #[cfg(target_os = "windows")]
        let cmd = {
            use std::os::windows::process::CommandExt;
            const CREATE_NO_WINDOW: u32 = 0x0800_0000;
            Command::new("clip.exe")
                .stdin(Stdio::piped())
                .creation_flags(CREATE_NO_WINDOW)
                .spawn()
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let cmd = Command::new("xclip")
            .args(["-selection", "clipboard"])
            .stdin(Stdio::piped())
            .spawn();

        match cmd {
            Ok(mut child) => {
                if let Some(mut stdin) = child.stdin.take() {
                    let _ = stdin.write_all(text.as_bytes());
                }
                match child.wait() {
                    Ok(s) if s.success() => (true, "Copied".into()),
                    Ok(s) => (false, format!("Clipboard command exited with {s}")),
                    Err(e) => (false, e.to_string()),
                }
            }
            Err(e) => (false, format!("Clipboard unavailable: {e}")),
        }
    }

    fn generate_keypair_and_csr_files(
        &self,
        common_name: &str,
    ) -> std::result::Result<(PathBuf, PathBuf, String, String), String> {
        let dir = installer_work_dir().join("signing");
        fs::create_dir_all(&dir).map_err(|e| format!("创建签名目录失败: {e}"))?;
        let p12_path = dir.join("harmonios-debug.p12");
        let csr_path = dir.join("harmonios-debug.csr");
        let _ = fs::remove_file(&p12_path);
        let _ = fs::remove_file(&csr_path);

        let now_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let auto_pwd = format!("Hm{:x}9A!", (now_nanos & 0xFFFF_FFFF_FFFF) as u64);
        let alias = "harmonios_debug_key".to_string();
        let cn = if common_name.trim().is_empty() {
            "Harmonios Debug"
        } else {
            common_name.trim()
        };
        let subject = format!("C=CN,O=Harmonios,OU=Harmonios,CN={cn}");

        crate::native_sign::generate_keystore_and_csr(&p12_path, &csr_path, &alias, &auto_pwd, &subject)?;

        Ok((p12_path, csr_path, auto_pwd, alias))
    }

    pub fn generate_signing_key_and_csr(&self, common_name: &str) -> String {
        let (p12_path, csr_path, auto_pwd, alias) =
            match self.generate_keypair_and_csr_files(common_name) {
                Ok(v) => v,
                Err(msg) => return json!({ "ok": false, "message": msg }).to_string(),
            };

        let updated = {
            let mut guard = self.signing.lock().unwrap();
            guard.keystore_file = p12_path.to_string_lossy().into_owned();
            guard.keystore_pwd = auto_pwd.clone();
            guard.key_alias = alias.clone();
            guard.key_pwd = auto_pwd;
            // Clear stale .cer/.p7b because a brand-new keypair requires matching AGC certs for this CSR
            guard.app_cert_file.clear();
            guard.profile_file.clear();
            guard.sign_alg = "SHA256withECDSA".into();
            guard.password_is_deveco_encrypted = false;
            guard.clone()
        };
        if let Some(p) = signing_config_file_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(p, serde_json::to_string_pretty(&updated).unwrap_or_default());
        }

        json!({
            "ok": true,
            "p12Path": p12_path,
            "csrPath": csr_path,
            "keyAlias": alias,
            "config": updated,
            "message": "已生成新密钥库与 CSR（已清空旧证书，请上传此 .csr 到华为 AGC 下载配套的新 .cer 和 .p7b）。"
        })
        .to_string()
    }

    pub fn get_huawei_auth_status(&self) -> String {
        let cache_path = installer_work_dir().join("signing/huawei-auth.json");
        let st = auth_status_from_cache(&cache_path);
        serde_json::to_string(&st).unwrap_or_else(|_| "{\"authenticated\":false}".into())
    }

    pub fn logout_huawei_account(&self) -> (bool, String) {
        let cache_path = installer_work_dir().join("signing/huawei-auth.json");
        clear_token_cache(&cache_path);
        (true, "已退出华为账号缓存".into())
    }

    pub fn cancel_huawei_auto_sign(&self) -> (bool, String) {
        self.huawei_cancel.store(true, Ordering::Relaxed);
        (true, "正在取消华为账号登录...".into())
    }

    pub fn start_huawei_auto_sign(&self, target: &str, force_relogin: bool) -> (bool, String) {
        if target.trim().is_empty() {
            return (false, "请先连接鸿蒙设备后再进行自动签名".into());
        }
        if let Err(e) = self.try_begin_job("huawei-auto-sign", "准备华为账号自动签名...") {
            return (false, e);
        }
        self.huawei_cancel.store(false, Ordering::Relaxed);
        let target = target.to_string();
        spawn_guarded_job(move |b| {
            match b.run_huawei_auto_sign_job(&target, force_relogin) {
                Ok(res) => b.finish_job(true, "华为账号自动签名已就绪", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("华为账号自动签名失败: {e}"));
                    b.finish_job(false, "自动签名未完成", Some(e), None);
                }
            }
        });
        (true, "已启动华为账号自动签名".into())
    }

    fn run_huawei_auto_sign_job(
        &self,
        target: &str,
        force_relogin: bool,
    ) -> std::result::Result<Value, String> {
        self.update_job("正在读取已连接设备的 UDID...", 5);
        let udid_out = self
            .run_hdc(Some(target), &["shell", "bm", "get", "-u"])
            .map_err(|e| format!("无法获取手机 UDID（请确认设备已授权 USB 调试）: {e}"))?;
        let udid = parse_udid(&udid_out);
        if udid.is_empty() {
            return Err("未能解析设备 UDID，请重新插拔数据线或重连无线调试".into());
        }
        self.push_log("info", format!("设备 UDID: {}...", &udid[..udid.len().min(16)]));

        let signing_dir = installer_work_dir().join("signing");
        let endpoints = HuaweiEndpoints::production();
        let bundle_name = DEFAULT_BUNDLE;
        let generated_p12: Mutex<Option<(PathBuf, String, String)>> = Mutex::new(None);
        let cancel = self.huawei_cancel.clone();

        let auto_res = execute_huawei_auto_sign(
            &endpoints,
            &signing_dir,
            &udid,
            bundle_name,
            force_relogin,
            Duration::from_secs(300),
            &cancel,
            |auth_url| {
                {
                    let mut j = self.job.lock().unwrap();
                    j.result = Some(json!({ "authUrl": auth_url }));
                }
                let (ok, msg) = self.open_external(auth_url);
                if ok {
                    self.push_log("info", "已打开系统浏览器，请登录华为账号（支持扫码）");
                } else {
                    // Never abort the loopback OAuth server when browser auto-launch fails:
                    // keep listening so the user can reopen or copy the login URL manually.
                    self.push_log(
                        "warn",
                        format!("未能自动打开浏览器（{msg}），本地回调服务保持运行，请点击「复制登录链接」手动在浏览器打开"),
                    );
                    self.update_job("未能自动打开浏览器，请点击下方按钮打开或复制登录链接", 15);
                }
                Ok(())
            },
            || {
                let (p12_path, csr_path, pwd, alias) =
                    self.generate_keypair_and_csr_files("Harmonios Auto")?;
                let csr_content = fs::read_to_string(&csr_path)
                    .map_err(|e| format!("读取生成的 CSR 失败: {e}"))?;
                *generated_p12.lock().unwrap() = Some((p12_path, pwd, alias));
                Ok(csr_content)
            },
            |stage, pct| {
                self.update_job(stage, pct);
                self.push_log("info", stage.to_string());
            },
        )?;

        let (p12_path, pwd, alias) = generated_p12
            .into_inner()
            .unwrap()
            .ok_or("内部错误：未生成本地密钥库")?;

        // Verify downloaded .cer matches our freshly generated .p12 and .p7b authorizes this UDID
        verify_p12_matches_cer(None, &p12_path, &alias, &pwd, &auto_res.cer_path)?;
        let profile = inspect_p7b_profile(&auto_res.p7b_path, Some(&udid))?;
        let final_bundle = if !profile.bundle_name.is_empty() {
            profile.bundle_name.clone()
        } else {
            bundle_name.to_string()
        };

        let updated = {
            let mut guard = self.signing.lock().unwrap();
            guard.bundle_name = final_bundle.clone();
            guard.keystore_file = p12_path.to_string_lossy().into_owned();
            guard.keystore_pwd = pwd.clone();
            guard.key_alias = alias;
            guard.key_pwd = pwd;
            guard.app_cert_file = auto_res.cer_path.to_string_lossy().into_owned();
            guard.profile_file = auto_res.p7b_path.to_string_lossy().into_owned();
            guard.sign_alg = "SHA256withECDSA".into();
            guard.password_is_deveco_encrypted = false;
            guard.clone()
        };
        if let Some(p) = signing_config_file_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(p, serde_json::to_string_pretty(&updated).unwrap_or_default());
        }
        let archive_label = if auto_res.user_name.is_empty() {
            "华为自动签名".to_string()
        } else {
            format!("华为自动签名 ({})", auto_res.user_name)
        };
        let _ = archive_signing_profile(
            &signing_dir,
            &updated,
            "华为自动签名",
            Some(&archive_label),
        );

        self.push_log(
            "info",
            format!(
                "自动签发完成：账号={}，包名={}，设备已授权={:?}",
                auto_res.user_name, final_bundle, profile.device_authorized
            ),
        );

        Ok(json!({
            "ok": true,
            "userName": auto_res.user_name,
            "userId": auto_res.user_id,
            "teamId": auto_res.team_id,
            "certId": auto_res.cert_id,
            "deviceId": auto_res.device_id,
            "bundleName": final_bundle,
            "reusedCachedAuth": auto_res.reused_cached_auth,
            "deviceAuthorized": profile.device_authorized,
            "config": updated,
            "profile": profile,
        }))
    }

    pub fn import_signing_files(&self, paths_json: &str, udid: &str) -> String {
        let raw_paths: Vec<String> = serde_json::from_str(paths_json).unwrap_or_default();
        if raw_paths.is_empty() {
            return json!({ "ok": false, "message": "未选择任何文件" }).to_string();
        }
        let mut imported: Vec<String> = Vec::new();
        let mut updated = self.signing.lock().unwrap().clone();
        for raw in raw_paths {
            let norm = normalize_dropped_path(&raw);
            let p = Path::new(&norm);
            if !p.is_file() {
                continue;
            }
            let ext = p
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            match ext.as_str() {
                "p12" | "jks" => {
                    updated.keystore_file = norm.clone();
                    updated.password_is_deveco_encrypted = false;
                    imported.push("密钥库 (.p12)".into());
                }
                "cer" => {
                    updated.app_cert_file = norm.clone();
                    imported.push("调试证书 (.cer)".into());
                }
                "p7b" => {
                    updated.profile_file = norm.clone();
                    if let Ok(info) = inspect_p7b_profile(p, None) {
                        if !info.bundle_name.is_empty() {
                            updated.bundle_name = info.bundle_name;
                        }
                    }
                    imported.push("Profile (.p7b)".into());
                }
                _ => {}
            }
        }
        if imported.is_empty() {
            return json!({
                "ok": false,
                "message": "请选择 .p12 / .cer / .p7b 格式的鸿蒙签名文件"
            })
            .to_string();
        }

        *self.signing.lock().unwrap() = updated.clone();
        if let Some(p) = signing_config_file_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(p, serde_json::to_string_pretty(&updated).unwrap_or_default());
        }
        if !updated.keystore_file.is_empty()
            && !updated.app_cert_file.is_empty()
            && !updated.profile_file.is_empty()
        {
            let _ = archive_signing_profile(
                &installer_work_dir().join("signing"),
                &updated,
                "手动导入",
                None,
            );
        }
        let udid_opt = if udid.trim().is_empty() {
            None
        } else {
            Some(udid.trim())
        };
        let profile = if !updated.profile_file.is_empty() {
            inspect_p7b_profile(Path::new(&updated.profile_file), udid_opt).ok()
        } else {
            None
        };
        json!({
            "ok": true,
            "imported": imported,
            "config": updated,
            "profile": profile,
            "message": format!("已导入 {}", imported.join("、"))
        })
        .to_string()
    }

    pub fn list_signing_profiles(&self, target: &str) -> String {
        let active = self.signing.lock().unwrap().clone();
        let mut device_udid = String::new();
        let mut device_fp = String::new();
        if !target.trim().is_empty() {
            device_udid = parse_udid(
                &self
                    .run_hdc(Some(target), &["shell", "bm", "get", "-u"])
                    .unwrap_or_default(),
            );
            let dump = self
                .run_hdc(Some(target), &["shell", "bm", "dump", "-n", &active.bundle_name])
                .unwrap_or_default();
            if let Some(parsed) = parse_bm_dump(&dump) {
                device_fp = parsed.fingerprint.unwrap_or_default();
            }
        }
        let profiles = discover_signing_profiles(
            &installer_work_dir().join("signing"),
            &active,
            self.workspace_root.as_deref(),
            if device_udid.is_empty() {
                None
            } else {
                Some(&device_udid)
            },
            if device_fp.is_empty() {
                None
            } else {
                Some(&device_fp)
            },
        );
        json!({
            "ok": true,
            "deviceFingerprint": device_fp,
            "profiles": profiles,
        })
        .to_string()
    }

    pub fn select_signing_profile(&self, profile_id: &str, udid: &str) -> String {
        let active = self.signing.lock().unwrap().clone();
        let udid_opt = if udid.trim().is_empty() {
            None
        } else {
            Some(udid.trim())
        };
        let profiles = discover_signing_profiles(
            &installer_work_dir().join("signing"),
            &active,
            self.workspace_root.as_deref(),
            udid_opt,
            None,
        );
        let Some(chosen) = profiles.into_iter().find(|p| p.id == profile_id) else {
            return json!({ "ok": false, "message": "未找到所选证书配置" }).to_string();
        };
        let updated = SavedSigningConfig {
            bundle_name: if chosen.bundle_name.is_empty() {
                DEFAULT_BUNDLE.into()
            } else {
                chosen.bundle_name.clone()
            },
            keystore_file: chosen.keystore_file.clone(),
            keystore_pwd: chosen.keystore_pwd.clone(),
            key_alias: chosen.key_alias.clone(),
            key_pwd: chosen.key_pwd.clone(),
            app_cert_file: chosen.app_cert_file.clone(),
            profile_file: chosen.profile_file.clone(),
            sign_alg: "SHA256withECDSA".into(),
            compatible_version: 10,
            password_is_deveco_encrypted: chosen.password_is_deveco_encrypted,
        };
        *self.signing.lock().unwrap() = updated.clone();
        if let Some(p) = signing_config_file_path() {
            if let Some(parent) = p.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let _ = fs::write(p, serde_json::to_string_pretty(&updated).unwrap_or_default());
        }
        let profile = if !updated.profile_file.is_empty() {
            inspect_p7b_profile(Path::new(&updated.profile_file), udid_opt).ok()
        } else {
            None
        };
        json!({
            "ok": true,
            "needsPassword": chosen.needs_password,
            "config": updated,
            "profile": profile,
            "message": if chosen.needs_password {
                format!("已切换到 {}，请输入该 .p12 密钥库的明文密码", chosen.name)
            } else {
                format!("已切换到证书：{}", chosen.name)
            }
        })
        .to_string()
    }

    pub fn get_firmware_catalog(&self) -> String {
        let local_cache = self.find_ios_cache_path();
        let local_pack = self.find_cache_data_pack_path();
        let dl_dir = installer_work_dir().join("downloads");
        let ios27_filename = "iPhone14,8_27.0_24A437_Restore.ipsw";
        let ios27_downloaded = dl_dir.join(ios27_filename);
        let ios27_partial = ios27_downloaded.with_extension("ipsw.partial");
        let partial_bytes = fs::metadata(&ios27_partial).map(|m| m.len()).unwrap_or(0);
        let downloaded_bytes = fs::metadata(&ios27_downloaded).map(|m| m.len()).unwrap_or(0);
        let downloaded_path = if ios27_downloaded.is_file() {
            Some(ios27_downloaded.to_string_lossy().into_owned())
        } else {
            None
        };

        let items = vec![json!({
            "id": "ios-27.0-24A437",
            "title": "iOS 27.0",
            "version": "27.0",
            "build": "24A437",
            "device": "iPhone 14 Plus (iPhone14,8)",
            "sizeLabel": "10.5 GB",
            "recommended": true,
            "ipswUrl": "https://updates.cdn-apple.com/2026FallFCS/5a9846a4-a676-4a3a-baa3-e8aa88bbe6bc/iPhone14,8_27.0_24A437_Restore.ipsw",
            "filename": ios27_filename,
            "downloadDir": dl_dir.to_string_lossy(),
            "targetPath": ios27_downloaded.to_string_lossy(),
            "downloadedBytes": downloaded_bytes,
            "partialBytes": partial_bytes,
            "localCacheReady": local_cache.is_some(),
            "localDataPackReady": local_pack.is_some(),
            "ioscacheReady": self.find_local_ioscache_so_path().is_some(),
            "downloadedPath": downloaded_path,
            "description": "当前 Harmonios 已验证的 iOS 27 官方系统镜像（Apple CDN 直连）"
        })];

        json!({
            "ok": true,
            "items": items
        })
        .to_string()
    }

    pub fn start_install_firmware(&self, target: &str, options_json: &str) -> (bool, String) {
        if target.is_empty() {
            return (false, "未选择设备".into());
        }
        if let Err(e) = self.try_begin_job("install-firmware", "准备 iOS 镜像...") {
            return (false, e);
        }
        let target = target.to_string();
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        spawn_guarded_job(move |b| {
            match b.run_install_firmware_job(&target, &opts) {
                Ok(res) => b.finish_job(true, "iOS 镜像已处理，ioscache 已生成", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("镜像处理失败: {e}"));
                    b.finish_job(false, "镜像处理失败", Some(e), None);
                }
            }
        });
        (true, "已开始处理 iOS 镜像".into())
    }

    fn run_install_firmware_job(
        &self,
        target: &str,
        opts: &Value,
    ) -> std::result::Result<Value, String> {
        let ipsw_url = opts["ipswUrl"].as_str().unwrap_or("").trim().to_string();
        let filename = opts["filename"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("iPhone14,8_27.0_24A437_Restore.ipsw")
            .to_string();
        let local_path_raw = opts["localPath"].as_str().unwrap_or("").trim().to_string();
        let use_local_cache = opts["useLocalCache"].as_bool().unwrap_or(false);

        let mut source_path: Option<PathBuf> = if !local_path_raw.is_empty() {
            let norm = normalize_dropped_path(&local_path_raw);
            let p = PathBuf::from(&norm);
            if !p.exists() {
                return Err(format!("所选镜像文件不存在: {norm}"));
            }
            Some(p)
        } else {
            None
        };

        if !use_local_cache && source_path.is_none() && !ipsw_url.is_empty() {
            let dl_dir = installer_work_dir().join("downloads");
            fs::create_dir_all(&dl_dir).map_err(|e| e.to_string())?;
            let dest = dl_dir.join(&filename);
            if dest.is_file() {
                self.push_log("info", format!("复用已下载镜像: {}", dest.display()));
                self.update_job(format!("复用已下载的 {filename}"), 35);
            } else {
                self.update_job(format!("正在从 Apple CDN 下载 {filename}..."), 12);
                self.push_log("info", format!("Downloading {ipsw_url} -> {}", dest.display()));
                self.download_file_with_curl(&ipsw_url, &dest)?;
                self.push_log("info", format!("下载完成: {}", dest.display()));
            }
            source_path = Some(dest);
        }

        let mut dmg_for_setup: Option<String> = None;
        if let Some(ref src) = source_path {
            let ext = src
                .extension()
                .and_then(|e| e.to_str())
                .unwrap_or("")
                .to_ascii_lowercase();
            if ext == "ipsw" {
                self.update_job("解析 IPSW 固件清单...", 40);
                let summary = inspect_ipsw(src)?;
                self.push_log(
                    "info",
                    format!(
                        "识别镜像: iOS {} ({}) · SystemOS: {}",
                        summary.product_version,
                        summary.build_version,
                        summary.system_os_member.as_deref().unwrap_or("none")
                    ),
                );
                let out_dir = installer_work_dir().join("firmware-extracted");
                fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
                if let Some(ref sys_member) = summary.system_os_member {
                    let is_aea = sys_member.ends_with(".aea");
                    let extracted_member = out_dir.join(sys_member);
                    if !extracted_member.is_file() {
                        self.update_job(format!("解包 IPSW 系统分区 ({sys_member})..."), 48);
                        extract_ipsw_member(src, sys_member, &extracted_member)?;
                    }
                    if is_aea {
                        let dec_dmg = out_dir.join(sys_member.trim_end_matches(".aea"));
                        if !dec_dmg.is_file() {
                            self.update_job("正在内置解密 SystemOS AEA 镜像...", 52);
                            self.push_log(
                                "info",
                                format!("正在解密 AEA 镜像: {} -> {}", extracted_member.display(), dec_dmg.display()),
                            );
                            let fcs_cache = installer_work_dir().join("fcs-keys");
                            let bytes = crate::aea_decrypt::decrypt_aea_file(
                                &extracted_member,
                                &dec_dmg,
                                &fcs_cache,
                                |written, total| {
                                    let pct = if total > 0 {
                                        52 + ((written.saturating_mul(10)) / total).min(10) as u8
                                    } else {
                                        56
                                    };
                                    self.update_job(
                                        format!(
                                            "正在解密 SystemOS AEA 镜像 ({:.0} MB / {:.0} MB)...",
                                            written as f64 / 1_048_576.0,
                                            total as f64 / 1_048_576.0
                                        ),
                                        pct,
                                    );
                                },
                            )?;
                            self.push_log(
                                "info",
                                format!("AEA 解密完成：{:.1} MB -> {}", bytes as f64 / 1_048_576.0, dec_dmg.display()),
                            );
                        }
                        if dec_dmg.is_file() {
                            self.update_job("提取 dyld_shared_cache...", 62);
                            let _ = extract_cache_from_dmg_no_hdiutil(&dec_dmg, &out_dir)?;
                            dmg_for_setup = Some(dec_dmg.to_string_lossy().into_owned());
                        }
                    } else {
                        self.update_job("提取 dyld_shared_cache...", 60);
                        let _ = extract_cache_from_dmg_no_hdiutil(&extracted_member, &out_dir)?;
                        dmg_for_setup = Some(extracted_member.to_string_lossy().into_owned());
                    }
                }
            } else if ext == "aea" {
                let out_dir = installer_work_dir().join("firmware-extracted");
                fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
                let stem = src
                    .file_name()
                    .and_then(|n| n.to_str())
                    .unwrap_or("SystemOS.dmg.aea")
                    .trim_end_matches(".aea");
                let dec_dmg = out_dir.join(stem);
                if !dec_dmg.is_file() {
                    self.update_job("正在内置解密 AEA 镜像...", 52);
                    let fcs_cache = installer_work_dir().join("fcs-keys");
                    let bytes = crate::aea_decrypt::decrypt_aea_file(src, &dec_dmg, &fcs_cache, |written, total| {
                        let pct = if total > 0 {
                            52 + ((written.saturating_mul(10)) / total).min(10) as u8
                        } else {
                            56
                        };
                        self.update_job(
                            format!(
                                "正在解密 AEA 镜像 ({:.0} MB / {:.0} MB)...",
                                written as f64 / 1_048_576.0,
                                total as f64 / 1_048_576.0
                            ),
                            pct,
                        );
                    })?;
                    self.push_log("info", format!("AEA 解密完成：{:.1} MB", bytes as f64 / 1_048_576.0));
                }
                self.update_job("提取 dyld_shared_cache...", 62);
                let extracted = extract_cache_from_dmg_no_hdiutil(&dec_dmg, &out_dir)?;
                self.push_log("info", format!("从解密后的 DMG 提取了 {} 个缓存文件", extracted.len()));
                dmg_for_setup = Some(dec_dmg.to_string_lossy().into_owned());
            } else if ext == "dmg" {
                let out_dir = installer_work_dir().join("firmware-extracted");
                fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
                self.update_job("提取 dyld_shared_cache...", 55);
                let extracted = extract_cache_from_dmg_no_hdiutil(src, &out_dir).map_err(|e| {
                    if e.contains("no dyld shared cache") {
                        "该 .dmg 不包含 dyld_shared_cache（可能是 RamDisk 镜像）。请直接选择完整的 .ipsw 文件，或已解密的 SystemOS .dmg。".to_string()
                    } else {
                        e
                    }
                })?;
                self.push_log("info", format!("从 DMG 提取了 {} 个缓存文件", extracted.len()));
                dmg_for_setup = Some(src.to_string_lossy().into_owned());
            }
        }

        // Step 3 (「iOS 镜像」) only prepares files on this computer:
        // iOS image -> dyld_shared_cache -> ioscache + cache-data.pack.
        // Installing ioscache and then the runtime happens in step 4 (「安装环境」).
        let primary_cache = self.find_ios_cache_path().ok_or(
            "未能从 iOS 镜像中提取 dyld_shared_cache_arm64e，无法生成 ioscache；请确认选择的是 iOS 27 官方 IPSW 或已解密的 SystemOS .dmg",
        )?;
        self.update_job("正在由 iOS 镜像生成 ioscache（系统框架缓存，约 2.5 GB，首次需数分钟）...", 70);
        let cache_so = self.ensure_local_ioscache_from_cache(Path::new(&primary_cache))?;
        self.update_job("正在生成系统数据包 cache-data.pack...", 90);
        let data_pack = match self.ensure_local_data_pack(Path::new(&primary_cache)) {
            Ok(p) => Some(p),
            Err(e) => {
                self.push_log("warn", format!("生成 cache-data.pack 失败（安装环境时将跳过推送）: {e}"));
                None
            }
        };
        // Remember the SystemOS DMG & IPSW path, and extract RootFS sysroot resources (fonts/SFSymbols/UIKit).
        if let Some(ref dmg) = dmg_for_setup {
            let _ = fs::write(last_firmware_dmg_record(), dmg);
        }
        if let Some(src_path) = source_path.as_deref().map(Path::new) {
            if src_path
                .extension()
                .and_then(|s| s.to_str())
                .map(|s| s.eq_ignore_ascii_case("ipsw"))
                .unwrap_or(false)
            {
                let _ = fs::write(last_ipsw_path_record(), src_path.to_string_lossy().as_ref());
                let target_build = self.detect_guest_build().unwrap_or_else(|| "24A437".into());
                if !is_rootfs_sysroot_complete(&rootfs_sysroot_dir()) {
                    self.update_job("正在从 IPSW RootFS 提取字体、SFSymbols 与界面资源...", 93);
                    if let Err(e) = self.ensure_rootfs_sysroot_from_ipsw(src_path, &target_build) {
                        self.push_log("warn", format!("提取 IPSW RootFS 系统资源失败: {e}"));
                    }
                }
            }
        }
        let _ = target;
        self.push_log(
            "info",
            format!("iOS 镜像已处理完成：ioscache = {}；下一步在「安装环境」中先安装 ioscache，再安装运行时", cache_so.display()),
        );
        Ok(json!({
            "ok": true,
            "prepared": true,
            "cacheSo": cache_so,
            "dataPack": data_pack,
            "ipswDmg": dmg_for_setup,
        }))
    }

    /// Dedicated Step-3 download job with live progress, size, speed, path and cancellation.
    pub fn start_download_firmware(&self, options_json: &str) -> (bool, String) {
        if let Err(e) = self.try_begin_job("download-ipsw", "正在连接 Apple CDN...") {
            return (false, e);
        }
        self.download_cancel.store(false, Ordering::SeqCst);
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        let url = opts["ipswUrl"].as_str().unwrap_or("").trim().to_string();
        let filename = opts["filename"]
            .as_str()
            .filter(|s| !s.is_empty())
            .unwrap_or("iOS_Restore.ipsw")
            .to_string();
        let custom_dir = opts["downloadDir"].as_str().unwrap_or("").trim().to_string();
        let force_redownload = opts["forceRedownload"].as_bool().unwrap_or(false);
        if url.is_empty() {
            self.finish_job(false, "下载参数缺失", Some("未提供镜像下载地址".into()), None);
            return (false, "未提供镜像下载地址".into());
        }
        spawn_guarded_job(move |me| {
            let dl_dir = if !custom_dir.is_empty() {
                PathBuf::from(&custom_dir)
            } else {
                installer_work_dir().join("downloads")
            };
            if let Err(e) = fs::create_dir_all(&dl_dir) {
                me.finish_job(false, "创建下载目录失败", Some(e.to_string()), None);
                return;
            }
            let dest = dl_dir.join(&filename);
            let partial = dest.with_extension("ipsw.partial");
            if force_redownload {
                if dest.is_file() {
                    let _ = fs::remove_file(&dest);
                }
                if partial.is_file() {
                    let _ = fs::remove_file(&partial);
                }
                me.push_log("info", format!("已清理旧镜像，准备重新下载: {}", dest.display()));
            }
            if dest.is_file() {
                let sz = fs::metadata(&dest).map(|m| m.len()).unwrap_or(0);
                me.update_download_progress("正在校验本地镜像完整性 (CRC32)...", sz, sz, 0, &dest);
                me.push_log("info", format!("正在校验本地已下载镜像完整性: {}", dest.display()));
                match verify_ipsw_integrity(&dest) {
                    Ok(()) => {
                        me.update_download_progress(format!("已下载 {filename}（校验通过）"), sz, sz, 0, &dest);
                        me.push_log("info", format!("复用已下载镜像（CRC32 完整性校验通过）: {}", dest.display()));
                        me.finish_job(
                            true,
                            "镜像已就绪（校验通过）",
                            None,
                            Some(json!({ "ok": true, "downloadedPath": dest, "totalBytes": sz, "verified": true })),
                        );
                        return;
                    }
                    Err(e) => {
                        me.push_log("warn", format!("本地镜像完整性校验失败，将自动删除并重新下载: {e}"));
                        let _ = fs::remove_file(&dest);
                        let _ = fs::remove_file(&partial);
                    }
                }
            }
            me.push_log("info", format!("开始下载 {url} -> {}", dest.display()));
            match me.download_file_streaming(&url, &dest) {
                Ok(total) => {
                    me.update_download_progress("下载完成，正在校验镜像完整性 (CRC32)...", total, total, 0, &dest);
                    me.push_log("info", format!("下载完成 ({total} bytes)，正在校验 IPSW 完整性 (CRC32)..."));
                    match verify_ipsw_integrity(&dest) {
                        Ok(()) => {
                            me.push_log("info", format!("IPSW 完整性校验通过: {}", dest.display()));
                            me.finish_job(
                                true,
                                "下载并校验完成",
                                None,
                                Some(json!({ "ok": true, "downloadedPath": dest, "totalBytes": total, "verified": true })),
                            );
                        }
                        Err(e) => {
                            let _ = fs::remove_file(&dest);
                            let msg = format!("{e}；已自动删除损坏文件，请点击「重新下载」。");
                            me.push_log("error", &msg);
                            me.finish_job(false, "完整性校验失败", Some(msg), None);
                        }
                    }
                }
                Err(e) if e == "CANCELLED" => {
                    me.push_log("warn", "已取消下载（断点已保留，下次可继续下载）");
                    me.finish_job(false, "已取消下载", Some("已取消下载".into()), None);
                }
                Err(e) => {
                    me.push_log("error", format!("下载失败: {e}"));
                    me.finish_job(false, "下载失败", Some(e), None);
                }
            }
        });
        (true, "已开始下载 iOS 镜像".into())
    }

    pub fn delete_downloaded_firmware(&self, options_json: &str) -> (bool, String) {
        {
            let st = self.job.lock().unwrap();
            if st.running && st.kind == "download-ipsw" {
                return (false, "当前正在下载镜像，请先取消下载后再删除".into());
            }
        }
        let opts: Value = serde_json::from_str(options_json).unwrap_or_else(|_| json!({}));
        let explicit_path = opts["path"].as_str().unwrap_or("").trim();
        let dest = if !explicit_path.is_empty() {
            PathBuf::from(explicit_path)
        } else {
            let filename = opts["filename"].as_str().unwrap_or("").trim();
            if filename.is_empty() {
                return (false, "未指定要删除的镜像文件名".into());
            }
            let custom_dir = opts["downloadDir"].as_str().unwrap_or("").trim();
            let dl_dir = if !custom_dir.is_empty() {
                PathBuf::from(custom_dir)
            } else {
                installer_work_dir().join("downloads")
            };
            dl_dir.join(filename)
        };
        let partial = dest.with_extension("ipsw.partial");
        let mut removed_any = false;
        if dest.is_file() {
            if let Err(e) = fs::remove_file(&dest) {
                return (false, format!("删除本地镜像失败: {e}"));
            }
            removed_any = true;
        }
        if partial.is_file() {
            if let Err(e) = fs::remove_file(&partial) {
                return (false, format!("删除断点文件失败: {e}"));
            }
            removed_any = true;
        }
        if let Ok(saved) = fs::read_to_string(last_ipsw_path_record()) {
            if Path::new(saved.trim()) == dest {
                let _ = fs::remove_file(last_ipsw_path_record());
            }
        }
        if removed_any {
            self.push_log("info", format!("已删除本地镜像及断点文件: {}", dest.display()));
            (true, "已删除本地镜像".into())
        } else {
            (true, "本地镜像已清理".into())
        }
    }

    pub fn cancel_download(&self) -> (bool, String) {
        self.download_cancel.store(true, Ordering::SeqCst);
        (true, "正在取消下载...".into())
    }

    fn download_file_streaming(&self, url: &str, dest: &Path) -> std::result::Result<u64, String> {
        use std::io::{Read as _, Write as _};
        let partial = dest.with_extension("ipsw.partial");
        let existing = fs::metadata(&partial).map(|m| m.len()).unwrap_or(0);

        let tls = ureq::tls::TlsConfig::builder()
            .provider(ureq::tls::TlsProvider::NativeTls)
            .root_certs(ureq::tls::RootCerts::PlatformVerifier)
            .build();
        let agent: ureq::Agent = ureq::Agent::config_builder().tls_config(tls).build().into();

        let mut req = agent.get(url);
        if existing > 0 {
            req = req.header("Range", &format!("bytes={existing}-"));
        }
        let resp = req.call().map_err(|e| format!("连接下载服务器失败: {e}"))?;
        let status = resp.status().as_u16();
        let (mut downloaded, total, append) = if status == 206 {
            let total = resp
                .headers()
                .get("content-range")
                .and_then(|v| v.to_str().ok())
                .and_then(|s| s.rsplit('/').next())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
            (existing, total, true)
        } else {
            let total = resp
                .headers()
                .get("content-length")
                .and_then(|v| v.to_str().ok())
                .and_then(|n| n.parse::<u64>().ok())
                .unwrap_or(0);
            (0u64, total, false)
        };

        let mut file = if append {
            fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&partial)
                .map_err(|e| format!("打开续传文件失败: {e}"))?
        } else {
            fs::File::create(&partial).map_err(|e| format!("创建下载文件失败: {e}"))?
        };

        let fname = dest
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("iOS 镜像");
        let stage_label = format!("正在下载 {fname}...");
        self.update_download_progress(&stage_label, downloaded, total, 0, dest);

        let mut reader = resp.into_body().into_reader();
        let mut buf = vec![0u8; 64 * 1024];
        let mut last_tick = std::time::Instant::now();
        let mut bytes_since_tick = 0u64;
        let mut smoothed_speed = 0u64;

        loop {
            if self.download_cancel.load(Ordering::Relaxed) {
                let _ = file.flush();
                return Err("CANCELLED".into());
            }
            let n = reader
                .read(&mut buf)
                .map_err(|e| format!("网络读取中断（断点已保留，可重试续传）: {e}"))?;
            if n == 0 {
                break;
            }
            file.write_all(&buf[..n])
                .map_err(|e| format!("写入本地磁盘失败: {e}"))?;
            downloaded += n as u64;
            bytes_since_tick += n as u64;

            let dt = last_tick.elapsed().as_secs_f64();
            if dt >= 0.25 {
                let inst_speed = (bytes_since_tick as f64 / dt) as u64;
                smoothed_speed = if smoothed_speed == 0 {
                    inst_speed
                } else {
                    (smoothed_speed * 3 + inst_speed) / 4
                };
                self.update_download_progress(&stage_label, downloaded, total, smoothed_speed, dest);
                last_tick = std::time::Instant::now();
                bytes_since_tick = 0;
            }
        }

        file.flush().map_err(|e| format!("刷盘失败: {e}"))?;
        drop(file);
        if total > 0 && downloaded < total {
            return Err(format!(
                "下载未完成（已接收 {downloaded} / {total} 字节），请点击继续下载"
            ));
        }
        fs::rename(&partial, dest).map_err(|e| format!("保存下载文件失败: {e}"))?;
        let final_total = total.max(downloaded);
        self.update_download_progress("下载完成", final_total, final_total, 0, dest);
        Ok(final_total)
    }

    fn download_file_with_curl(&self, url: &str, dest: &Path) -> std::result::Result<(), String> {
        self.download_file_streaming(url, dest).map(|_| ())
    }
}

/// Run a background job thread with a panic catch-all so an unexpected panic
/// never leaves `job.running == true` frozen forever in the UI.
fn spawn_guarded_job<F>(f: F)
where
    F: FnOnce(&'static InstallerBackend) + Send + 'static,
{
    std::thread::spawn(move || {
        let b = InstallerBackend::global();
        if let Err(payload) = std::panic::catch_unwind(std::panic::AssertUnwindSafe(|| f(b))) {
            let msg = if let Some(s) = payload.downcast_ref::<&str>() {
                (*s).to_string()
            } else if let Some(s) = payload.downcast_ref::<String>() {
                s.clone()
            } else {
                "未知内部错误 (thread panicked)".to_string()
            };
            b.push_log("error", format!("后台任务异常终止: {msg}"));
            b.finish_job(false, "后台任务异常中断", Some(msg), None);
        }
    });
}

fn parse_df_k_available_bytes(out: &str) -> Option<u64> {
    // Handles both single-line (`Filesystem 1K-blocks Used Available Use% Mounted`)
    // and wrapped two-line `df -k` output.
    for line in out.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 4 {
            if let Ok(kb) = cols[3].parse::<u64>() {
                return Some(kb.saturating_mul(1024));
            }
            if let Ok(kb) = cols[2].parse::<u64>() {
                return Some(kb.saturating_mul(1024));
            }
        }
    }
    None
}

fn format_hdc_install_error(prefix: &str, raw: &str) -> String {
    let trimmed = raw.trim();
    let lower = trimmed.to_ascii_lowercase();
    if trimmed.contains("9568288")
        || lower.contains("insufficient disk memory")
        || lower.contains("no space left")
    {
        return format!(
            "设备存储空间不足（code:9568288）：无法完成安装。请先清理设备存储空间，或如使用模拟器请在 DevEco Device Manager 中调大磁盘容量后重试。\n原始信息：{trimmed}"
        );
    }
    format!("{prefix}: {trimmed}")
}

/// Inputs for deciding which base packages one `hdc install` batch must contain.
#[derive(Clone, Copy, Debug, Default)]
struct BaseInstallInputs {
    force_reinstall: bool,
    reinstall_clean: bool,
    upgrade_ioscache_only: bool,
    explicit_cache_so: bool,
    signature_mismatch: bool,
    runtime_update_available: bool,
    ioscache_update_available: bool,
    launcher_installed: bool,
    runtime_installed: bool,
    ioscache_installed: bool,
    local_ioscache_available: bool,
}

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
struct BaseInstallPlan {
    install_ioscache: bool,
    install_runtime: bool,
}

const IOSCACHE_FIRST_ERROR: &str = "需要先安装 ioscache：它由 iOS 镜像转换生成，是基础运行时（harmonios / hmruntime）的前置依赖。请在「iOS 镜像」步骤选择或下载镜像，安装器会先生成 ioscache，再与运行时一起安装到手机。";

/// `harmonios` (HAP) and `hmruntime` (HSP) both depend on the `ioscache` shared
/// module, which is generated from the user's iOS image. The device rejects them
/// with code:9568305 unless ioscache is already installed (same signature) or is
/// part of the same install batch. This fails fast — before any uninstall — when
/// ioscache would be required but has not been generated locally yet.
fn plan_base_install(i: &BaseInstallInputs) -> std::result::Result<BaseInstallPlan, String> {
    let install_runtime = !i.upgrade_ioscache_only
        && (i.force_reinstall
            || i.reinstall_clean
            || i.signature_mismatch
            || i.runtime_update_available
            || !i.launcher_installed
            || !i.runtime_installed);
    // After a clean uninstall or with a different signature, the device copy of
    // ioscache can no longer satisfy the dependency.
    let device_ioscache_usable =
        i.ioscache_installed && !i.reinstall_clean && !i.signature_mismatch;
    let ioscache_required = i.upgrade_ioscache_only || !device_ioscache_usable;
    if ioscache_required && !i.local_ioscache_available {
        return Err(IOSCACHE_FIRST_ERROR.into());
    }
    let install_ioscache = i.local_ioscache_available
        && (ioscache_required || i.ioscache_update_available || i.explicit_cache_so);
    Ok(BaseInstallPlan {
        install_ioscache,
        install_runtime,
    })
}

struct ParsedBmDump {
    version_code: Option<u32>,
    version_name: Option<String>,
    fingerprint: Option<String>,
    modules: Vec<String>,
    module_builds: HashMap<String, ModuleBuildInfo>,
    guests: Vec<InstalledGuestApp>,
}

fn parse_bm_dump(raw: &str) -> Option<ParsedBmDump> {
    let start = raw.find('{')?;
    let val: Value = serde_json::from_str(&raw[start..]).ok()?;
    let version_code = val["applicationInfo"]["versionCode"]
        .as_u64()
        .or_else(|| val["versionCode"].as_u64())
        .map(|v| v as u32);
    let version_name = val["applicationInfo"]["versionName"]
        .as_str()
        .or_else(|| val["versionName"].as_str())
        .map(str::to_string);
    let fingerprint = val["applicationInfo"]["fingerprint"]
        .as_str()
        .or_else(|| val["signatureInfo"]["fingerprint"].as_str())
        .map(|s| s.trim().to_ascii_uppercase())
        .filter(|s| !s.is_empty());
    let mut modules = Vec::new();
    let mut module_builds = HashMap::new();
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
                    match meta["name"].as_str() {
                        Some("harmonios.guest") => {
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
                        Some("harmonios.build") => {
                            if let Some(v) = meta["value"].as_str() {
                                if let Ok(b) = serde_json::from_str::<ModuleBuildInfo>(v) {
                                    module_builds.insert(mod_name.clone(), b);
                                }
                            }
                        }
                        _ => {}
                    }
                }
            }
        }
    }
    Some(ParsedBmDump {
        version_code,
        version_name,
        fingerprint,
        modules,
        module_builds,
        guests,
    })
}

fn compare_module_version(
    module: &str,
    installed: bool,
    device_app_vc: Option<u32>,
    device_app_vname: &str,
    device_meta: Option<&ModuleBuildInfo>,
    bundled_meta: Option<&ModuleBuildInfo>,
) -> ModuleVersionStatus {
    let dev_vc = device_meta.map(|m| m.version_code).or(device_app_vc);
    let dev_vname = device_meta
        .map(|m| m.version_name.clone())
        .filter(|s| !s.is_empty())
        .unwrap_or_else(|| device_app_vname.to_string());
    let dev_hash = device_meta
        .map(|m| m.payload_sha256.clone())
        .unwrap_or_default();
    let bun_vc = bundled_meta.map(|m| m.version_code);
    let bun_vname = bundled_meta
        .map(|m| m.version_name.clone())
        .unwrap_or_default();
    let bun_hash = bundled_meta
        .map(|m| m.payload_sha256.clone())
        .unwrap_or_default();

    let short_h = |h: &str| -> String { h[..h.len().min(8)].to_string() };

    if !installed {
        return ModuleVersionStatus {
            module: module.into(),
            installed: false,
            device_version_code: None,
            bundled_version_code: bun_vc,
            device_version_name: String::new(),
            bundled_version_name: bun_vname,
            device_build_hash: String::new(),
            bundled_build_hash: bun_hash,
            update_available: false,
            reason: "尚未安装".into(),
        };
    }

    let (update_available, reason) = match (dev_vc, bun_vc) {
        (Some(d), Some(b)) if b > d => (true, format!("版本号可升级：v{d} → v{b}")),
        (Some(d), Some(b)) if b < d => (
            false,
            format!("手机版本 (v{d}) 高于当前安装包 (v{b})"),
        ),
        (_, Some(b)) => {
            if !bun_hash.is_empty() && !dev_hash.eq_ignore_ascii_case(&bun_hash) {
                if dev_hash.is_empty() {
                    (
                        true,
                        format!("手机为旧构建（无版本指纹），安装包内置新版 ({})", short_h(&bun_hash)),
                    )
                } else {
                    (
                        true,
                        format!(
                            "内容已更新：{} → {}",
                            short_h(&dev_hash),
                            short_h(&bun_hash)
                        ),
                    )
                }
            } else if !bun_hash.is_empty() {
                (false, format!("已是最新（v{b} · {}）", short_h(&bun_hash)))
            } else {
                (false, format!("已安装（v{b}）"))
            }
        }
        (Some(d), None) => (false, format!("已安装（v{d}）")),
        (None, None) => (false, "已安装".into()),
    };

    ModuleVersionStatus {
        module: module.into(),
        installed: true,
        device_version_code: dev_vc,
        bundled_version_code: bun_vc,
        device_version_name: dev_vname,
        bundled_version_name: bun_vname,
        device_build_hash: dev_hash,
        bundled_build_hash: bun_hash,
        update_available,
        reason,
    }
}

fn is_sign_inconsistent_error(err: &str) -> bool {
    err.contains("9568332") || err.to_ascii_lowercase().contains("sign info inconsistent")
}

fn short_fp(fp: &str) -> String {
    if fp.len() <= 16 {
        fp.to_string()
    } else {
        format!("{}...{}", &fp[..8], &fp[fp.len() - 6..])
    }
}

/// Compute uppercase SHA-256 fingerprint of the leaf X.509 certificate in a `.cer` PEM chain
/// (matches `bm dump`'s `applicationInfo.fingerprint` on HarmonyOS).
fn cert_leaf_sha256(cer_path: &Path) -> Option<String> {
    let pem = fs::read_to_string(cer_path).ok()?;
    let ders = decode_pem_certificates(&pem);
    let leaf = ders.last()?;
    let digest = Sha256::digest(leaf);
    Some(
        digest
            .iter()
            .map(|b| format!("{b:02X}"))
            .collect::<String>(),
    )
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
struct ArchivedSigningRecord {
    id: String,
    name: String,
    source: String,
    bundle_name: String,
    fingerprint: String,
    keystore_file: String,
    keystore_pwd: String,
    key_alias: String,
    key_pwd: String,
    app_cert_file: String,
    profile_file: String,
}

fn archive_signing_profile(
    signing_dir: &Path,
    cfg: &SavedSigningConfig,
    source: &str,
    custom_name: Option<&str>,
) -> std::result::Result<(), String> {
    let ks = Path::new(&cfg.keystore_file);
    let cer = Path::new(&cfg.app_cert_file);
    let p7b = Path::new(&cfg.profile_file);
    if !ks.is_file() || !cer.is_file() || !p7b.is_file() {
        return Ok(());
    }
    let fp = cert_leaf_sha256(cer).unwrap_or_else(|| "UNKNOWN".into());
    let fp_short = &fp[..fp.len().min(12)];
    let id = format!("saved_{}", fp_short.to_ascii_lowercase());
    let archive_dir = signing_dir.join("archive").join(fp_short);
    fs::create_dir_all(&archive_dir).map_err(|e| e.to_string())?;

    let dst_ks = archive_dir.join("cert.p12");
    let dst_cer = archive_dir.join("cert.cer");
    let dst_p7b = archive_dir.join("cert.p7b");
    if ks != dst_ks {
        let _ = fs::copy(ks, &dst_ks);
    }
    if cer != dst_cer {
        let _ = fs::copy(cer, &dst_cer);
    }
    if p7b != dst_p7b {
        let _ = fs::copy(p7b, &dst_p7b);
    }

    let index_path = signing_dir.join("profiles.json");
    let mut records: Vec<ArchivedSigningRecord> = fs::read_to_string(&index_path)
        .ok()
        .and_then(|s| serde_json::from_str(&s).ok())
        .unwrap_or_default();
    records.retain(|r| r.id != id);
    let display_name = custom_name
        .map(str::to_string)
        .unwrap_or_else(|| format!("{source} ({})", cfg.bundle_name));
    records.insert(
        0,
        ArchivedSigningRecord {
            id,
            name: display_name,
            source: source.into(),
            bundle_name: cfg.bundle_name.clone(),
            fingerprint: fp,
            keystore_file: dst_ks.to_string_lossy().into_owned(),
            keystore_pwd: cfg.keystore_pwd.clone(),
            key_alias: cfg.key_alias.clone(),
            key_pwd: cfg.key_pwd.clone(),
            app_cert_file: dst_cer.to_string_lossy().into_owned(),
            profile_file: dst_p7b.to_string_lossy().into_owned(),
        },
    );
    let bytes = serde_json::to_vec_pretty(&records).map_err(|e| e.to_string())?;
    fs::write(&index_path, bytes).map_err(|e| e.to_string())?;
    Ok(())
}

fn discover_signing_profiles(
    signing_dir: &Path,
    active: &SavedSigningConfig,
    workspace_root: Option<&Path>,
    udid: Option<&str>,
    device_fp: Option<&str>,
) -> Vec<SigningProfileItem> {
    let mut out: Vec<SigningProfileItem> = Vec::new();
    let active_fp = if !active.app_cert_file.is_empty() {
        cert_leaf_sha256(Path::new(&active.app_cert_file)).unwrap_or_default()
    } else {
        String::new()
    };

    let mut push_unique = |mut item: SigningProfileItem| {
        if item.keystore_file.is_empty()
            || item.app_cert_file.is_empty()
            || item.profile_file.is_empty()
        {
            return;
        }
        if !Path::new(&item.keystore_file).is_file()
            || !Path::new(&item.app_cert_file).is_file()
            || !Path::new(&item.profile_file).is_file()
        {
            return;
        }
        if item.fingerprint.is_empty() {
            item.fingerprint = cert_leaf_sha256(Path::new(&item.app_cert_file)).unwrap_or_default();
        }
        if let Ok(info) = inspect_p7b_profile(Path::new(&item.profile_file), udid) {
            if item.bundle_name.is_empty() && !info.bundle_name.is_empty() {
                item.bundle_name = info.bundle_name;
            }
            item.device_authorized = info.device_authorized;
        }
        item.needs_password =
            item.password_is_deveco_encrypted || item.keystore_pwd.trim().is_empty();
        item.matches_device = device_fp.is_some_and(|dfp| {
            !dfp.is_empty() && item.fingerprint.eq_ignore_ascii_case(dfp)
        });
        item.active = (!active_fp.is_empty() && item.fingerprint.eq_ignore_ascii_case(&active_fp))
            || (item.keystore_file == active.keystore_file
                && item.app_cert_file == active.app_cert_file);

        // Deduplicate by fingerprint (keep the entry that has plaintext password!)
        if let Some(existing) = out.iter_mut().find(|e| {
            !item.fingerprint.is_empty() && e.fingerprint.eq_ignore_ascii_case(&item.fingerprint)
        }) {
            if existing.needs_password && !item.needs_password {
                *existing = item;
            } else if item.active {
                existing.active = true;
            }
            return;
        }
        out.push(item);
    };

    // 1. Saved & archived Harmonios Installer presets
    let index_path = signing_dir.join("profiles.json");
    if let Ok(raw) = fs::read_to_string(&index_path) {
        if let Ok(records) = serde_json::from_str::<Vec<ArchivedSigningRecord>>(&raw) {
            for r in records {
                let enc = is_deveco_encrypted_password(&r.keystore_pwd);
                push_unique(SigningProfileItem {
                    id: r.id,
                    name: r.name,
                    source: r.source,
                    bundle_name: r.bundle_name,
                    fingerprint: r.fingerprint,
                    keystore_file: r.keystore_file,
                    keystore_pwd: if enc { String::new() } else { r.keystore_pwd },
                    key_alias: r.key_alias,
                    key_pwd: if enc { String::new() } else { r.key_pwd },
                    app_cert_file: r.app_cert_file,
                    profile_file: r.profile_file,
                    password_is_deveco_encrypted: enc,
                    needs_password: false,
                    active: false,
                    matches_device: false,
                    device_authorized: None,
                });
            }
        }
    }

    // 2. Current active config (if not already archived)
    if !active.keystore_file.is_empty()
        && !active.app_cert_file.is_empty()
        && !active.profile_file.is_empty()
    {
        push_unique(SigningProfileItem {
            id: format!(
                "active_{}",
                if active_fp.is_empty() {
                    "current".into()
                } else {
                    active_fp[..active_fp.len().min(12)].to_ascii_lowercase()
                }
            ),
            name: format!("当前证书 ({})", active.bundle_name),
            source: "当前配置".into(),
            bundle_name: active.bundle_name.clone(),
            fingerprint: active_fp.clone(),
            keystore_file: active.keystore_file.clone(),
            keystore_pwd: active.keystore_pwd.clone(),
            key_alias: active.key_alias.clone(),
            key_pwd: active.key_pwd.clone(),
            app_cert_file: active.app_cert_file.clone(),
            profile_file: active.profile_file.clone(),
            password_is_deveco_encrypted: active.password_is_deveco_encrypted,
            needs_password: false,
            active: true,
            matches_device: false,
            device_authorized: None,
        });
    }

    // 3. Workspace DevEco build-profile.json5
    if let Some(ws) = workspace_root {
        if let Some(dev_cfg) = load_deveco_signing_config(ws) {
            push_unique(SigningProfileItem {
                id: "deveco_workspace".into(),
                name: format!("DevEco 工程证书 ({})", dev_cfg.bundle_name),
                source: "DevEco Studio".into(),
                bundle_name: dev_cfg.bundle_name,
                fingerprint: String::new(),
                keystore_file: dev_cfg.keystore_file,
                keystore_pwd: String::new(),
                key_alias: dev_cfg.key_alias,
                key_pwd: String::new(),
                app_cert_file: dev_cfg.app_cert_file,
                profile_file: dev_cfg.profile_file,
                password_is_deveco_encrypted: dev_cfg.password_is_deveco_encrypted,
                needs_password: true,
                active: false,
                matches_device: false,
                device_authorized: None,
            });
        }
    }

    // 4. Auto-discover DevEco Studio certificates under ~/.ohos/config/
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        let ohos_cfg = PathBuf::from(home).join(".ohos/config");
        if let Ok(rd) = fs::read_dir(&ohos_cfg) {
            let mut entries: Vec<PathBuf> = rd.flatten().map(|e| e.path()).collect();
            entries.sort();
            for cer in entries.iter().filter(|p| {
                p.extension()
                    .and_then(|e| e.to_str())
                    .is_some_and(|e| e.eq_ignore_ascii_case("cer"))
            }) {
                let stem = cer
                    .file_stem()
                    .map(|s| s.to_string_lossy().into_owned())
                    .unwrap_or_default();
                let p12 = cer.with_extension("p12");
                let p7b = cer.with_extension("p7b");
                if p12.is_file() && p7b.is_file() {
                    let fp = cert_leaf_sha256(cer).unwrap_or_default();
                    let label = stem
                        .strip_prefix("default_")
                        .and_then(|s| s.split('_').next())
                        .unwrap_or(&stem);
                    push_unique(SigningProfileItem {
                        id: format!(
                            "deveco_{}",
                            if fp.is_empty() {
                                stem.clone()
                            } else {
                                fp[..fp.len().min(12)].to_ascii_lowercase()
                            }
                        ),
                        name: format!("DevEco 证书 ({label})"),
                        source: "DevEco Studio".into(),
                        bundle_name: String::new(),
                        fingerprint: fp,
                        keystore_file: p12.to_string_lossy().into_owned(),
                        keystore_pwd: String::new(),
                        key_alias: "debugKey".into(),
                        key_pwd: String::new(),
                        app_cert_file: cer.to_string_lossy().into_owned(),
                        profile_file: p7b.to_string_lossy().into_owned(),
                        password_is_deveco_encrypted: true,
                        needs_password: true,
                        active: false,
                        matches_device: false,
                        device_authorized: None,
                    });
                }
            }
        }
    }

    // Sort: matching connected device FIRST, then active, then ready (no password needed), then name
    out.sort_by(|a, b| {
        b.matches_device
            .cmp(&a.matches_device)
            .then_with(|| b.active.cmp(&a.active))
            .then_with(|| a.needs_password.cmp(&b.needs_password))
            .then_with(|| a.name.cmp(&b.name))
    });
    out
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

#[cfg(target_os = "windows")]
fn windows_shell_open(target: &str) -> std::result::Result<(), String> {
    use std::ffi::OsStr;
    use std::os::windows::ffi::OsStrExt;

    #[link(name = "shell32")]
    unsafe extern "system" {
        fn ShellExecuteW(
            hwnd: *mut std::ffi::c_void,
            lp_operation: *const u16,
            lp_file: *const u16,
            lp_parameters: *const u16,
            lp_directory: *const u16,
            n_show_cmd: i32,
        ) -> isize;
    }

    fn to_wide(s: &str) -> Vec<u16> {
        OsStr::new(s).encode_wide().chain(std::iter::once(0)).collect()
    }

    let op = to_wide("open");
    let file = to_wide(target);
    // SW_SHOWNORMAL = 1
    let rc = unsafe {
        ShellExecuteW(
            std::ptr::null_mut(),
            op.as_ptr(),
            file.as_ptr(),
            std::ptr::null(),
            std::ptr::null(),
            1,
        )
    };
    if rc > 32 {
        Ok(())
    } else {
        Err(format!("ShellExecuteW failed with code {rc}"))
    }
}

pub fn normalize_dropped_path(raw: &str) -> String {
    let trimmed = raw.trim().trim_matches('"').trim_matches('\'');
    let stripped = trimmed
        .strip_prefix("file://localhost")
        .or_else(|| trimmed.strip_prefix("file://"))
        .unwrap_or(trimmed);
    let mut decoded = percent_decode(stripped);
    // Windows file URIs (`file:///D:/Backup/App.ipa`) decode with a leading `/`;
    // strip it before a drive letter (`X:`) so Windows APIs can open the path.
    let b = decoded.as_bytes();
    if b.len() >= 3 && b[0] == b'/' && b[1].is_ascii_alphabetic() && b[2] == b':' {
        decoded.remove(0);
    }
    if decoded.len() > 1 {
        decoded.trim_end_matches('/').to_string()
    } else {
        decoded
    }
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

fn parse_remote_ls_exists(out: &str, remote: &str) -> bool {
    if out.contains("[Fail]")
        || out.contains("Permission denied")
        || out.contains("Invalid bundle")
    {
        return false;
    }
    let expected = remote.trim().trim_start_matches('/');
    if expected.is_empty() {
        return false;
    }
    out.lines().any(|line| {
        let trimmed = line.trim();
        !trimmed.is_empty()
            && !trimmed.starts_with("ls:")
            && !trimmed.contains("No such file or directory")
            && trimmed.trim_start_matches('/') == expected
    })
}

fn decode_pem_certificates(pem: &str) -> Vec<Vec<u8>> {
    let mut ders = Vec::new();
    for chunk in pem.split("-----BEGIN CERTIFICATE-----").skip(1) {
        let Some((body, _)) = chunk.split_once("-----END CERTIFICATE-----") else {
            continue;
        };
        let b64: String = body.chars().filter(|c| !c.is_whitespace()).collect();
        if let Some(bytes) = decode_base64(&b64) {
            ders.push(bytes);
        }
    }
    ders
}

fn decode_base64(input: &str) -> Option<Vec<u8>> {
    let mut out = Vec::with_capacity((input.len() * 3) / 4);
    let mut buf = 0u32;
    let mut bits = 0u32;
    for b in input.bytes() {
        let v = match b {
            b'A'..=b'Z' => (b - b'A') as u32,
            b'a'..=b'z' => (b - b'a' + 26) as u32,
            b'0'..=b'9' => (b - b'0' + 52) as u32,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => return None,
        };
        buf = (buf << 6) | v;
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xFF) as u8);
        }
    }
    Some(out)
}

/// Verify that the `.p12` keystore password/alias works and its public key matches a certificate
/// inside the Huawei AGC `.cer` file. Catches stale `.cer`/`.p12` mismatches immediately.
fn verify_p12_matches_cer(
    _java_bin: Option<&str>,
    keystore: &Path,
    alias: &str,
    password: &str,
    cer_path: &Path,
) -> std::result::Result<(), String> {
    if !keystore.is_file() {
        return Err(format!("找不到密钥库文件: {}", keystore.display()));
    }
    if !cer_path.is_file() {
        return Err(format!("找不到调试证书文件: {}", cer_path.display()));
    }
    let alias = if alias.trim().is_empty() {
        detect_p12_alias(None, keystore, password).ok_or("密钥库 (.p12) 密码错误，请重新输入。")?
    } else {
        alias.trim().to_string()
    };
    crate::native_sign::verify_keystore_matches_cert(keystore, &alias, password, "", cer_path)
}

fn detect_p12_alias(_java_bin: Option<&str>, keystore: &Path, password: &str) -> Option<String> {
    let bytes = fs::read(keystore).ok()?;
    match crate::hapsigner::SigningKey::from_keystore(&bytes, password, "\u{0}__harmonios_probe__", password) {
        Err(crate::hapsigner::SignError::KeyAliasNotFound { available, .. }) => available.into_iter().next(),
        _ => None,
    }
}

fn last_firmware_dmg_record() -> PathBuf {
    installer_work_dir().join("firmware-extracted/last-systemos-dmg.txt")
}

fn last_ipsw_path_record() -> PathBuf {
    installer_work_dir().join("firmware-extracted/last-ipsw-path.txt")
}

fn rootfs_sysroot_dir() -> PathBuf {
    installer_work_dir().join("rootfs-sysroot")
}

fn is_rootfs_sysroot_complete(dir: &Path) -> bool {
    [
        "System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
        "System/Library/PrivateFrameworks/FontServices.framework/FontAssetInfo.plist",
        "System/Library/Fonts/CoreAddition/AppleColorEmoji-160px.ttc",
        "System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist",
        "System/Library/PrivateFrameworks/CoreUI.framework/Info.plist",
    ]
    .iter()
    .all(|rel| dir.join(rel).is_file())
}

fn default_installer_work_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".harmonios-installer")
}

fn installer_bootstrap_config_path() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".harmonios-installer-config.json")
}

static WORK_DIR_STATE: OnceLock<RwLock<PathBuf>> = OnceLock::new();

fn installer_work_dir() -> PathBuf {
    let lock = WORK_DIR_STATE.get_or_init(|| {
        let configured = fs::read_to_string(installer_bootstrap_config_path())
            .ok()
            .and_then(|s| serde_json::from_str::<Value>(&s).ok())
            .and_then(|v| v["dataDir"].as_str().map(|s| s.trim().to_string()))
            .filter(|s| !s.is_empty())
            .map(PathBuf::from);
        RwLock::new(configured.unwrap_or_else(default_installer_work_dir))
    });
    lock.read().unwrap().clone()
}

fn persist_data_dir(new_dir: &Path) -> std::result::Result<(), String> {
    let cfg_path = installer_bootstrap_config_path();
    let payload = json!({ "dataDir": new_dir.to_string_lossy() });
    let text = serde_json::to_string_pretty(&payload).map_err(|e| e.to_string())?;
    fs::write(&cfg_path, text).map_err(|e| format!("写入数据目录配置失败: {e}"))?;
    let lock = WORK_DIR_STATE.get_or_init(|| RwLock::new(new_dir.to_path_buf()));
    *lock.write().unwrap() = new_dir.to_path_buf();
    Ok(())
}

fn normalize_path_for_compare(p: &Path) -> PathBuf {
    if let Ok(c) = p.canonicalize() {
        return c;
    }
    let mut suffix = Vec::new();
    let mut cur = p.to_path_buf();
    while !cur.exists() {
        if let Some(name) = cur.file_name() {
            suffix.push(name.to_os_string());
        }
        if !cur.pop() {
            return p.to_path_buf();
        }
    }
    let mut base = cur.canonicalize().unwrap_or(cur);
    for seg in suffix.into_iter().rev() {
        base.push(seg);
    }
    base
}

fn is_same_or_nested_dir(a: &Path, b: &Path) -> bool {
    let na = normalize_path_for_compare(a);
    let nb = normalize_path_for_compare(b);
    na == nb || nb.starts_with(&na) || na.starts_with(&nb)
}

fn dir_usage_stats(dir: &Path) -> (u64, usize) {
    fn walk(p: &Path, bytes: &mut u64, files: &mut usize) {
        let Ok(rd) = fs::read_dir(p) else {
            return;
        };
        for entry in rd.flatten() {
            let path = entry.path();
            let Ok(meta) = fs::symlink_metadata(&path) else {
                continue;
            };
            if meta.file_type().is_symlink() {
                continue;
            }
            if meta.is_dir() {
                walk(&path, bytes, files);
            } else if meta.is_file() {
                *bytes = bytes.saturating_add(meta.len());
                *files += 1;
            }
        }
    }
    if !dir.is_dir() {
        return (0, 0);
    }
    let mut bytes = 0u64;
    let mut files = 0usize;
    walk(dir, &mut bytes, &mut files);
    (bytes, files)
}

fn copy_file_with_progress(
    src: &Path,
    dst: &Path,
    on_bytes: &mut dyn FnMut(u64),
) -> std::result::Result<(), String> {
    use std::io::{Read as _, Write as _};
    if let Some(parent) = dst.parent() {
        fs::create_dir_all(parent).map_err(|e| e.to_string())?;
    }
    let mut reader = fs::File::open(src).map_err(|e| format!("读取 {} 失败: {e}", src.display()))?;
    let mut writer =
        fs::File::create(dst).map_err(|e| format!("写入 {} 失败: {e}", dst.display()))?;
    let mut buf = vec![0u8; 4 * 1024 * 1024];
    loop {
        let n = reader
            .read(&mut buf)
            .map_err(|e| format!("读取 {} 失败: {e}", src.display()))?;
        if n == 0 {
            break;
        }
        writer
            .write_all(&buf[..n])
            .map_err(|e| format!("写入 {} 失败: {e}", dst.display()))?;
        on_bytes(n as u64);
    }
    writer.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn copy_dir_recursive_with_progress(
    src: &Path,
    dst: &Path,
    on_bytes: &mut dyn FnMut(u64),
) -> std::result::Result<usize, String> {
    fs::create_dir_all(dst).map_err(|e| format!("创建目录 {} 失败: {e}", dst.display()))?;
    let mut count = 0usize;
    let rd = fs::read_dir(src).map_err(|e| format!("读取目录 {} 失败: {e}", src.display()))?;
    for entry in rd {
        let entry = entry.map_err(|e| e.to_string())?;
        let sp = entry.path();
        let dp = dst.join(entry.file_name());
        let meta = fs::symlink_metadata(&sp).map_err(|e| e.to_string())?;
        if meta.file_type().is_symlink() {
            continue;
        }
        if meta.is_dir() {
            count += copy_dir_recursive_with_progress(&sp, &dp, on_bytes)?;
        } else if meta.is_file() {
            copy_file_with_progress(&sp, &dp, on_bytes)?;
            count += 1;
        }
    }
    Ok(count)
}

fn migrate_directory_contents(
    old_dir: &Path,
    new_dir: &Path,
    on_bytes: &mut dyn FnMut(u64),
) -> std::result::Result<usize, String> {
    if !old_dir.is_dir() {
        return Ok(0);
    }
    fs::create_dir_all(new_dir).map_err(|e| format!("创建目标目录失败: {e}"))?;
    let mut moved = 0usize;
    let rd = fs::read_dir(old_dir).map_err(|e| format!("读取原目录失败: {e}"))?;
    for entry in rd {
        let entry = entry.map_err(|e| e.to_string())?;
        let name = entry.file_name();
        let src = entry.path();
        let dst = new_dir.join(&name);
        let Ok(meta) = fs::symlink_metadata(&src) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let item_bytes = if meta.is_dir() {
            dir_usage_stats(&src).0
        } else {
            meta.len()
        };
        // Fast path: atomic rename when on the same filesystem and target doesn't exist
        if !dst.exists() && fs::rename(&src, &dst).is_ok() {
            on_bytes(item_bytes);
            moved += 1;
            continue;
        }
        // Cross-device fallback (e.g. C:\ -> D:\ on Windows): copy then remove source
        if meta.is_dir() {
            moved += copy_dir_recursive_with_progress(&src, &dst, on_bytes)?;
            let _ = fs::remove_dir_all(&src);
        } else if meta.is_file() {
            copy_file_with_progress(&src, &dst, on_bytes)?;
            let _ = fs::remove_file(&src);
            moved += 1;
        }
    }
    Ok(moved)
}

fn rewrite_migrated_paths(old_dir: &Path, new_dir: &Path) {
    let old_str = old_dir.to_string_lossy();
    let new_str = new_dir.to_string_lossy();
    let rewrite_str = |s: &str| -> String {
        if s.starts_with(old_str.as_ref()) {
            format!("{}{}", new_str, &s[old_str.len()..])
        } else {
            s.to_string()
        }
    };
    for rel in [
        "firmware-extracted/last-systemos-dmg.txt",
        "firmware-extracted/last-ipsw-path.txt",
    ] {
        let p = new_dir.join(rel);
        if let Ok(content) = fs::read_to_string(&p) {
            let updated = rewrite_str(content.trim());
            if updated != content.trim() {
                let _ = fs::write(&p, updated);
            }
        }
    }
    let sig_path = new_dir.join("signing.json");
    if let Ok(content) = fs::read_to_string(&sig_path) {
        if let Ok(mut cfg) = serde_json::from_str::<SavedSigningConfig>(&content) {
            cfg.keystore_file = rewrite_str(&cfg.keystore_file);
            cfg.app_cert_file = rewrite_str(&cfg.app_cert_file);
            cfg.profile_file = rewrite_str(&cfg.profile_file);
            if let Ok(out) = serde_json::to_string_pretty(&cfg) {
                let _ = fs::write(&sig_path, out);
            }
        }
    }
}

fn run_native_directory_picker() -> std::result::Result<Option<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let script = r#"set f to choose folder with prompt "选择 Harmonios 数据存储目录（镜像、缓存与签名）"
return POSIX path of f"#;
        let out = Command::new("osascript")
            .args(["-e", script])
            .output()
            .map_err(|e| format!("无法打开文件夹选择器: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("-128") || err.contains("User canceled") {
                return Ok(None);
            }
            return Err(err.trim().to_string());
        }
        let path = String::from_utf8_lossy(&out.stdout)
            .trim()
            .trim_end_matches('/')
            .to_string();
        return Ok((!path.is_empty()).then_some(path));
    }

    #[cfg(target_os = "windows")]
    {
        use std::os::windows::process::CommandExt;
        const CREATE_NO_WINDOW: u32 = 0x0800_0000;
        let ps = r#"[Console]::OutputEncoding = [System.Text.Encoding]::UTF8
Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.FolderBrowserDialog
$dlg.Description = '选择 Harmonios 数据存储目录（建议选择 D 盘等非系统盘）'
$dlg.ShowNewFolderButton = $true
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {
  Write-Output $dlg.SelectedPath
}"#;
        let out = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", ps])
            .creation_flags(CREATE_NO_WINDOW)
            .output()
            .map_err(|e| format!("无法打开文件夹选择器: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok((!path.is_empty()).then_some(path));
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let out = Command::new("zenity")
            .args(["--file-selection", "--directory", "--title=选择 Harmonios 数据存储目录"])
            .output()
            .map_err(|e| format!("无法打开文件夹选择器 (需要 zenity): {e}"))?;
        if !out.status.success() {
            return Ok(None);
        }
        let path = String::from_utf8_lossy(&out.stdout).trim().to_string();
        return Ok((!path.is_empty()).then_some(path));
    }
}

fn run_native_file_picker(kind: &str) -> std::result::Result<Vec<String>, String> {
    #[cfg(target_os = "macos")]
    {
        let (prompt, types, multi) = match kind {
            "firmware" => ("选择 iOS 镜像文件 (.ipsw / .dmg)", r#"{"ipsw", "dmg"}"#, false),
            "signing" => (
                "选择鸿蒙签名文件 (.p12 / .cer / .p7b)",
                r#"{"p12", "jks", "cer", "p7b"}"#,
                true,
            ),
            _ => (
                "选择 iOS 应用安装包 (.ipa / .tipa / .app)",
                r#"{"ipa", "tipa", "app"}"#,
                true,
            ),
        };
        let script = if multi {
            format!(
                r#"set chosen to choose file with prompt "{prompt}" of type {types} with multiple selections allowed
set out to ""
repeat with f in chosen
  set out to out & (POSIX path of f) & linefeed
end repeat
return out"#
            )
        } else {
            format!(
                r#"set f to choose file with prompt "{prompt}" of type {types}
return POSIX path of f"#
            )
        };
        let out = Command::new("osascript")
            .args(["-e", &script])
            .output()
            .map_err(|e| format!("无法打开文件浏览器: {e}"))?;
        if !out.status.success() {
            let err = String::from_utf8_lossy(&out.stderr);
            if err.contains("-128") || err.contains("User canceled") {
                return Ok(Vec::new());
            }
            return Err(err.trim().to_string());
        }
        let paths: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().trim_end_matches('/').to_string())
            .filter(|l| !l.is_empty())
            .collect();
        return Ok(paths);
    }

    #[cfg(target_os = "windows")]
    {
        let (title, filter, multi) = match kind {
            "firmware" => (
                "选择 iOS 镜像文件",
                "iOS Firmware (*.ipsw;*.dmg)|*.ipsw;*.dmg|All Files (*.*)|*.*",
                false,
            ),
            "signing" => (
                "选择鸿蒙签名文件",
                "HarmonyOS Signing (*.p12;*.jks;*.cer;*.p7b)|*.p12;*.jks;*.cer;*.p7b|All Files (*.*)|*.*",
                true,
            ),
            _ => (
                "选择 iOS 应用安装包",
                "iOS App Package (*.ipa;*.tipa)|*.ipa;*.tipa|All Files (*.*)|*.*",
                true,
            ),
        };
        let multi_flag = if multi { "$true" } else { "$false" };
        let ps = format!(
            r#"Add-Type -AssemblyName System.Windows.Forms
$dlg = New-Object System.Windows.Forms.OpenFileDialog
$dlg.Title = '{title}'
$dlg.Filter = '{filter}'
$dlg.Multiselect = {multi_flag}
if ($dlg.ShowDialog() -eq [System.Windows.Forms.DialogResult]::OK) {{
  $dlg.FileNames -join "`n"
}}"#
        );
        let out = Command::new("powershell")
            .args(["-NoProfile", "-STA", "-Command", &ps])
            .output()
            .map_err(|e| format!("无法打开文件浏览器: {e}"))?;
        if !out.status.success() {
            return Err(String::from_utf8_lossy(&out.stderr).trim().to_string());
        }
        let paths: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        return Ok(paths);
    }

    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    {
        let mut cmd = Command::new("zenity");
        cmd.arg("--file-selection");
        if kind == "app" {
            cmd.arg("--file-filter=iOS Apps (*.ipa *.tipa) | *.ipa *.tipa")
                .arg("--file-filter=All files | *");
        }
        if kind != "firmware" {
            cmd.arg("--multiple").arg("--separator=\n");
        }
        let out = cmd
            .output()
            .map_err(|e| format!("无法打开文件浏览器 (需要 zenity): {e}"))?;
        if !out.status.success() {
            return Ok(Vec::new());
        }
        let paths: Vec<String> = String::from_utf8_lossy(&out.stdout)
            .lines()
            .map(|l| l.trim().to_string())
            .filter(|l| !l.is_empty())
            .collect();
        Ok(paths)
    }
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

fn is_deveco_encrypted_password(pwd: &str) -> bool {
    pwd.trim().starts_with("0000001B")
}

/// Decrypt a DevEco `0000001B...` password with the machine-local signing material
/// (next to the keystore, or `~/.ohos/config`), exactly as Hvigor does before signing.
fn decrypt_deveco_for_keystore(keystore_file: &str, cipher: &str) -> Option<String> {
    let mut dirs: Vec<PathBuf> = Vec::new();
    if let Some(parent) = Path::new(keystore_file).parent() {
        dirs.push(parent.to_path_buf());
    }
    if let Some(home) = std::env::var_os("HOME").or_else(|| std::env::var_os("USERPROFILE")) {
        dirs.push(PathBuf::from(home).join(".ohos/config"));
    }
    dirs.into_iter()
        .filter(|d| d.join("material").is_dir())
        .find_map(|d| crate::native_sign::decrypt_deveco_password(&d, cipher).ok())
}

fn load_deveco_signing_config(root: &Path) -> Option<SavedSigningConfig> {
    let text = fs::read_to_string(root.join("build-profile.json5")).ok()?;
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
    let mut cfg = SavedSigningConfig::default();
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
        if is_deveco_encrypted_password(&v) {
            match decrypt_deveco_for_keystore(&cfg.keystore_file, &v) {
                Some(plain) => cfg.keystore_pwd = plain,
                None => cfg.password_is_deveco_encrypted = true,
            }
        } else {
            cfg.keystore_pwd = v;
        }
    }
    if let Some(v) = pick("keyPassword") {
        if is_deveco_encrypted_password(&v) {
            if let Some(plain) = decrypt_deveco_for_keystore(&cfg.keystore_file, &v) {
                cfg.key_pwd = plain;
            }
        } else {
            cfg.key_pwd = v;
        }
    }
    if cfg.keystore_file.is_empty() && cfg.app_cert_file.is_empty() && cfg.profile_file.is_empty() {
        return None;
    }
    Some(cfg)
}

fn load_initial_signing_config(ws: Option<&Path>) -> SavedSigningConfig {
    if let Some(path) = signing_config_file_path() {
        if let Ok(bytes) = fs::read(&path) {
            if let Ok(cfg) = serde_json::from_slice::<SavedSigningConfig>(&bytes) {
                if cfg.password_is_deveco_encrypted || cfg.keystore_pwd.is_empty() {
                    if let Some(dev) = ws.and_then(load_deveco_signing_config) {
                        if dev.keystore_file == cfg.keystore_file && !dev.keystore_pwd.is_empty() {
                            return SavedSigningConfig {
                                keystore_pwd: dev.keystore_pwd,
                                key_pwd: dev.key_pwd,
                                password_is_deveco_encrypted: false,
                                ..cfg
                            };
                        }
                    }
                }
                return cfg;
            }
        }
    }
    ws.and_then(load_deveco_signing_config)
        .unwrap_or_default()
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

    /// Real-material check (needs DevEco's ~/.ohos/config material + workspace build-profile.json5):
    /// `HM_SIGN_IN=<unsigned.hap> HM_SIGN_OUT=<signed.hap> cargo test -- --ignored native_signs_with`
    #[test]
    #[ignore]
    fn native_signs_with_decrypted_deveco_material() {
        let ws = Path::new(env!("CARGO_MANIFEST_DIR")).join("../../../..").canonicalize().unwrap();
        let cfg = load_deveco_signing_config(&ws).expect("workspace build-profile.json5");
        assert!(!cfg.password_is_deveco_encrypted, "DevEco password could not be decrypted");
        assert!(!cfg.keystore_pwd.is_empty());
        verify_p12_matches_cer(
            None,
            Path::new(&cfg.keystore_file),
            &cfg.key_alias,
            &cfg.keystore_pwd,
            Path::new(&cfg.app_cert_file),
        )
        .unwrap();
        let input = std::env::var("HM_SIGN_IN").map(PathBuf::from).unwrap_or_else(|_| {
            ws.join("tools/installer/resources/runtime/hmruntime-unsigned.hsp")
        });
        let output = std::env::var("HM_SIGN_OUT")
            .map(PathBuf::from)
            .unwrap_or_else(|_| std::env::temp_dir().join("hm-native-signed.hsp"));
        let material = SigningMaterial {
            keystore_file: cfg.keystore_file.clone(),
            keystore_pwd: cfg.keystore_pwd.clone(),
            key_alias: cfg.key_alias.clone(),
            key_pwd: cfg.key_pwd.clone(),
            app_cert_file: cfg.app_cert_file.clone(),
            profile_file: cfg.profile_file.clone(),
            sign_alg: cfg.sign_alg.clone(),
            compatible_version: cfg.compatible_version,
        };
        sign_hap_native(&material, &input, &output).unwrap();
        let certs = crate::native_sign::verify_signed_package(&output).unwrap();
        println!("signed {} -> {} ({} certs)", input.display(), output.display(), certs);
    }

    #[test]
    fn plans_ioscache_before_runtime_on_fresh_and_resigned_devices() {
        // Fresh phone (Windows report: code:9568305 "dependent module ioscache does not exist")
        // without an iOS image converted yet -> must stop and ask for the image first.
        let fresh = BaseInstallInputs::default();
        assert_eq!(plan_base_install(&fresh).unwrap_err(), IOSCACHE_FIRST_ERROR);

        // Fresh phone after the iOS image produced libhm_ioscache.so -> one batch with both.
        let fresh_with_cache = BaseInstallInputs {
            local_ioscache_available: true,
            ..Default::default()
        };
        assert_eq!(
            plan_base_install(&fresh_with_cache).unwrap(),
            BaseInstallPlan { install_ioscache: true, install_runtime: true }
        );

        // ioscache already on phone (same signature), runtime upgrade only -> no image needed.
        let runtime_upgrade = BaseInstallInputs {
            launcher_installed: true,
            runtime_installed: true,
            ioscache_installed: true,
            runtime_update_available: true,
            ..Default::default()
        };
        assert_eq!(
            plan_base_install(&runtime_upgrade).unwrap(),
            BaseInstallPlan { install_ioscache: false, install_runtime: true }
        );

        // Clean reinstall wipes ioscache too: refuse BEFORE uninstalling when it cannot be rebuilt.
        let clean_without_cache = BaseInstallInputs {
            reinstall_clean: true,
            launcher_installed: true,
            runtime_installed: true,
            ioscache_installed: true,
            ..Default::default()
        };
        assert!(plan_base_install(&clean_without_cache).is_err());
        let clean_with_cache = BaseInstallInputs {
            local_ioscache_available: true,
            ..clean_without_cache
        };
        assert_eq!(
            plan_base_install(&clean_with_cache).unwrap(),
            BaseInstallPlan { install_ioscache: true, install_runtime: true }
        );

        // Signature changed: the device ioscache no longer satisfies the dependency.
        let mismatch = BaseInstallInputs {
            signature_mismatch: true,
            launcher_installed: true,
            runtime_installed: true,
            ioscache_installed: true,
            ..Default::default()
        };
        assert!(plan_base_install(&mismatch).is_err());

        // Everything up to date -> nothing to install.
        let up_to_date = BaseInstallInputs {
            launcher_installed: true,
            runtime_installed: true,
            ioscache_installed: true,
            local_ioscache_available: true,
            ..Default::default()
        };
        assert_eq!(
            plan_base_install(&up_to_date).unwrap(),
            BaseInstallPlan { install_ioscache: false, install_runtime: false }
        );
    }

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
        assert_eq!(
            normalize_dropped_path("file:///D:/Backup/Downloads/Calculator.tipa"),
            "D:/Backup/Downloads/Calculator.tipa"
        );
        assert_eq!(
            normalize_dropped_path("/C:/Users/Admin/My%20App.ipa"),
            "C:/Users/Admin/My App.ipa"
        );
    }

    #[test]
    fn parses_remote_ls_exists_without_false_positives() {
        let path = "data/storage/el2/base/files/sysroot/cache-data.pack";
        assert!(parse_remote_ls_exists(
            "data/storage/el2/base/files/sysroot/cache-data.pack\r\n",
            path
        ));
        assert!(!parse_remote_ls_exists(
            "ls: data/storage/el2/base/files/sysroot/cache-data.pack: No such file or directory\r\n",
            path
        ));
        assert!(!parse_remote_ls_exists(
            "[Fail][E003001] Invalid bundle name: dev.oboard.harmonios\r\n",
            path
        ));
        assert!(!parse_remote_ls_exists("", path));

        let multi = "ls: data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist: No such file or directory\r\ndata/storage/el2/base/files/sysroot/System/Library/CoreServices/SystemVersion.plist\r\ndata/storage/el2/base/files/sysroot/cache-data.pack\r\n";
        assert!(parse_remote_ls_exists(multi, path));
        assert!(parse_remote_ls_exists(
            multi,
            "data/storage/el2/base/files/sysroot/System/Library/CoreServices/SystemVersion.plist"
        ));
        assert!(!parse_remote_ls_exists(
            multi,
            "data/storage/el2/base/files/sysroot/System/Library/PrivateFrameworks/SFSymbols.framework/metadata/index.plist"
        ));
    }

    #[test]
    fn parses_bm_dump_guest_metadata() {
        let sample = r#"fun.oboard.harmonios:
        {
          "applicationInfo": {
            "versionCode": 1000041,
            "fingerprint": "947F66B7637CE423973648B01233DF3E1AC4E49B8AFBF890F647FAA3A2AA3A39"
          },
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
        assert_eq!(
            parsed.fingerprint.as_deref(),
            Some("947F66B7637CE423973648B01233DF3E1AC4E49B8AFBF890F647FAA3A2AA3A39")
        );
        assert_eq!(parsed.modules.len(), 4);
        assert_eq!(parsed.guests.len(), 1);
        assert_eq!(parsed.guests[0].name, "Packing List");
        assert_eq!(parsed.guests[0].ability_name, "Guest_f5628232Ability");
    }

    #[test]
    fn archives_and_prioritizes_device_matching_signing_profiles() {
        let dir = std::env::temp_dir().join(format!(
            "hm-profiles-test-{}",
            std::process::id()
        ));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();

        let make_cer = |payload: &[u8]| -> String {
            use base64::Engine as _;
            let b64 = base64::engine::general_purpose::STANDARD.encode(payload);
            format!(
                "-----BEGIN CERTIFICATE-----\nAAAA\n-----END CERTIFICATE-----\n-----BEGIN CERTIFICATE-----\n{b64}\n-----END CERTIFICATE-----\n"
            )
        };
        let p7b_body = br#"DER{"type":"debug","bundle-info":{"bundle-name":"fun.oboard.harmonios"},"debug-info":{"device-ids":["UDID-1"]}}"#;

        let ks1 = dir.join("old.p12");
        let cer1 = dir.join("old.cer");
        let p7b1 = dir.join("old.p7b");
        fs::write(&ks1, b"p12-1").unwrap();
        fs::write(&cer1, make_cer(b"LEAF-CERT-OLD")).unwrap();
        fs::write(&p7b1, p7b_body).unwrap();
        let fp1 = cert_leaf_sha256(&cer1).unwrap();

        let ks2 = dir.join("new.p12");
        let cer2 = dir.join("new.cer");
        let p7b2 = dir.join("new.p7b");
        fs::write(&ks2, b"p12-2").unwrap();
        fs::write(&cer2, make_cer(b"LEAF-CERT-NEW")).unwrap();
        fs::write(&p7b2, p7b_body).unwrap();

        let cfg1 = SavedSigningConfig {
            keystore_file: ks1.to_string_lossy().into_owned(),
            keystore_pwd: "pwd1".into(),
            key_alias: "k1".into(),
            key_pwd: "pwd1".into(),
            app_cert_file: cer1.to_string_lossy().into_owned(),
            profile_file: p7b1.to_string_lossy().into_owned(),
            password_is_deveco_encrypted: false,
            ..Default::default()
        };
        let cfg2 = SavedSigningConfig {
            keystore_file: ks2.to_string_lossy().into_owned(),
            keystore_pwd: "pwd2".into(),
            key_alias: "k2".into(),
            key_pwd: "pwd2".into(),
            app_cert_file: cer2.to_string_lossy().into_owned(),
            profile_file: p7b2.to_string_lossy().into_owned(),
            password_is_deveco_encrypted: false,
            ..Default::default()
        };

        archive_signing_profile(&dir, &cfg1, "华为自动签名", Some("旧证书")).unwrap();
        archive_signing_profile(&dir, &cfg2, "华为自动签名", Some("新证书")).unwrap();

        // Device has old fingerprint (fp1) while active config is cfg2 -> old cert should sort FIRST with matches_device=true
        let list = discover_signing_profiles(&dir, &cfg2, None, Some("UDID-1"), Some(&fp1));
        assert!(list.len() >= 2);
        assert_eq!(list[0].name, "旧证书");
        assert!(list[0].matches_device);
        assert_eq!(list[0].device_authorized, Some(true));
        assert!(is_sign_inconsistent_error("code:9568332 error: install sign info inconsistent."));

        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn compares_device_vs_bundled_runtime_and_ioscache_versions() {
        let bundled = ModuleBuildInfo {
            module: "hmruntime".into(),
            version_code: 1000042,
            version_name: "1.1.0".into(),
            payload_sha256: "abcdef0123456789".into(),
        };
        // 1. Lower versionCode on device -> update available
        let old_vc = compare_module_version("hmruntime", true, Some(1000041), "1.0.0", None, Some(&bundled));
        assert!(old_vc.update_available);
        assert!(old_vc.reason.contains("1000041") && old_vc.reason.contains("1000042"));

        // 2. Same versionCode, different build payload hash -> update available
        let dev_same_vc_diff_hash = ModuleBuildInfo {
            module: "hmruntime".into(),
            version_code: 1000042,
            version_name: "1.1.0".into(),
            payload_sha256: "0000000011111111".into(),
        };
        let diff_hash = compare_module_version(
            "hmruntime",
            true,
            Some(1000042),
            "1.1.0",
            Some(&dev_same_vc_diff_hash),
            Some(&bundled),
        );
        assert!(diff_hash.update_available);
        assert!(diff_hash.reason.contains("00000000") && diff_hash.reason.contains("abcdef01"));

        // 3. Same versionCode AND same payload hash -> up to date
        let up_to_date = compare_module_version(
            "hmruntime",
            true,
            Some(1000042),
            "1.1.0",
            Some(&bundled),
            Some(&bundled),
        );
        assert!(!up_to_date.update_available);

        // 4. ioscache with older build hash -> update available
        let cache_dev = ModuleBuildInfo {
            module: "ioscache".into(),
            version_code: 1000041,
            version_name: "1.0.0".into(),
            payload_sha256: "1111222233334444".into(),
        };
        let cache_local = ModuleBuildInfo {
            module: "ioscache".into(),
            version_code: 1000041,
            version_name: "1.0.0".into(),
            payload_sha256: "9999888877776666".into(),
        };
        let cache_cmp = compare_module_version(
            "ioscache",
            true,
            Some(1000041),
            "1.0.0",
            Some(&cache_dev),
            Some(&cache_local),
        );
        assert!(cache_cmp.update_available);
    }

    #[test]
    #[ignore = "requires real downloaded iOS 27 IPSW in ~/.harmonios-installer/downloads"]
    fn real_ipsw_end_to_end_extract_and_build_ioscache() {
        let ipsw = installer_work_dir()
            .join("downloads")
            .join("iPhone14,8_27.0_24A437_Restore.ipsw");
        assert!(ipsw.is_file(), "missing {}", ipsw.display());
        let backend = InstallerBackend::new();
        let res = backend
            .run_install_firmware_job(
                "local-e2e-test",
                &json!({
                    "localPath": ipsw.to_string_lossy(),
                    "preferSimulator": false
                }),
            )
            .expect("real IPSW -> APFS -> ioscache -> cache-data.pack must succeed");
        eprintln!("E2E RESULT: {res}");
        let cache_so = PathBuf::from(res["cacheSo"].as_str().expect("cacheSo"));
        assert!(cache_so.is_file(), "cacheSo missing: {}", cache_so.display());
        let cache_so_len = fs::metadata(&cache_so).unwrap().len();
        eprintln!("libhm_ioscache.so size = {} bytes", cache_so_len);
        assert!(cache_so_len > 500_000_000, "unexpectedly small libhm_ioscache.so");
        let data_pack = PathBuf::from(res["dataPack"].as_str().expect("dataPack"));
        assert!(data_pack.is_file(), "dataPack missing: {}", data_pack.display());
        eprintln!("cache-data.pack size = {} bytes", fs::metadata(&data_pack).unwrap().len());

        // Also verify sysroot resource extraction (fonts, SFSymbols, UIKit Artwork) from the decrypted DMG!
        let dmg = PathBuf::from(res["ipswDmg"].as_str().expect("ipswDmg"));
        let sysroot_out = std::env::temp_dir().join("hm-e2e-sysroot-check");
        let _ = fs::remove_dir_all(&sysroot_out);
        let rep = extract_sysroot_resources("24A437", Some(&dmg), None, None, false, &sysroot_out)
            .expect("extract_sysroot_resources from real DMG must succeed");
        eprintln!(
            "SYSROOT E2E: from_ipsw={}, total={}, missing={:?}",
            rep.from_ipsw, rep.total_files, rep.missing
        );
        let _ = fs::remove_dir_all(&sysroot_out);
    }

    #[test]
    #[ignore = "requires connected MRT-AL10 device and local signing config"]
    fn real_device_setup_and_verify() {
        let backend = InstallerBackend::new();
        let target = "10.0.0.140:37269";
        let before = backend.check_environment(target);
        eprintln!(
            "BEFORE SETUP: dev_checks={:?}",
            before
                .device_checks
                .iter()
                .map(|c| (&c.id, c.ok, &c.detail))
                .collect::<Vec<_>>()
        );
        let res = backend.run_setup_environment_job(
            target,
            &json!({
                "force": false,
                "reinstallClean": false,
                "preferSimulator": false,
                "localFirmwareDir": "/Volumes/Rave24A437.D28OS"
            }),
        );
        for line in backend.job.lock().unwrap().logs.iter() {
            eprintln!("[LOG {}] {}", line.level, line.message);
        }
        let res = res.expect("setup_environment on real device must succeed");
        eprintln!("DEVICE SETUP RESULT: {res}");
        let after = backend.check_environment(target);
        eprintln!(
            "AFTER SETUP: dev_checks={:?}",
            after
                .device_checks
                .iter()
                .map(|c| (&c.id, c.ok, &c.detail))
                .collect::<Vec<_>>()
        );
        assert!(
            after.device_checks.iter().find(|c| c.id == "dev-resources").map(|c| c.ok).unwrap_or(false),
            "dev-resources must be true after RootFS sysroot push"
        );
    }

    #[test]
    fn parses_harmonyos_df_k_and_formats_insufficient_disk_error() {
        let df_out = "Filesystem                  1K-blocks     Used Available Use% Mounted on\n/dev/block/by-name/userdata 474085376 90030164 383924140  19% /data\n";
        assert_eq!(parse_df_k_available_bytes(df_out), Some(383924140u64 * 1024));

        let err = format_hdc_install_error(
            "设备拒绝安装基础运行时",
            "msg:error: failed to install bundle. code:9568288 error: install failed due to insufficient disk memory.",
        );
        assert!(err.contains("设备存储空间不足（code:9568288）"));
        assert!(err.contains("DevEco Device Manager"));
    }

    #[test]
    #[ignore = "requires local Calculator_UI.ipa and extracted iOS 27 cache"]
    fn repacks_real_arm64e_calculator_ui_ipa() {
        let ipa = PathBuf::from("/Users/oboard/Development/Harmonios/tools/installer/dist/Calculator_UI.ipa");
        assert!(ipa.is_file(), "missing {}", ipa.display());
        let backend = InstallerBackend::new();
        let tc = backend.toolchain();
        let cache = backend.find_ios_cache_path().expect("local ios27 cache");
        let tmpl = tc.guest_template_hap.expect("guest shell template");
        let out_dir = std::env::temp_dir().join("hm-calc-ui-arm64e-test");
        let _ = fs::remove_dir_all(&out_dir);
        fs::create_dir_all(&out_dir).unwrap();
        let out_hap = out_dir.join("calc_ui-unsigned.hap");
        let repacked = repack_guest_hap(
            Path::new(&tmpl),
            &ipa,
            Path::new(&cache),
            "fun.oboard.harmonios",
            1000041,
            &out_hap,
        )
        .expect("repack_ipa_to_guest_hap on arm64e Calculator_UI.ipa must succeed");
        eprintln!(
            "REPACKED arm64e Calculator_UI: module={} ability={} size={}",
            repacked.module_name,
            repacked.ability_name,
            fs::metadata(&out_hap).unwrap().len()
        );
        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    #[ignore = "requires local CandyCrush64BIT12.2.ipa and extracted iOS 27 cache"]
    fn repacks_real_candy_crush_ipa() {
        let ipa = PathBuf::from("/Users/oboard/Downloads/CandyCrush64BIT12.2.ipa");
        assert!(ipa.is_file(), "missing {}", ipa.display());
        let backend = InstallerBackend::new();
        let tc = backend.toolchain();
        let cache = backend.find_ios_cache_path().expect("local ios27 cache");
        let tmpl = tc.guest_template_hap.expect("guest shell template");
        let out_dir = std::env::temp_dir().join("hm-candy-crush-test");
        let _ = fs::remove_dir_all(&out_dir);
        fs::create_dir_all(&out_dir).unwrap();
        let out_hap = out_dir.join("candycrush-unsigned.hap");
        let repacked = repack_guest_hap(
            Path::new(&tmpl),
            &ipa,
            Path::new(&cache),
            "fun.oboard.harmonios",
            1000041,
            &out_hap,
        )
        .expect("CandyCrush64BIT12.2.ipa repack must succeed");
        eprintln!("REPACKED CANDY CRUSH: {repacked:?}");
        assert!(out_hap.is_file());
        assert!(fs::metadata(&out_hap).unwrap().len() > 10_000_000);
        let _ = fs::remove_dir_all(&out_dir);
    }

    #[test]
    fn validates_and_migrates_data_dir_with_path_rewrite() {
        let base = std::env::temp_dir().join(format!("hm_datadir_test_{}", std::process::id()));
        let _ = fs::remove_dir_all(&base);
        let old_dir = base.join("old");
        let new_dir = base.join("new");
        fs::create_dir_all(old_dir.join("firmware-extracted")).unwrap();
        fs::create_dir_all(old_dir.join("signing")).unwrap();
        fs::create_dir_all(&new_dir).unwrap();

        assert!(is_same_or_nested_dir(&old_dir, &old_dir));
        assert!(is_same_or_nested_dir(&old_dir, &old_dir.join("sub")));
        assert!(is_same_or_nested_dir(&old_dir.join("sub"), &old_dir));
        assert!(!is_same_or_nested_dir(&old_dir, &new_dir));

        let ipsw_rec = old_dir.join("firmware-extracted/last-ipsw-path.txt");
        let old_ipsw = old_dir.join("downloads/test.ipsw");
        fs::write(&ipsw_rec, old_ipsw.to_string_lossy().as_ref()).unwrap();

        let cfg = SavedSigningConfig {
            keystore_file: old_dir.join("signing/dev.p12").to_string_lossy().into_owned(),
            app_cert_file: old_dir.join("signing/dev.cer").to_string_lossy().into_owned(),
            profile_file: old_dir.join("signing/dev.p7b").to_string_lossy().into_owned(),
            ..Default::default()
        };
        fs::write(
            old_dir.join("signing.json"),
            serde_json::to_string_pretty(&cfg).unwrap(),
        )
        .unwrap();

        let mut moved_bytes = 0u64;
        let count = migrate_directory_contents(&old_dir, &new_dir, &mut |b| moved_bytes += b)
            .expect("migration must succeed");
        assert!(count >= 2);
        assert!(moved_bytes > 0);
        rewrite_migrated_paths(&old_dir, &new_dir);

        let rewritten_ipsw =
            fs::read_to_string(new_dir.join("firmware-extracted/last-ipsw-path.txt")).unwrap();
        assert_eq!(
            PathBuf::from(rewritten_ipsw.trim()),
            new_dir.join("downloads/test.ipsw")
        );
        let rewritten_cfg: SavedSigningConfig =
            serde_json::from_str(&fs::read_to_string(new_dir.join("signing.json")).unwrap())
                .unwrap();
        assert_eq!(
            PathBuf::from(&rewritten_cfg.keystore_file),
            new_dir.join("signing/dev.p12")
        );

        let _ = fs::remove_dir_all(&base);
    }

    #[test]
    #[ignore = "requires connected HarmonyOS wireless device (set HM_TEST_DEVICE or default 10.0.0.140:37269)"]
    fn embedded_hdc_real_device_smoke() {
        let addr = std::env::var("HM_TEST_DEVICE")
            .unwrap_or_else(|_| "10.0.0.140:37269".to_string());
        let backend = InstallerBackend::new();
        let (ok, msg) = backend.connect_address(&addr);
        assert!(ok, "connect_address failed: {msg}");
        let list = backend.list_devices();
        assert!(
            list.devices.iter().any(|d| d.target == addr),
            "target {addr} missing from list_devices: {:?}",
            list.devices
        );
        let env = backend.check_environment(&addr);
        assert!(!env.device_model.is_empty(), "device_model should be non-empty");
        assert!(!env.device_udid.is_empty(), "device_udid should be non-empty");
        assert!(env.device_free_bytes.unwrap_or(0) > 0, "device_free_bytes should be > 0");
        let pwd = backend
            .run_hdc(Some(&addr), &["shell", "-b", &env.bundle_name, "pwd"])
            .expect("shell -b pwd must succeed");
        assert!(
            pwd.contains(&env.bundle_name),
            "unexpected sandbox pwd output: {pwd}"
        );
        eprintln!(
            "embedded_hdc_real_device_smoke OK: model={} udid={} free={}B apps={} pwd={}",
            env.device_model,
            env.device_udid,
            env.device_free_bytes.unwrap_or(0),
            env.installed_apps.len(),
            pwd.trim()
        );
    }
}

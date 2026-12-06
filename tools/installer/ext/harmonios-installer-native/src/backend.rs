//! Core Rust backend for Harmonios Installer.
//!
//! Orchestrates `hdc`, `hap-sign-tool.jar`, pure-Rust ELF64 target/cache generation,
//! zero-`hvigorw` HAP/HSP template repacking, and zero-`hdiutil` IPSW/APFS +
//! optional Xcode Simulator extraction.

use harmonios_converter::toolkit::download;
use harmonios_converter::toolkit::hap_repack::{
    discover_toolchain, inspect_ipa_or_app, inspect_p7b_profile, repack_base_hap_or_hsp,
    repack_guest_hap, repack_ioscache_hsp, sign_hap_or_hsp, InspectedAppPackage, ProfileInspection,
    SigningMaterial, ToolchainPaths,
};
use harmonios_converter::toolkit::ipsw_fs::{
    discover_xcode_simulators, extract_cache_from_dmg_no_hdiutil, extract_ipsw_member,
    extract_sysroot_resources, inspect_ipsw, IpswSummary, SimulatorRuntimeInfo,
    COMMON_SYSTEM_RESOURCE_FILES,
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
        if let Some(parent) = Path::new(&bin).parent() {
            if parent.is_dir() {
                #[cfg(target_os = "macos")]
                cmd.env("DYLD_LIBRARY_PATH", parent);
                #[cfg(target_os = "linux")]
                cmd.env("LD_LIBRARY_PATH", parent);
                #[cfg(target_os = "windows")]
                {
                    let cur = std::env::var_os("PATH").unwrap_or_default();
                    let mut paths = vec![parent.to_path_buf()];
                    paths.extend(std::env::split_paths(&cur));
                    if let Ok(joined) = std::env::join_paths(paths) {
                        cmd.env("PATH", joined);
                    }
                }
            }
        }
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
            Err(e) => return (false, format!("签名配置 JSON 格式无效: {e}")),
        };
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
                    self.toolchain().java.as_deref(),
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
        *self.signing.lock().unwrap() = parsed;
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
        let sig_files_present = !sig.keystore_file.is_empty()
            && !sig.app_cert_file.is_empty()
            && !sig.profile_file.is_empty()
            && !sig.password_is_deveco_encrypted
            && !sig.keystore_pwd.is_empty();
        let pair_error = if sig_files_present {
            verify_p12_matches_cer(
                tc.java.as_deref(),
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
                "当前密码是 DevEco 加密密文 (0000001B...)，无法用于独立签名；请点击「一键生成密钥与 CSR」再去华为 AGC 下载配套 .cer/.p7b，或输入外部 .p12 的明文密码".into()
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
                "未设置 .p12 明文密码：请在「2. 检查环境 → 鸿蒙调试签名」中输入密码或一键生成新密钥。"
                    .into(),
            );
        }
        verify_p12_matches_cer(
            Some(java),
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
            return Err(format!(
                "Cannot sign bundled template {} without plaintext .p12 passwords. Enter your keystore/key passwords in Signing & Logs.",
                tmpl.display()
            ));
        }
        let java = tc.java.as_deref().ok_or("Missing java for signing")?;
        let jar = tc
            .hap_sign_tool_jar
            .as_deref()
            .ok_or("Missing hap-sign-tool.jar")?;
        let repacked = installer_work_dir()
            .join("repacked")
            .join(format!("base-{signed_name}"));
        repack_base_hap_or_hsp(tmpl, &sig.bundle_name, DEFAULT_VERSION_CODE, &repacked)?;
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
        sign_hap_or_hsp(Path::new(java), Path::new(jar), &material, &repacked, &out)?;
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

    pub fn open_external(&self, target: &str) -> (bool, String) {
        let trimmed = target.trim();
        if trimmed.is_empty() {
            return (false, "Empty target".into());
        }
        let is_url = trimmed.starts_with("http://") || trimmed.starts_with("https://");
        #[cfg(target_os = "macos")]
        let status = if is_url {
            Command::new("open").arg(trimmed).status()
        } else {
            Command::new("open").args(["-R", trimmed]).status()
        };
        #[cfg(target_os = "windows")]
        let status = if is_url {
            Command::new("cmd").args(["/c", "start", "", trimmed]).status()
        } else {
            Command::new("explorer")
                .arg(format!("/select,{}", trimmed))
                .status()
        };
        #[cfg(not(any(target_os = "macos", target_os = "windows")))]
        let status = {
            let p = if is_url {
                trimmed.to_string()
            } else {
                Path::new(trimmed)
                    .parent()
                    .map(|d| d.to_string_lossy().into_owned())
                    .unwrap_or_else(|| trimmed.to_string())
            };
            Command::new("xdg-open").arg(p).status()
        };
        match status {
            Ok(s) if s.success() => (true, "Opened".into()),
            Ok(s) => (false, format!("Open command exited with {s}")),
            Err(e) => (false, format!("Failed to open: {e}")),
        }
    }

    pub fn copy_to_clipboard(&self, text: &str) -> (bool, String) {
        use std::io::Write as _;
        use std::process::Stdio;
        #[cfg(target_os = "macos")]
        let cmd = Command::new("pbcopy").stdin(Stdio::piped()).spawn();
        #[cfg(target_os = "windows")]
        let cmd = Command::new("cmd")
            .args(["/c", "clip"])
            .stdin(Stdio::piped())
            .spawn();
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

    pub fn generate_signing_key_and_csr(&self, common_name: &str) -> String {
        let tc = self.toolchain();
        let Some(java) = tc.java.as_deref() else {
            return json!({
                "ok": false,
                "message": "未检测到 Java 运行环境，请先安装 JDK/JRE 17+ 后重试。"
            })
            .to_string();
        };
        let Some(jar) = tc.hap_sign_tool_jar.as_deref() else {
            return json!({
                "ok": false,
                "message": "未找到内置 hap-sign-tool.jar。"
            })
            .to_string();
        };

        let dir = installer_work_dir().join("signing");
        if let Err(e) = fs::create_dir_all(&dir) {
            return json!({ "ok": false, "message": format!("创建签名目录失败: {e}") }).to_string();
        }
        let p12_path = dir.join("harmonios-debug.p12");
        let csr_path = dir.join("harmonios-debug.csr");
        let _ = fs::remove_file(&p12_path);
        let _ = fs::remove_file(&csr_path);

        let now_nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(1);
        let auto_pwd = format!("Hm{:x}9A!", (now_nanos & 0xFFFF_FFFF_FFFF) as u64);
        let alias = "harmonios_debug_key";
        let cn = if common_name.trim().is_empty() {
            "Harmonios Debug"
        } else {
            common_name.trim()
        };
        let subject = format!("C=CN,O=Harmonios,OU=Harmonios,CN={cn}");

        let kp = Command::new(java)
            .args([
                "-jar",
                jar,
                "generate-keypair",
                "-keyAlias",
                alias,
                "-keyPwd",
                &auto_pwd,
                "-keyAlg",
                "ECC",
                "-keySize",
                "NIST-P-256",
                "-keystoreFile",
            ])
            .arg(&p12_path)
            .args(["-keystorePwd", &auto_pwd])
            .output();
        match kp {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let err = format!(
                    "{} {}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                return json!({ "ok": false, "message": format!("生成密钥库失败: {}", err.trim()) })
                    .to_string();
            }
            Err(e) => {
                return json!({ "ok": false, "message": format!("无法运行 hap-sign-tool: {e}") })
                    .to_string();
            }
        }

        let csr = Command::new(java)
            .args([
                "-jar",
                jar,
                "generate-csr",
                "-keyAlias",
                alias,
                "-keyPwd",
                &auto_pwd,
                "-subject",
                &subject,
                "-signAlg",
                "SHA256withECDSA",
                "-keystoreFile",
            ])
            .arg(&p12_path)
            .args(["-keystorePwd", &auto_pwd, "-outFile"])
            .arg(&csr_path)
            .output();
        match csr {
            Ok(o) if o.status.success() => {}
            Ok(o) => {
                let err = format!(
                    "{} {}",
                    String::from_utf8_lossy(&o.stdout),
                    String::from_utf8_lossy(&o.stderr)
                );
                return json!({ "ok": false, "message": format!("生成 CSR 失败: {}", err.trim()) })
                    .to_string();
            }
            Err(e) => {
                return json!({ "ok": false, "message": format!("无法生成 CSR: {e}") }).to_string();
            }
        }

        let updated = {
            let mut guard = self.signing.lock().unwrap();
            guard.keystore_file = p12_path.to_string_lossy().into_owned();
            guard.keystore_pwd = auto_pwd.clone();
            guard.key_alias = alias.to_string();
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

    pub fn get_firmware_catalog(&self) -> String {
        let local_cache = self.find_ios_cache_path();
        let local_pack = self.find_cache_data_pack_path();
        let dl_dir = installer_work_dir().join("downloads");
        let ios27_filename = "iPhone14,8_27.0_24A437_Restore.ipsw";
        let ios27_downloaded = dl_dir.join(ios27_filename);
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
            "localCacheReady": local_cache.is_some(),
            "localDataPackReady": local_pack.is_some(),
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
        std::thread::spawn(move || {
            let b = InstallerBackend::global();
            match b.run_install_firmware_job(&target, &opts) {
                Ok(res) => b.finish_job(true, "iOS 镜像已安装并校验通过", None, Some(res)),
                Err(e) => {
                    b.push_log("error", format!("镜像安装失败: {e}"));
                    b.finish_job(false, "镜像安装失败", Some(e), None);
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
        let prefer_sim = opts["preferSimulator"].as_bool().unwrap_or(true);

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
                            if let Some(ipsw_cli) = self.toolchain().ipsw_cli {
                                self.update_job("解密 SystemOS AEA 镜像...", 55);
                                let o = Command::new(&ipsw_cli)
                                    .args(["fw", "aea"])
                                    .arg(&extracted_member)
                                    .args(["-o"])
                                    .arg(&out_dir)
                                    .output()
                                    .map_err(|e| format!("运行 ipsw 解密失败: {e}"))?;
                                if !o.status.success() {
                                    return Err(format!(
                                        "AEA 解密失败: {}",
                                        String::from_utf8_lossy(&o.stderr).trim()
                                    ));
                                }
                            } else if self.find_ios_cache_path().is_none() {
                                return Err(
                                    "该 IPSW 的 SystemOS 为 Apple AEA 加密格式；请安装 `ipsw` 工具（brew install blacktop/tap/ipsw）或直接选择已解密的 .dmg 文件。"
                                        .into(),
                                );
                            }
                        }
                        if dec_dmg.is_file() {
                            self.update_job("提取 dyld_shared_cache（纯 Rust APFS）...", 62);
                            let _ = extract_cache_from_dmg_no_hdiutil(&dec_dmg, &out_dir)?;
                            dmg_for_setup = Some(dec_dmg.to_string_lossy().into_owned());
                        }
                    } else {
                        self.update_job("提取 dyld_shared_cache（纯 Rust APFS）...", 60);
                        let _ = extract_cache_from_dmg_no_hdiutil(&extracted_member, &out_dir)?;
                        dmg_for_setup = Some(extracted_member.to_string_lossy().into_owned());
                    }
                }
            } else if ext == "dmg" {
                let out_dir = installer_work_dir().join("firmware-extracted");
                fs::create_dir_all(&out_dir).map_err(|e| e.to_string())?;
                self.update_job("提取 dyld_shared_cache（纯 Rust APFS）...", 55);
                let extracted = extract_cache_from_dmg_no_hdiutil(src, &out_dir)?;
                self.push_log("info", format!("从 DMG 提取了 {} 个缓存文件", extracted.len()));
                dmg_for_setup = Some(src.to_string_lossy().into_owned());
            }
        }

        self.update_job("转换并安装 iOS 运行时资源到手机...", 75);
        let mut setup_opts = json!({
            "force": false,
            "preferSimulator": prefer_sim,
        });
        if let Some(dmg) = dmg_for_setup {
            setup_opts["ipswDmg"] = json!(dmg);
        }
        let _ = self.run_setup_environment_job(target, &setup_opts)?;

        self.update_job("正在校验手机上的 iOS 环境...", 95);
        let report = self.check_environment(target);
        self.push_log(
            "info",
            format!(
                "环境校验完成: readyForIpaInstall={}, installedApps={}",
                report.ready_for_ipa_install,
                report.installed_apps.len()
            ),
        );
        Ok(json!({
            "ok": true,
            "verified": report.ready_for_ipa_install,
            "report": report,
        }))
    }

    fn download_file_with_curl(&self, url: &str, dest: &Path) -> std::result::Result<(), String> {
        let partial = dest.with_extension("ipsw.partial");
        let output = Command::new("curl")
            .args([
                "--location",
                "--fail",
                "--continue-at",
                "-",
                "--silent",
                "--show-error",
                "-o",
            ])
            .arg(&partial)
            .arg(url)
            .output()
            .map_err(|e| format!("无法启动 curl 下载: {e}"))?;
        if !output.status.success() {
            return Err(format!(
                "下载失败: {}",
                String::from_utf8_lossy(&output.stderr).trim()
            ));
        }
        fs::rename(&partial, dest).map_err(|e| format!("保存下载文件失败: {e}"))?;
        Ok(())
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
    let decoded = percent_decode(stripped);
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

fn resolve_keytool(java_bin: Option<&str>) -> PathBuf {
    java_bin
        .and_then(|j| Path::new(j).parent())
        .map(|bin_dir| {
            bin_dir.join(if cfg!(windows) {
                "keytool.exe"
            } else {
                "keytool"
            })
        })
        .filter(|p| p.is_file())
        .unwrap_or_else(|| PathBuf::from(if cfg!(windows) { "keytool.exe" } else { "keytool" }))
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

fn extract_ec_uncompressed_pubkey(der: &[u8]) -> Option<&[u8]> {
    // EC P-256 (65-byte uncompressed point): ASN.1 BIT STRING 03 42 00 04 <64 bytes>
    if let Some(pos) = der.windows(4).position(|w| w == [0x03, 0x42, 0x00, 0x04]) {
        if pos + 3 + 65 <= der.len() {
            return Some(&der[pos + 3..pos + 3 + 65]);
        }
    }
    // EC P-384 (97-byte uncompressed point): ASN.1 BIT STRING 03 62 00 04 <96 bytes>
    if let Some(pos) = der.windows(4).position(|w| w == [0x03, 0x62, 0x00, 0x04]) {
        if pos + 3 + 97 <= der.len() {
            return Some(&der[pos + 3..pos + 3 + 97]);
        }
    }
    None
}

/// Verify that the `.p12` keystore password/alias works and its public key matches a certificate
/// inside the Huawei AGC `.cer` file. Catches stale `.cer`/`.p12` mismatches immediately.
fn verify_p12_matches_cer(
    java_bin: Option<&str>,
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
    let keytool = resolve_keytool(java_bin);
    let mut cmd = Command::new(&keytool);
    cmd.args(["-exportcert", "-rfc", "-keystore"])
        .arg(keystore)
        .args(["-storepass", password]);
    if !alias.trim().is_empty() {
        cmd.args(["-alias", alias.trim()]);
    }
    let Ok(out) = cmd.output() else {
        // If keytool itself is unavailable on host, defer validation to hap-sign-tool.
        return Ok(());
    };
    if !out.status.success() {
        let detail = format!(
            "{} {}",
            String::from_utf8_lossy(&out.stdout),
            String::from_utf8_lossy(&out.stderr)
        );
        if detail.contains("password was incorrect") || detail.contains("keystore password") {
            return Err("密钥库 (.p12) 密码错误，请重新输入。".into());
        }
        return Err(format!(
            "无法从密钥库读取别名 '{}'：请检查 .p12 密码或 keyAlias 是否正确。",
            alias
        ));
    }
    let p12_pem = String::from_utf8_lossy(&out.stdout);
    let p12_ders = decode_pem_certificates(&p12_pem);
    let Some(p12_der) = p12_ders.first() else {
        return Ok(());
    };
    let Some(p12_pub) = extract_ec_uncompressed_pubkey(p12_der) else {
        return Ok(());
    };
    let Ok(cer_pem) = fs::read_to_string(cer_path) else {
        return Ok(());
    };
    let cer_ders = decode_pem_certificates(&cer_pem);
    if cer_ders.is_empty() {
        return Ok(());
    }
    let matched = cer_ders
        .iter()
        .any(|d| extract_ec_uncompressed_pubkey(d) == Some(p12_pub));
    if !matched {
        return Err(
            "密钥库 (.p12) 与当前调试证书 (.cer) 不匹配！请把该 .p12 对应的 .csr 上传到华为 AGC 下载配套的新 .cer 和 .p7b，或导入原 .cer 对应的 .p12。"
                .into(),
        );
    }
    Ok(())
}

fn detect_p12_alias(java_bin: Option<&str>, keystore: &Path, password: &str) -> Option<String> {
    let keytool = resolve_keytool(java_bin);
    let out = Command::new(keytool)
        .args(["-list", "-keystore"])
        .arg(keystore)
        .args(["-storepass", password])
        .output()
        .ok()?;
    if !out.status.success() {
        return None;
    }
    let text = String::from_utf8_lossy(&out.stdout);
    for line in text.lines() {
        if line.contains("PrivateKeyEntry") || line.contains("secretKeyEntry") {
            if let Some((alias, _)) = line.split_once(',') {
                let a = alias.trim();
                if !a.is_empty() {
                    return Some(a.to_string());
                }
            }
        }
    }
    None
}

fn installer_work_dir() -> PathBuf {
    let base = std::env::var_os("HOME")
        .or_else(|| std::env::var_os("USERPROFILE"))
        .map(PathBuf::from)
        .unwrap_or_else(std::env::temp_dir);
    base.join(".harmonios-installer")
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

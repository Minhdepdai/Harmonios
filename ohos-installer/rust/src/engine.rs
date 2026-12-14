//! On-device HarmonyOS Installer engine (pure Rust).
//!
//! Combines:
//! - `muka-hdc` (TCP-only embedded HDC client for local wireless debugging)
//! - `harmonios-converter` (IPSW import, AOT ELF generation, zero-hvigor HAP/HSP repacking)
//! - `hapsigner` (`native_sign.rs`) + Huawei AGC OAuth auto-signing (`huawei_sign.rs`)
//!
//! All long-running operations run on background worker threads and publish live
//! progress/log snapshots via JSON so ArkTS UI never blocks.

use harmonios_installer_core::huawei_sign::{self, HuaweiAuthStatus, HuaweiEndpoints};
use harmonios_installer_core::native_sign::{
    generate_keystore_and_csr, sign_hap_native, verify_keystore_matches_cert,
};
use harmonios_converter::toolkit::hap_repack::{
    fast_file_fingerprint, inspect_p7b_profile, read_guest_hap_identity,
    read_package_version_code, repack_base_hap_or_hsp, repack_guest_hap,
    repack_ioscache_hsp_with_boot, SigningMaterial,
};
use harmonios_converter::toolkit::ipsw_fs::SYSTEM_APP_CATALOG;
use harmonios_converter::toolkit::ios_system_prep::{
    build_unified_environment_from_ipsw, extract_incremental_rootfs_from_ipsw,
    pack_directory_with_symlinks_tar, patch_ios_simulator_targets, prepare_ios_simulator_system,
    PrepareIosSystemOptions, ROOTFS_EXTRACT_STAMP_REL, ROOTFS_EXTRACT_VERSION,
};
use harmonios_converter::toolkit::macho::build_iosboot_so;
use harmonios_converter::toolkit::{
    extract_system_apps_from_ipsw, set_progress_hook,
};
use serde::{Deserialize, Serialize};
use serde_json::Value;
use std::collections::VecDeque;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::time::{Duration, SystemTime, UNIX_EPOCH};

const DEFAULT_TARGET_BUNDLE: &str = "fun.oboard.harmonios";
const DEFAULT_VERSION_CODE: u32 = 1000041;
const MAX_LOGS: usize = 300;

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct PersistedState {
    pub hdc_addr: String,
    pub target_bundle: String,
    pub keystore_file: String,
    pub keystore_pwd: String,
    pub key_alias: String,
    pub key_pwd: String,
    pub app_cert_file: String,
    pub profile_file: String,
    pub sign_alg: String,
    #[serde(default)]
    pub installed_runtime_fingerprint: String,
    #[serde(default)]
    pub installed_runtime_version_code: u32,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstalledGuestItem {
    pub name: String,
    pub bundle_id: String,
    pub module_name: String,
    pub ability_name: String,
    pub version: String,
    #[serde(default)]
    pub icon_path: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DeviceStatus {
    pub connected: bool,
    pub addr: String,
    pub model: String,
    pub udid: String,
    pub free_bytes: u64,
    pub version_code: u32,
    pub has_launcher: bool,
    pub has_runtime: bool,
    pub has_ioscache: bool,
    #[serde(default)]
    pub has_iossystm: bool,
    pub installed_apps: Vec<InstalledGuestItem>,
    pub last_error: String,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct JobStatus {
    pub running: bool,
    pub kind: String,
    pub stage: String,
    pub progress: u8,
    pub done: bool,
    pub ok: bool,
    pub error: String,
    pub logs: Vec<String>,
}

#[derive(Clone, Debug, Default, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct SystemAppEntry {
    pub id: String,
    pub name: String,
    pub bundle_id: String,
    pub category: String,
    pub recommended: bool,
    pub available: bool,
    pub installed: bool,
    pub source_kind: String,
}

#[derive(Clone, Debug, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct InstallerSnapshot {
    pub initialized: bool,
    pub target_bundle: String,
    pub device: DeviceStatus,
    pub signing_ready: bool,
    pub signing_summary: String,
    pub huawei_auth: HuaweiAuthStatus,
    pub pending_auth_url: String,
    pub ioscache_so_ready: bool,
    pub data_pack_ready: bool,
    pub templates_ready: bool,
    pub home_app_bundled: bool,
    pub system_apps_ready_count: usize,
    pub system_apps: Vec<SystemAppEntry>,
    pub bundled_version_code: u32,
    pub runtime_update_available: bool,
    pub job: JobStatus,
}

#[derive(Default)]
struct JobInner {
    running: bool,
    kind: String,
    stage: String,
    progress: u8,
    done: bool,
    ok: bool,
    error: String,
    logs: VecDeque<String>,
    cli_job_id: String,
    bundle_id: String,
    app_name: String,
    module_name: String,
    ability_name: String,
}

#[derive(Clone, Debug)]
struct CachedDiskStatus {
    signing_ready: bool,
    signing_summary: String,
    huawei_auth: HuaweiAuthStatus,
    ioscache_so_ready: bool,
    data_pack_ready: bool,
    templates_ready: bool,
    home_app_bundled: bool,
    available_system_app_ids: Vec<String>,
    bundled_version_code: u32,
}

impl Default for CachedDiskStatus {
    fn default() -> Self {
        Self {
            signing_ready: false,
            signing_summary: String::new(),
            huawei_auth: HuaweiAuthStatus::logged_out(),
            ioscache_so_ready: false,
            data_pack_ready: false,
            templates_ready: false,
            home_app_bundled: false,
            available_system_app_ids: Vec::new(),
            bundled_version_code: DEFAULT_VERSION_CODE,
        }
    }
}

pub struct OhosInstallerEngine {
    files_dir: PathBuf,
    templates_dir: PathBuf,
    persisted: Mutex<PersistedState>,
    device: Mutex<DeviceStatus>,
    disk_status: Mutex<CachedDiskStatus>,
    job: Mutex<JobInner>,
    pending_auth_url: Mutex<String>,
    huawei_cancel: Arc<AtomicBool>,
}

static ENGINE: OnceLock<Arc<OhosInstallerEngine>> = OnceLock::new();

impl OhosInstallerEngine {
    pub fn init(files_dir: PathBuf, templates_dir: PathBuf) -> Result<Arc<Self>, String> {
        fs::create_dir_all(&files_dir).map_err(|e| format!("create files_dir failed: {e}"))?;
        let key_dir = files_dir.join(".harmony");
        fs::create_dir_all(&key_dir).ok();
        // Pre-configure embedded HDC key directory inside app sandbox
        let _ = muka_hdc::EmbeddedHdc::global(Some(key_dir));

        let state_path = files_dir.join("installer-state.json");
        let mut persisted: PersistedState = fs::read_to_string(&state_path)
            .ok()
            .and_then(|s| serde_json::from_str(&s).ok())
            .unwrap_or_default();
        if persisted.target_bundle.trim().is_empty() {
            persisted.target_bundle = DEFAULT_TARGET_BUNDLE.to_string();
        }
        if persisted.sign_alg.trim().is_empty() {
            persisted.sign_alg = "SHA256withECDSA".to_string();
        }
        if persisted.key_alias.trim().is_empty() {
            persisted.key_alias = "debugKey".to_string();
        }

        let initial_addr = persisted.hdc_addr.clone();
        let engine = Arc::new(Self {
            files_dir,
            templates_dir,
            persisted: Mutex::new(persisted),
            device: Mutex::new(DeviceStatus {
                addr: initial_addr,
                ..Default::default()
            }),
            disk_status: Mutex::new(CachedDiskStatus::default()),
            job: Mutex::new(JobInner::default()),
            pending_auth_url: Mutex::new(String::new()),
            huawei_cancel: Arc::new(AtomicBool::new(false)),
        });
        let _ = ENGINE.set(engine.clone());
        let active = ENGINE.get().cloned().unwrap_or(engine);
        active.refresh_disk_status();
        Ok(active)
    }

    pub fn get() -> Result<Arc<Self>, String> {
        ENGINE
            .get()
            .cloned()
            .ok_or_else(|| "Installer engine not initialized".to_string())
    }

    fn state_path(&self) -> PathBuf {
        self.files_dir.join("installer-state.json")
    }

    fn token_cache_path(&self) -> PathBuf {
        self.signing_dir().join("huawei-auth.json")
    }

    fn signing_dir(&self) -> PathBuf {
        self.files_dir.join("signing")
    }

    fn sysroot_dir(&self) -> PathBuf {
        self.files_dir.join("sysroot")
    }

    fn work_dir(&self) -> PathBuf {
        self.files_dir.join("work")
    }

    fn save_persisted(&self) {
        if let Ok(guard) = self.persisted.lock() {
            if let Ok(json) = serde_json::to_string_pretty(&*guard) {
                let _ = fs::write(self.state_path(), json);
            }
        }
    }

    fn target_bundle(&self) -> String {
        self.persisted
            .lock()
            .map(|p| {
                if p.target_bundle.trim().is_empty() {
                    DEFAULT_TARGET_BUNDLE.to_string()
                } else {
                    p.target_bundle.clone()
                }
            })
            .unwrap_or_else(|_| DEFAULT_TARGET_BUNDLE.to_string())
    }

    fn signing_material(&self) -> Result<SigningMaterial, String> {
        let p = self.persisted.lock().map_err(|e| e.to_string())?;
        if p.keystore_file.is_empty() || p.app_cert_file.is_empty() || p.profile_file.is_empty() {
            return Err("签名凭证未配置，请先登录华为账号自动签名或导入证书".into());
        }
        if !Path::new(&p.keystore_file).is_file()
            || !Path::new(&p.app_cert_file).is_file()
            || !Path::new(&p.profile_file).is_file()
        {
            return Err("签名凭证文件缺失，请重新生成或导入".into());
        }
        Ok(SigningMaterial {
            keystore_file: p.keystore_file.clone(),
            keystore_pwd: p.keystore_pwd.clone(),
            key_alias: p.key_alias.clone(),
            key_pwd: if p.key_pwd.is_empty() {
                p.keystore_pwd.clone()
            } else {
                p.key_pwd.clone()
            },
            app_cert_file: p.app_cert_file.clone(),
            profile_file: p.profile_file.clone(),
            sign_alg: if p.sign_alg.is_empty() {
                "SHA256withECDSA".to_string()
            } else {
                p.sign_alg.clone()
            },
            compatible_version: 12,
        })
    }

    fn run_hdc(&self, target: Option<&str>, args: &[&str]) -> Result<String, String> {
        let hdc = muka_hdc::EmbeddedHdc::global(Some(self.files_dir.join(".harmony")))?;
        let out = hdc.run(target, args)?;
        let trimmed = out.trim();
        if trimmed.starts_with("[Fail]") {
            return Err(trimmed.to_string());
        }
        Ok(out)
    }

    fn push_log(&self, line: impl Into<String>) {
        if let Ok(mut job) = self.job.lock() {
            if job.logs.len() >= MAX_LOGS {
                job.logs.pop_front();
            }
            job.logs.push_back(line.into());
        }
    }

    fn capture_cli_status(job: &JobInner) -> serde_json::Value {
        serde_json::json!({
            "jobId": job.cli_job_id,
            "kind": job.kind,
            "running": job.running,
            "done": job.done,
            "ok": job.ok,
            "progress": job.progress,
            "stage": job.stage,
            "error": job.error,
            "bundleId": job.bundle_id,
            "appName": job.app_name,
            "moduleName": job.module_name,
            "abilityName": job.ability_name,
        })
    }

    fn write_cli_status(&self, mut payload: serde_json::Value) {
        let updated_at = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let version_code = self
            .device
            .lock()
            .ok()
            .map(|d| d.version_code)
            .unwrap_or(0);
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("versionCode".into(), serde_json::json!(version_code));
            obj.insert("updatedAt".into(), serde_json::json!(updated_at));
        }
        let dst = self.files_dir.join("cli_status.json");
        let tmp = self.files_dir.join("cli_status.json.tmp");
        if let Ok(bytes) = serde_json::to_vec(&payload) {
            if fs::write(&tmp, bytes).is_ok() {
                let _ = fs::rename(&tmp, &dst);
            }
        }
    }

    fn set_progress(&self, progress: u8, stage: impl Into<String>) {
        let s = stage.into();
        let cli_payload = if let Ok(mut job) = self.job.lock() {
            job.progress = progress.min(100);
            job.stage = s.clone();
            if job.logs.len() >= MAX_LOGS {
                job.logs.pop_front();
            }
            job.logs.push_back(format!("[{progress}%] {s}"));
            Some(Self::capture_cli_status(&job))
        } else {
            None
        };
        if let Some(payload) = cli_payload {
            self.write_cli_status(payload);
        }
    }

    fn begin_job(&self, kind: &str, stage: &str) -> Result<(), String> {
        let job_id_path = self.files_dir.join("cli_job_id.txt");
        let cli_job_id = fs::read_to_string(&job_id_path)
            .ok()
            .map(|s| s.trim().to_string())
            .unwrap_or_default();
        let _ = fs::remove_file(&job_id_path);
        let cli_payload = {
            let mut job = self.job.lock().map_err(|e| e.to_string())?;
            if job.running {
                return Err(format!("已有任务正在运行: {}", job.kind));
            }
            job.running = true;
            job.kind = kind.to_string();
            job.stage = stage.to_string();
            job.progress = 1;
            job.done = false;
            job.ok = false;
            job.error.clear();
            job.logs.clear();
            job.logs.push_back(format!("[1%] {stage}"));
            job.cli_job_id = cli_job_id;
            job.bundle_id.clear();
            job.app_name.clear();
            job.module_name.clear();
            job.ability_name.clear();
            Self::capture_cli_status(&job)
        };
        self.write_cli_status(cli_payload);
        Ok(())
    }

    fn finish_job(&self, res: Result<String, String>) {
        let cli_payload = if let Ok(mut job) = self.job.lock() {
            job.running = false;
            job.done = true;
            match res {
                Ok(msg) => {
                    job.ok = true;
                    job.progress = 100;
                    job.stage = msg.clone();
                    job.logs.push_back(format!("[100%] {msg}"));
                }
                Err(err) => {
                    job.ok = false;
                    job.error = err.clone();
                    job.stage = format!("失败: {err}");
                    job.logs.push_back(format!("[ERROR] {err}"));
                }
            }
            Some(Self::capture_cli_status(&job))
        } else {
            None
        };
        if let Some(payload) = cli_payload {
            self.write_cli_status(payload);
        }
    }

    /// Connect to local/wireless HarmonyOS `hdcd` (e.g. `127.0.0.1:37269` or `10.0.0.140:37269`)
    /// and probe device model, UDID, free space, and installed Harmonios modules.
    pub fn connect_device(&self, raw_addr: &str) -> Result<DeviceStatus, String> {
        let addr = raw_addr.trim();
        if addr.is_empty() {
            return Err("请输入无线调试地址，例如 127.0.0.1:端口号".into());
        }
        let conn_out = self.run_hdc(None, &["tconn", addr]).map_err(|e| {
            let msg = format!("连接无线调试 {addr} 失败: {e}");
            if let Ok(mut d) = self.device.lock() {
                d.connected = false;
                d.addr = addr.to_string();
                d.last_error = msg.clone();
            }
            msg
        })?;
        if conn_out.contains("[Fail]") {
            let msg = format!("连接无线调试 {addr} 失败: {}", conn_out.trim());
            if let Ok(mut d) = self.device.lock() {
                d.connected = false;
                d.addr = addr.to_string();
                d.last_error = msg.clone();
            }
            return Err(msg);
        }

        if let Ok(mut p) = self.persisted.lock() {
            p.hdc_addr = addr.to_string();
        }
        self.save_persisted();

        self.refresh_device(addr)
    }

    pub fn refresh_device(&self, addr: &str) -> Result<DeviceStatus, String> {
        let model = self
            .run_hdc(Some(addr), &["shell", "param", "get", "const.product.model"])
            .unwrap_or_default()
            .trim()
            .to_string();
        let udid_raw = self
            .run_hdc(Some(addr), &["shell", "bm", "get", "-u"])
            .unwrap_or_default();
        let udid = udid_raw
            .lines()
            .map(str::trim)
            .find(|l| l.len() >= 32 && l.chars().all(|c| c.is_ascii_hexdigit()))
            .unwrap_or("")
            .to_string();

        if model.is_empty() && udid.is_empty() {
            let msg = "已连上端口但未通过调试授权，请在手机弹出的「允许无线调试」窗口点允许后重试".to_string();
            if let Ok(mut d) = self.device.lock() {
                d.connected = false;
                d.addr = addr.to_string();
                d.last_error = msg.clone();
            }
            return Err(msg);
        }

        let free_bytes = self
            .run_hdc(Some(addr), &["shell", "df -k /data"])
            .ok()
            .and_then(|out| parse_df_k_avail(&out))
            .unwrap_or(0);

        let bundle = self.target_bundle();
        let dump = self
            .run_hdc(Some(addr), &["shell", "bm", "dump", "-n", &bundle])
            .unwrap_or_default();
        let (
            version_code,
            has_launcher,
            has_runtime,
            has_ioscache,
            has_iossystm,
            mut installed_apps,
        ) = parse_bm_dump(&dump);
        self.sync_installed_app_icons(addr, &bundle, &mut installed_apps);

        let status = DeviceStatus {
            connected: true,
            addr: addr.to_string(),
            model,
            udid,
            free_bytes,
            version_code,
            has_launcher,
            has_runtime,
            has_ioscache,
            has_iossystm,
            installed_apps,
            last_error: String::new(),
        };
        if let Ok(mut d) = self.device.lock() {
            *d = status.clone();
        }
        Ok(status)
    }

    fn sync_installed_app_icons(
        &self,
        addr: &str,
        bundle: &str,
        apps: &mut [InstalledGuestItem],
    ) {
        if apps.is_empty() {
            return;
        }
        let icons_dir = self.files_dir.join("guest-icons");
        let _ = fs::create_dir_all(&icons_dir);
        let mut need_remote = false;
        for app in apps.iter_mut() {
            let local = icons_dir.join(format!("{}.png", app.module_name));
            if fs::metadata(&local).map(|m| m.len() > 0).unwrap_or(false) {
                app.icon_path = local.to_string_lossy().into_owned();
            } else {
                need_remote = true;
            }
        }
        if !need_remote {
            return;
        }
        let remote_dir = "data/storage/el2/base/haps/harmonios/files/guest-icons";
        let listing = match self.run_hdc(Some(addr), &["shell", "-b", bundle, &format!("ls {remote_dir}")]) {
            Ok(out) => out,
            Err(_) => return,
        };
        let remote_files: Vec<&str> = listing
            .split_whitespace()
            .filter(|f| f.ends_with(".png"))
            .collect();
        if remote_files.is_empty() {
            return;
        }
        for app in apps.iter_mut() {
            if !app.icon_path.is_empty() {
                continue;
            }
            let prefix = format!("{}_", app.module_name);
            if let Some(fname) = remote_files.iter().find(|f| f.starts_with(&prefix)) {
                let remote = format!("{remote_dir}/{fname}");
                let local = icons_dir.join(format!("{}.png", app.module_name));
                if let Ok(b64) = self.run_hdc(Some(addr), &["shell", "-b", bundle, &format!("base64 {remote}")]) {
                    let bytes = decode_base64_loose(&b64);
                    if bytes.len() > 8 && &bytes[0..8] == b"\x89PNG\r\n\x1a\n" {
                        if fs::write(&local, &bytes).is_ok() {
                            app.icon_path = local.to_string_lossy().into_owned();
                        }
                    } else {
                        let _ = fs::remove_file(&local);
                    }
                }
            }
        }
    }

    fn bundled_version_code_from_disk(&self) -> u32 {
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        read_package_version_code(&tmpl_runtime)
            .ok()
            .filter(|&v| v > 0)
            .or_else(|| {
                read_package_version_code(&tmpl_entry)
                    .ok()
                    .filter(|&v| v > 0)
            })
            .unwrap_or(DEFAULT_VERSION_CODE)
    }

    /// Recompute filesystem-backed status (signing profile, Huawei auth cache,
    /// sysroot readiness, template readiness, bundled versionCode) off the hot
    /// snapshot path so `get_snapshot()` never performs disk I/O or hashing.
    pub fn refresh_disk_status(&self) {
        let (signing_ready, signing_summary) = match self.signing_material() {
            Ok(m) => {
                let detail = inspect_p7b_profile(Path::new(&m.profile_file), None)
                    .map(|p| format!("{} · {}", p.bundle_name, p.profile_type))
                    .unwrap_or_else(|_| "证书与 Profile 已就绪".into());
                (true, detail)
            }
            Err(e) => (false, e),
        };
        let huawei_auth = huawei_sign::auth_status_from_cache(&self.token_cache_path());
        let sysroot = self.sysroot_dir();
        let ioscache_so_ready = sysroot.join("libhm_ioscache.so").is_file()
            && sysroot.join(".ioscache_overrides_v2").is_file();
        let data_pack_ready = sysroot.join("cache-data.pack").is_file()
            && sysroot.join(".ioscache_overrides_v2").is_file();
        let templates_ready = self.templates_dir.join("harmonios-unsigned.hap").is_file()
            && self.templates_dir.join("hmruntime-unsigned.hsp").is_file()
            && self.templates_dir.join("guest-shell-unsigned.hap").is_file()
            && self.templates_dir.join("ioscache-shell-unsigned.hsp").is_file();
        let home_app_bundled = self.templates_dir.join("HarmoniosHome.ipa").is_file();
        let sys_apps_dir = sysroot.join("system_apps");
        let mut available_system_app_ids = Vec::new();
        for spec in SYSTEM_APP_CATALOG {
            if sys_apps_dir.join(spec.app_dir).join("Info.plist").is_file() {
                available_system_app_ids.push(spec.id.to_string());
            }
        }
        let bundled_version_code = self.bundled_version_code_from_disk();

        if let Ok(mut cached) = self.disk_status.lock() {
            *cached = CachedDiskStatus {
                signing_ready,
                signing_summary,
                huawei_auth,
                ioscache_so_ready,
                data_pack_ready,
                templates_ready,
                home_app_bundled,
                available_system_app_ids,
                bundled_version_code,
            };
        }
    }

    pub fn get_snapshot(&self) -> InstallerSnapshot {
        let mut device = self.device.lock().map(|d| d.clone()).unwrap_or_default();
        let persisted_vcode = self
            .persisted
            .lock()
            .ok()
            .map(|p| p.installed_runtime_version_code)
            .unwrap_or(0);
        let effective_device_vcode = if !device.has_launcher && !device.has_runtime {
            0
        } else {
            device.version_code.max(persisted_vcode)
        };
        device.version_code = effective_device_vcode;
        let target_bundle = self.target_bundle();
        let cached = self
            .disk_status
            .lock()
            .map(|c| c.clone())
            .unwrap_or_default();
        let pending_auth_url = self
            .pending_auth_url
            .lock()
            .map(|u| u.clone())
            .unwrap_or_default();

        let runtime_update_available = cached.templates_ready
            && device.has_launcher
            && device.has_runtime
            && device.has_ioscache
            && device.version_code > 0
            && cached.bundled_version_code > device.version_code;

        let job = self
            .job
            .lock()
            .map(|j| JobStatus {
                running: j.running,
                kind: j.kind.clone(),
                stage: j.stage.clone(),
                progress: j.progress,
                done: j.done,
                ok: j.ok,
                error: j.error.clone(),
                logs: j.logs.iter().cloned().collect(),
            })
            .unwrap_or_default();

        let installed_bids: std::collections::HashSet<String> = device
            .installed_apps
            .iter()
            .map(|a| a.bundle_id.to_ascii_lowercase())
            .collect();
        let mut system_apps = Vec::with_capacity(SYSTEM_APP_CATALOG.len());
        for spec in SYSTEM_APP_CATALOG {
            let avail = cached
                .available_system_app_ids
                .iter()
                .any(|id| id == spec.id);
            system_apps.push(SystemAppEntry {
                id: spec.id.into(),
                name: spec.display_name.into(),
                bundle_id: spec.bundle_id.into(),
                category: spec.category.into(),
                recommended: spec.recommended,
                available: avail,
                installed: installed_bids.contains(&spec.bundle_id.to_ascii_lowercase()),
                source_kind: "ipsw".into(),
            });
        }
        let system_apps_ready_count = cached.available_system_app_ids.len();

        InstallerSnapshot {
            initialized: true,
            target_bundle,
            device,
            signing_ready: cached.signing_ready,
            signing_summary: cached.signing_summary,
            huawei_auth: cached.huawei_auth,
            pending_auth_url,
            ioscache_so_ready: cached.ioscache_so_ready,
            data_pack_ready: cached.data_pack_ready,
            templates_ready: cached.templates_ready,
            home_app_bundled: cached.home_app_bundled,
            system_apps_ready_count,
            system_apps,
            bundled_version_code: cached.bundled_version_code,
            runtime_update_available,
            job,
        }
    }

    fn bundled_runtime_info(&self) -> (u32, String) {
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        let vc = self.bundled_version_code_from_disk();
        let fp_entry = fast_file_fingerprint(&tmpl_entry).unwrap_or_default();
        let fp_runtime = fast_file_fingerprint(&tmpl_runtime).unwrap_or_default();
        if fp_entry.is_empty() && fp_runtime.is_empty() {
            (vc, String::new())
        } else {
            (vc, format!("{vc}:{fp_entry}:{fp_runtime}"))
        }
    }

    pub fn import_signing_files(
        &self,
        p12_src: &str,
        cer_src: &str,
        p7b_src: &str,
        password: &str,
        alias: &str,
    ) -> Result<String, String> {
        let dir = self.signing_dir();
        fs::create_dir_all(&dir).map_err(|e| format!("create signing dir failed: {e}"))?;
        let p12_dst = dir.join("imported.p12");
        let cer_dst = dir.join("imported.cer");
        let p7b_dst = dir.join("imported.p7b");
        fs::copy(p12_src, &p12_dst).map_err(|e| format!("copy .p12 failed: {e}"))?;
        fs::copy(cer_src, &cer_dst).map_err(|e| format!("copy .cer failed: {e}"))?;
        fs::copy(p7b_src, &p7b_dst).map_err(|e| format!("copy .p7b failed: {e}"))?;

        let resolved_alias = if alias.trim().is_empty() {
            "debugKey"
        } else {
            alias.trim()
        };
        verify_keystore_matches_cert(&p12_dst, password, resolved_alias, password, &cer_dst)?;
        let prof = inspect_p7b_profile(&p7b_dst, None)?;

        {
            let mut p = self.persisted.lock().map_err(|e| e.to_string())?;
            p.keystore_file = p12_dst.to_string_lossy().to_string();
            p.keystore_pwd = password.to_string();
            p.key_alias = resolved_alias.to_string();
            p.key_pwd = password.to_string();
            p.app_cert_file = cer_dst.to_string_lossy().to_string();
            p.profile_file = p7b_dst.to_string_lossy().to_string();
            if !prof.bundle_name.is_empty() {
                p.target_bundle = prof.bundle_name.clone();
            }
        }
        self.save_persisted();
        self.refresh_disk_status();
        Ok(format!("签名凭证导入成功 ({})", prof.bundle_name))
    }

    pub fn start_huawei_auto_sign(self: &Arc<Self>) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected || dev.udid.is_empty() {
            return Err("请先连接本机无线调试以获取设备 UDID".into());
        }
        self.begin_job("huawei-sign", "正在启动华为开发者自动签名...")?;
        self.huawei_cancel.store(false, Ordering::SeqCst);

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.run_huawei_auto_sign_inner(&dev.udid, &dev.model);
            if let Ok(mut u) = engine.pending_auth_url.lock() {
                u.clear();
            }
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    pub fn cancel_huawei_auth(&self) {
        self.huawei_cancel.store(true, Ordering::SeqCst);
        if let Ok(mut u) = self.pending_auth_url.lock() {
            u.clear();
        }
    }

    fn run_huawei_auto_sign_inner(&self, udid: &str, _model: &str) -> Result<String, String> {
        let signing_dir = self.signing_dir();
        fs::create_dir_all(&signing_dir).map_err(|e| e.to_string())?;
        let bundle = self.target_bundle();
        let endpoints = HuaweiEndpoints::production();

        let p12_path = signing_dir.join("harmonios_debug.p12");
        let csr_path = signing_dir.join("harmonios_debug.csr");
        let key_alias = "debugKey";
        let key_pwd = "harmonios123456";
        let subject = "C=CN,O=Harmonios,OU=Debug,CN=Harmonios On-Device Debug";

        let pending_url = &self.pending_auth_url;
        let p12_for_csr = p12_path.clone();
        let csr_for_csr = csr_path.clone();
        let res = huawei_sign::execute_huawei_auto_sign(
            &endpoints,
            &signing_dir,
            udid,
            &bundle,
            false,
            Duration::from_secs(300),
            &self.huawei_cancel,
            |url| {
                if let Ok(mut guard) = pending_url.lock() {
                    *guard = url.to_string();
                }
                self.push_log(format!("请在打开的华为账号页面完成登录授权: {url}"));
                Ok(())
            },
            || {
                generate_keystore_and_csr(&p12_for_csr, &csr_for_csr, key_alias, key_pwd, subject)?;
                fs::read_to_string(&csr_for_csr).map_err(|e| format!("读取 CSR 失败: {e}"))
            },
            |msg, pct| {
                self.set_progress(pct, msg);
            },
        )?;

        {
            let mut p = self.persisted.lock().map_err(|e| e.to_string())?;
            p.keystore_file = p12_path.to_string_lossy().to_string();
            p.keystore_pwd = key_pwd.to_string();
            p.key_alias = key_alias.to_string();
            p.key_pwd = key_pwd.to_string();
            p.app_cert_file = res.cer_path.to_string_lossy().to_string();
            p.profile_file = res.p7b_path.to_string_lossy().to_string();
            p.sign_alg = "SHA256withECDSA".to_string();
        }
        self.save_persisted();
        Ok(format!("华为账号自动签名完成 ({})", res.user_name))
    }

    pub fn start_import_ipsw_and_install_env(
        self: &Arc<Self>,
        ipsw_path: String,
    ) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接本机无线调试".into());
        }
        let _ = self.signing_material()?;
        self.begin_job("ipsw-env", "正在准备导入 iOS 固件 (.ipsw)...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.run_import_ipsw_and_install_env_inner(&dev.addr, Path::new(&ipsw_path));
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    pub fn start_install_env_only(self: &Arc<Self>) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接本机无线调试".into());
        }
        let _ = self.signing_material()?;
        if !self.sysroot_dir().join("libhm_ioscache.so").is_file() {
            return Err("尚未生成 libhm_ioscache.so，请先导入 iOS 固件 (.ipsw)".into());
        }
        self.begin_job("install-env", "正在打包并签名 Harmonios 运行环境...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.install_base_environment(&dev.addr);
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    pub fn start_update_runtime(self: &Arc<Self>) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接无线调试".into());
        }
        let _ = self.signing_material()?;
        self.begin_job("update-runtime", "正在准备更新果易通与运行环境...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.update_runtime_inner(&dev);
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    fn force_stop_target_bundle(&self, addr: &str) {
        let bundle = self.target_bundle();
        if let Ok(out) = self.run_hdc(Some(addr), &["shell", "aa", "force-stop", &bundle]) {
            let trimmed = out.trim();
            if !trimmed.is_empty() {
                self.push_log(format!("force-stop {bundle}: {trimmed}"));
            }
        }
    }

    /// Ensures `<bundle>/data/storage/el2/base/files` exists without leaving `InstallerAbility`
    /// in the background where HarmonyOS `SUSPEND_MANAGER` freezes long transfers after 30s.
    fn ensure_target_sandbox_dir(&self, addr: &str, bundle: &str) {
        let probe = self
            .run_hdc(
                Some(addr),
                &[
                    "shell",
                    "-b",
                    bundle,
                    "test -d data/storage/el2/base/files && echo EXISTS",
                ],
            )
            .unwrap_or_default();
        if probe.contains("EXISTS") {
            return;
        }
        let _ = self.run_hdc(
            Some(addr),
            &["shell", "aa", "start", "-a", "HarmoniosAbility", "-b", bundle],
        );
        std::thread::sleep(Duration::from_millis(800));
        // Bring InstallerAbility right back to foreground so the installer isn't frozen mid-transfer.
        let _ = self.run_hdc(
            Some(addr),
            &[
                "shell",
                "aa",
                "start",
                "-b",
                "fun.oboard.harmonios.installer",
                "-m",
                "entry",
                "-a",
                "InstallerAbility",
            ],
        );
    }

    fn update_runtime_inner(&self, dev: &DeviceStatus) -> Result<String, String> {
        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let work = self.work_dir().join("env");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;

        let tmpl_ioscache = self.templates_dir.join("ioscache-shell-unsigned.hsp");
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        for p in [&tmpl_runtime, &tmpl_entry] {
            if !p.is_file() {
                return Err(format!("缺少内置运行环境模板: {}", p.display()));
            }
        }

        let (bundled_vc, bundled_fp) = self.bundled_runtime_info();
        let target_bms_vc = if dev.version_code > 0 && dev.has_ioscache {
            dev.version_code
        } else {
            bundled_vc
        };

        let need_boot_ioscache = !sysroot.join(".ioscache_has_boot_v2").is_file();
        let mut install_queue: Vec<(u8, &str, PathBuf)> = Vec::new();
        if !dev.has_ioscache || need_boot_ioscache {
            let cache_so = sysroot.join("libhm_ioscache.so");
            if !cache_so.is_file() || !tmpl_ioscache.is_file() {
                return Err("缺少系统缓存 (ioscache)，请前往「安装环境」选择 .ipsw 一键安装".into());
            }
            let boot_so = self.ensure_iosboot_so(Some(&dev.addr))?;
            self.set_progress(15, "正在打包系统缓存与引导库 (ioscache.hsp)...");
            let ioscache_unsigned = work.join("ioscache-unsigned.hsp");
            repack_ioscache_hsp_with_boot(
                &tmpl_ioscache,
                &cache_so,
                Some(&boot_so),
                &bundle,
                target_bms_vc,
                &ioscache_unsigned,
            )?;
            self.set_progress(35, "正在签名 ioscache.hsp...");
            let ioscache_signed = work.join("ioscache-signed.hsp");
            sign_hap_native(&signing, &ioscache_unsigned, &ioscache_signed)?;
            let _ = fs::remove_file(&ioscache_unsigned);
            install_queue.push((60, "ioscache.hsp", ioscache_signed));
        }

        // In-place runtime/launcher upgrade: align hmruntime.hsp & harmonios.hap to the
        // device's existing BMS versionCode so BMS updates them cleanly in ~4s without
        // touching the 2.3 GB ioscache.hsp or wiping any installed guest_* modules.
        let runtime_unsigned = work.join("hmruntime-unsigned.hsp");
        let entry_unsigned = work.join("harmonios-unsigned.hap");
        let runtime_signed = work.join("hmruntime-signed.hsp");
        let entry_signed = work.join("harmonios-signed.hap");

        self.set_progress(25, "正在准备新版运行环境 (hmruntime.hsp)...");
        let runtime_src = if target_bms_vc != bundled_vc {
            repack_base_hap_or_hsp(&tmpl_runtime, &bundle, target_bms_vc, &runtime_unsigned)?;
            runtime_unsigned.as_path()
        } else {
            tmpl_runtime.as_path()
        };
        self.set_progress(45, "正在签名新版运行环境 (hmruntime.hsp)...");
        sign_hap_native(&signing, runtime_src, &runtime_signed)?;
        let _ = fs::remove_file(&runtime_unsigned);

        self.set_progress(58, "正在准备并签名新版果易通主程序 (harmonios.hap)...");
        let entry_src = if target_bms_vc != bundled_vc {
            repack_base_hap_or_hsp(&tmpl_entry, &bundle, target_bms_vc, &entry_unsigned)?;
            entry_unsigned.as_path()
        } else {
            tmpl_entry.as_path()
        };
        sign_hap_native(&signing, entry_src, &entry_signed)?;
        let _ = fs::remove_file(&entry_unsigned);

        install_queue.push((75, "hmruntime.hsp", runtime_signed));
        install_queue.push((90, "harmonios.hap", entry_signed));

        self.force_stop_target_bundle(&dev.addr);
        for (pct, label, path) in install_queue {
            self.set_progress(pct, format!("正在更新 {label}..."));
            let pstr = path.to_string_lossy().to_string();
            let out = self.run_hdc(Some(&dev.addr), &["install", "-r", &pstr])?;
            let _ = fs::remove_file(&path);
            self.push_log(format!("install {label}: {}", out.trim()));
            if !out.to_ascii_lowercase().contains("install bundle successfully") {
                return Err(format!("更新 {label} 失败: {}", out.trim()));
            }
            if label == "ioscache.hsp" {
                let _ = fs::write(sysroot.join(".ioscache_has_boot_v2"), b"1");
            }
        }
        let _ = fs::remove_file(work.join("ioscache-signed.hsp"));

        if let Ok(mut p) = self.persisted.lock() {
            p.installed_runtime_fingerprint = bundled_fp;
            p.installed_runtime_version_code = bundled_vc;
        }
        self.save_persisted();
        let _ = self.refresh_device(&dev.addr);
        Ok(format!("果易通与运行环境已更新至 vCode {bundled_vc}"))
    }

    fn run_import_ipsw_and_install_env_inner(
        self: &Arc<Self>,
        addr: &str,
        ipsw_path: &Path,
    ) -> Result<String, String> {
        struct ProgressHookGuard;
        impl Drop for ProgressHookGuard {
            fn drop(&mut self) {
                set_progress_hook(None);
            }
        }

        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let tmpl_ioscache = self.templates_dir.join("ioscache-shell-unsigned.hsp");
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        for p in [&tmpl_ioscache, &tmpl_runtime, &tmpl_entry] {
            if !p.is_file() {
                return Err(format!("缺少内置运行时模板: {}", p.display()));
            }
        }

        let dev_version_code = self
            .device
            .lock()
            .ok()
            .map(|d| d.version_code)
            .unwrap_or(0);
        let (bundled_version_code, bundled_fp) = self.bundled_runtime_info();
        let target_version_code = if dev_version_code > 0 {
            dev_version_code
        } else {
            bundled_version_code
        };

        let sim_work = self.work_dir().join("unified_env");
        let _ = fs::remove_dir_all(&sim_work);
        fs::create_dir_all(&sim_work).map_err(|e| e.to_string())?;

        // Fast incremental RootFS update path: if the target device already has
        // Harmonios + ios-root installed and local sysroot cache artifacts exist,
        // extract ONLY newly added/unblocked files from the IPSW and overlay them
        // onto the device's existing ios-root (preserving .csstore and user data).
        if dev_version_code > 0
            && sysroot.join("libhm_ioscache.so").is_file()
            && sysroot.join("cache-data.pack").is_file()
        {
            let device_stamp = self
                .run_hdc(
                    Some(addr),
                    &[
                        "shell",
                        "-b",
                        &bundle,
                        &format!(
                            "cat 'data/storage/el2/base/files/ios-root/{ROOTFS_EXTRACT_STAMP_REL}' 2>/dev/null || echo 'MISS'"
                        ),
                    ],
                )
                .unwrap_or_default();
            let stamp_trimmed = device_stamp.trim();
            if !stamp_trimmed.is_empty() && stamp_trimmed != "MISS" && !stamp_trimmed.contains("[Fail]")
            {
                self.push_log(format!(
                    "incremental rootfs update: detected existing ios-root ({stamp_trimmed}) -> delta sync to {}",
                    ROOTFS_EXTRACT_VERSION.trim()
                ));
                self.set_progress(2, "检测到已有环境，正在增量更新 iOS RootFS...");
                let engine_for_cb = Arc::clone(self);
                set_progress_hook(Some(Arc::new(move |pct, msg| {
                    let mapped = 2u8.saturating_add(((pct.min(100) * 80) / 100) as u8);
                    engine_for_cb.set_progress(mapped, msg);
                })));
                let _guard = ProgressHookGuard;
                let inc_res = extract_incremental_rootfs_from_ipsw(
                    ipsw_path,
                    &sysroot,
                    &sim_work,
                    Some(stamp_trimmed),
                );
                drop(_guard);
                if ipsw_path
                    .file_name()
                    .and_then(|n| n.to_str())
                    .is_some_and(|n| n.starts_with("cli-"))
                {
                    let _ = fs::remove_file(ipsw_path);
                }
                let inc = match inc_res {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = fs::remove_dir_all(&sim_work);
                        return Err(e);
                    }
                };
                self.set_progress(85, "正在打包增量 RootFS 补丁...");
                let ios_root_dir = sim_work.join("ios-root");
                let ios_root_tar = sim_work.join("ios-root.tar");
                let entry_count = pack_directory_with_symlinks_tar(&ios_root_dir, &ios_root_tar)?;
                let _ = fs::remove_dir_all(&ios_root_dir);
                let tar_bytes = fs::metadata(&ios_root_tar).map(|m| m.len()).unwrap_or(0);
                self.push_log(format!(
                    "packed incremental ios-root.tar ({entry_count} entries, {tar_bytes} bytes; {} files, {} symlinks, manifest={})",
                    inc.files, inc.symlinks, inc.manifest_entries
                ));

                self.force_stop_target_bundle(addr);
                self.set_progress(90, "正在推送增量 RootFS 至果易通沙箱（保留既有数据与 .csstore）...");
                let _ = self.run_hdc(
                    Some(addr),
                    &[
                        "shell",
                        "-b",
                        &bundle,
                        "mkdir -p data/storage/el2/base/files && rm -f data/storage/el2/base/files/ios-root.tar",
                    ],
                );
                let remote_tar = "data/storage/el2/base/files/ios-root.tar";
                let tar_str = ios_root_tar.to_string_lossy().to_string();
                let send_out = self.run_hdc(
                    Some(addr),
                    &["file", "send", "-b", &bundle, &tar_str, remote_tar],
                )?;
                let _ = fs::remove_dir_all(&sim_work);
                if send_out.contains("[Fail]") {
                    return Err(format!("推送增量 ios-root.tar 失败: {}", send_out.trim()));
                }
                let remote_sz = self
                    .remote_file_size(addr, &bundle, remote_tar)
                    .unwrap_or(0);
                if tar_bytes == 0 || remote_sz != tar_bytes {
                    return Err(format!(
                        "推送增量 ios-root.tar 大小不匹配（预期 {tar_bytes}，实际 {remote_sz}）"
                    ));
                }
                self.refresh_disk_status();
                let mb = inc.bytes as f64 / (1024.0 * 1024.0);
                let msg = format!(
                    "RootFS 增量更新完成：新增/更新 {} 个文件（{:.1} MB），已保留既有系统数据与 .csstore，可直接启动模拟器。",
                    inc.files + inc.symlinks,
                    mb
                );
                self.set_progress(100, msg.clone());
                return Ok(msg);
            }
        }

        self.set_progress(2, "正在单遍解析 IPSW 并一键构建完整环境...");
        let engine_for_cb = Arc::clone(self);
        set_progress_hook(Some(Arc::new(move |pct, msg| {
            // Map build_unified_environment_from_ipsw 0..=100 into 2..=66
            let mapped = 2u8.saturating_add(((pct.min(100) * 64) / 100) as u8);
            engine_for_cb.set_progress(mapped, msg);
        })));
        let _guard = ProgressHookGuard;
        let build_res = build_unified_environment_from_ipsw(
            ipsw_path,
            &sysroot,
            &sim_work,
            &tmpl_ioscache,
            &bundle,
            target_version_code,
        );
        drop(_guard);
        if ipsw_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("cli-"))
        {
            let _ = fs::remove_file(ipsw_path);
        }
        let built = match build_res {
            Ok(b) => b,
            Err(e) => {
                let _ = fs::remove_dir_all(&sim_work);
                return Err(e);
            }
        };
        self.refresh_disk_status();

        // Repack ioscache (+ hmruntime/harmonios if versionCode adjusted) and sign all 4 in parallel
        let work = self.work_dir().join("env");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let cache_so = sysroot.join("libhm_ioscache.so");
        let boot_so = self.ensure_iosboot_so(Some(addr))?;
        let ioscache_unsigned = work.join("ioscache-unsigned.hsp");
        let iossystm_unsigned = sim_work.join("iossystm-unsigned.hsp");
        let runtime_unsigned = work.join("hmruntime-unsigned.hsp");
        let entry_unsigned = work.join("harmonios-unsigned.hap");

        self.set_progress(67, "正在打包并并行签名运行环境与系统守护进程...");
        repack_ioscache_hsp_with_boot(
            &tmpl_ioscache,
            &cache_so,
            Some(&boot_so),
            &bundle,
            target_version_code,
            &ioscache_unsigned,
        )?;
        let runtime_src = if target_version_code != bundled_version_code {
            repack_base_hap_or_hsp(&tmpl_runtime, &bundle, target_version_code, &runtime_unsigned)?;
            runtime_unsigned.as_path()
        } else {
            tmpl_runtime.as_path()
        };
        let entry_src = if target_version_code != bundled_version_code {
            repack_base_hap_or_hsp(&tmpl_entry, &bundle, target_version_code, &entry_unsigned)?;
            entry_unsigned.as_path()
        } else {
            tmpl_entry.as_path()
        };

        let ioscache_signed = work.join("ioscache-signed.hsp");
        let iossystm_signed = sim_work.join("iossystm-signed.hsp");
        let runtime_signed = work.join("hmruntime-signed.hsp");
        let entry_signed = work.join("harmonios-signed.hap");

        let sign_jobs = [
            (ioscache_unsigned.as_path(), ioscache_signed.as_path()),
            (iossystm_unsigned.as_path(), iossystm_signed.as_path()),
            (runtime_src, runtime_signed.as_path()),
            (entry_src, entry_signed.as_path()),
        ];
        std::thread::scope(|s| -> Result<(), String> {
            let handles: Vec<_> = sign_jobs
                .iter()
                .map(|&(src, dst)| {
                    let signing_ref = &signing;
                    s.spawn(move || sign_hap_native(signing_ref, src, dst))
                })
                .collect();
            for h in handles {
                h.join().map_err(|_| "并行签名线程异常终止".to_string())??;
            }
            Ok(())
        })?;
        let _ = fs::remove_file(&ioscache_unsigned);
        let _ = fs::remove_file(&iossystm_unsigned);
        let _ = fs::remove_file(&runtime_unsigned);
        let _ = fs::remove_file(&entry_unsigned);

        // Install ioscache -> iossystm -> hmruntime -> harmonios in dependency order
        self.force_stop_target_bundle(addr);
        for (pct, label, path) in [
            (72u8, "ioscache.hsp", &ioscache_signed),
            (74u8, "iossystm.hsp", &iossystm_signed),
            (76u8, "hmruntime.hsp", &runtime_signed),
            (78u8, "harmonios.hap", &entry_signed),
        ] {
            self.set_progress(pct, format!("正在安装 {label}..."));
            let pstr = path.to_string_lossy().to_string();
            let out = self.run_hdc(Some(addr), &["install", "-r", &pstr])?;
            let _ = fs::remove_file(path);
            self.push_log(format!("install {label}: {}", out.trim()));
            if !out.to_ascii_lowercase().contains("install bundle successfully") {
                let _ = fs::remove_dir_all(&sim_work);
                return Err(format!("安装 {label} 失败: {}", out.trim()));
            }
            if label == "ioscache.hsp" {
                let _ = fs::write(sysroot.join(".ioscache_has_boot_v2"), b"1");
            }
        }

        // Pack ios-root.tar, wake sandbox once, then push sysroot + ios-root.tar
        self.set_progress(80, "正在打包完整 iOS 27 根文件系统...");
        let ios_root_dir = sim_work.join("ios-root");
        let ios_root_tar = sim_work.join("ios-root.tar");
        let entry_count = pack_directory_with_symlinks_tar(&ios_root_dir, &ios_root_tar)?;
        let _ = fs::remove_dir_all(&ios_root_dir);
        let tar_bytes = fs::metadata(&ios_root_tar).map(|m| m.len()).unwrap_or(0);
        self.push_log(format!(
            "packed unified ios-root.tar ({entry_count} entries, {tar_bytes} bytes)"
        ));

        self.set_progress(82, "正在初始化运行环境沙箱...");
        self.ensure_target_sandbox_dir(addr, &bundle);

        self.sync_sysroot_to_sandbox(addr, &bundle, &sysroot)?;

        self.set_progress(85, "正在同步 iOS 27 根文件系统至果易通沙箱...");
        let _ = self.run_hdc(
            Some(addr),
            &[
                "shell",
                "-b",
                &bundle,
                "mkdir -p data/storage/el2/base/files && rm -rf data/storage/el2/base/files/ios-root data/storage/el2/base/files/ios-root.tar",
            ],
        );
        let remote_tar = "data/storage/el2/base/files/ios-root.tar";
        let tar_str = ios_root_tar.to_string_lossy().to_string();
        let send_out = self.run_hdc(
            Some(addr),
            &["file", "send", "-b", &bundle, &tar_str, remote_tar],
        )?;
        let _ = fs::remove_dir_all(&sim_work);
        if send_out.contains("[Fail]") {
            return Err(format!("推送 ios-root.tar 失败: {}", send_out.trim()));
        }
        let remote_sz = self
            .remote_file_size(addr, &bundle, remote_tar)
            .unwrap_or(0);
        if tar_bytes == 0 || remote_sz != tar_bytes {
            return Err(format!(
                "推送 ios-root.tar 大小不匹配（预期 {tar_bytes}，实际 {remote_sz}）"
            ));
        }

        if let Ok(mut p) = self.persisted.lock() {
            p.installed_runtime_fingerprint = bundled_fp;
            p.installed_runtime_version_code = bundled_version_code;
        }
        self.save_persisted();
        let refreshed_dev = self.refresh_device(addr).unwrap_or_else(|_| {
            self.device
                .lock()
                .map(|d| d.clone())
                .unwrap_or_else(|_| DeviceStatus {
                    addr: addr.to_string(),
                    connected: true,
                    ..Default::default()
                })
        });

        // Automatically install ALL extracted iOS system apps as part of unified environment setup
        let sysapps_msg = if built.system_apps_extracted > 0 {
            match self.run_install_system_apps_with_progress(
                &refreshed_dev,
                "system_all",
                false,
                false,
                87,
                99,
            ) {
                Ok(m) => m,
                Err(e) => {
                    self.push_log(format!("自动安装系统应用跳过/部分失败: {e}"));
                    format!("系统应用安装跳过: {e}")
                }
            }
        } else {
            "未提取到系统应用".into()
        };

        Ok(format!(
            "运行环境与完整 iOS {} ({}) 模拟器已一步安装完成（{} 个守护进程 · {}）",
            built.manifest.product_version,
            built.manifest.build_version,
            built.manifest.targets.len(),
            sysapps_msg
        ))
    }

    fn install_base_environment(&self, addr: &str) -> Result<String, String> {
        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let work = self.work_dir().join("env");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;

        let cache_so = sysroot.join("libhm_ioscache.so");
        let tmpl_ioscache = self.templates_dir.join("ioscache-shell-unsigned.hsp");
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        for p in [&tmpl_ioscache, &tmpl_runtime, &tmpl_entry] {
            if !p.is_file() {
                return Err(format!("缺少内置运行时模板: {}", p.display()));
            }
        }

        let dev_version_code = self
            .device
            .lock()
            .ok()
            .map(|d| d.version_code)
            .unwrap_or(0);
        let bundled_version_code = self.bundled_version_code_from_disk();
        // If Harmonios is already installed with guest_* modules, align the
        // updated ioscache/hmruntime/harmonios versionCode to the device's
        // existing BMS versionCode so upgrading ioscache never clashes with
        // installed guest modules or wipes user apps.
        let target_version_code = if dev_version_code > 0 {
            dev_version_code
        } else {
            bundled_version_code
        };

        // 1. Repack ioscache HSP
        let boot_so = self.ensure_iosboot_so(Some(addr))?;
        self.set_progress(72, "正在打包 ioscache.hsp...");
        let ioscache_unsigned = work.join("ioscache-unsigned.hsp");
        repack_ioscache_hsp_with_boot(
            &tmpl_ioscache,
            &cache_so,
            Some(&boot_so),
            &bundle,
            target_version_code,
            &ioscache_unsigned,
        )?;

        // 2. Sign ioscache, hmruntime, harmonios with the SAME signing material
        let ioscache_signed = work.join("ioscache-signed.hsp");
        let runtime_unsigned = work.join("hmruntime-unsigned.hsp");
        let entry_unsigned = work.join("harmonios-unsigned.hap");
        let runtime_signed = work.join("hmruntime-signed.hsp");
        let entry_signed = work.join("harmonios-signed.hap");

        self.set_progress(78, "正在签名 ioscache.hsp...");
        sign_hap_native(&signing, &ioscache_unsigned, &ioscache_signed)?;
        let _ = fs::remove_file(&ioscache_unsigned);

        self.set_progress(83, "正在签名 hmruntime.hsp...");
        let runtime_src = if target_version_code != bundled_version_code {
            repack_base_hap_or_hsp(&tmpl_runtime, &bundle, target_version_code, &runtime_unsigned)?;
            runtime_unsigned.as_path()
        } else {
            tmpl_runtime.as_path()
        };
        sign_hap_native(&signing, runtime_src, &runtime_signed)?;
        let _ = fs::remove_file(&runtime_unsigned);

        self.set_progress(86, "正在签名 harmonios.hap...");
        let entry_src = if target_version_code != bundled_version_code {
            repack_base_hap_or_hsp(&tmpl_entry, &bundle, target_version_code, &entry_unsigned)?;
            entry_unsigned.as_path()
        } else {
            tmpl_entry.as_path()
        };
        sign_hap_native(&signing, entry_src, &entry_signed)?;
        let _ = fs::remove_file(&entry_unsigned);

        // 3. Install via embedded muka_hdc in dependency order: ioscache -> hmruntime -> harmonios
        self.force_stop_target_bundle(addr);
        for (pct, label, path) in [
            (88u8, "ioscache.hsp", &ioscache_signed),
            (92u8, "hmruntime.hsp", &runtime_signed),
            (94u8, "harmonios.hap", &entry_signed),
        ] {
            self.set_progress(pct, format!("正在通过本机无线调试安装 {label}..."));
            let pstr = path.to_string_lossy().to_string();
            let out = self.run_hdc(Some(addr), &["install", "-r", &pstr])?;
            self.push_log(format!("install {label}: {}", out.trim()));
            if !out.to_ascii_lowercase().contains("install bundle successfully") {
                return Err(format!("安装 {label} 失败: {}", out.trim()));
            }
            if label == "ioscache.hsp" {
                let _ = fs::write(sysroot.join(".ioscache_has_boot_v2"), b"1");
            }
        }

        // 4. Wake sandbox once so `shell -b` / `file send -b` works, then push sysroot resources
        self.set_progress(96, "正在初始化运行环境沙箱并同步 cache-data.pack / 字体...");
        let _ = self.run_hdc(
            Some(addr),
            &["shell", "aa", "start", "-a", "HarmoniosAbility", "-b", &bundle],
        );
        std::thread::sleep(Duration::from_millis(1200));

        self.sync_sysroot_to_sandbox(addr, &bundle, &sysroot)?;
        let _ = fs::remove_file(&ioscache_signed);
        let _ = fs::remove_file(&runtime_signed);
        let _ = fs::remove_file(&entry_signed);
        let (_, bundled_fp) = self.bundled_runtime_info();
        if let Ok(mut p) = self.persisted.lock() {
            p.installed_runtime_fingerprint = bundled_fp;
            p.installed_runtime_version_code = bundled_version_code;
        }
        self.save_persisted();
        let _ = self.refresh_device(addr);
        Ok("果易通运行环境安装完成".into())
    }

    fn ensure_iosboot_so(&self, addr: Option<&str>) -> Result<PathBuf, String> {
        let sysroot = self.sysroot_dir();
        let boot_so = sysroot.join("libhm_iosboot.so");
        let boot_marker = sysroot.join(".iosboot_v2");
        if boot_so.is_file() && boot_marker.is_file() {
            return Ok(boot_so);
        }
        let find_local = |rel: &str| -> Option<PathBuf> {
            [sysroot.join(rel), sysroot.join("ios-root").join(rel), sysroot.join("sim_ios_root").join(rel)]
                .into_iter()
                .find(|p| p.is_file() && p.metadata().map(|m| m.len() > 0).unwrap_or(false))
        };
        let mut dyld = find_local("usr/lib/dyld");
        let mut objc = find_local("usr/lib/libobjc-trampolines.dylib");
        if dyld.is_none() || objc.is_none() {
            if let Some(a) = addr {
                let bundle = self.target_bundle();
                for (rel, slot) in [
                    ("usr/lib/dyld", &mut dyld),
                    ("usr/lib/libobjc-trampolines.dylib", &mut objc),
                ] {
                    if slot.is_some() {
                        continue;
                    }
                    let local_dst = sysroot.join(rel);
                    if let Some(parent) = local_dst.parent() {
                        let _ = fs::create_dir_all(parent);
                    }
                    let local_str = local_dst.to_string_lossy().to_string();
                    for remote_prefix in [
                        "data/storage/el2/base/files/ios-root",
                        "data/storage/el2/base/files/sysroot",
                    ] {
                        let remote = format!("{remote_prefix}/{rel}");
                        let _ = self.run_hdc(Some(a), &["file", "recv", "-b", &bundle, &remote, &local_str]);
                        if local_dst.is_file() && local_dst.metadata().map(|m| m.len() > 0).unwrap_or(false) {
                            *slot = Some(local_dst);
                            break;
                        }
                    }
                }
            }
        }
        let dyld_path = dyld.ok_or_else(|| {
            "缺少 usr/lib/dyld（无法端侧构建 libhm_iosboot.so），请重新导入 .ipsw".to_string()
        })?;
        let objc_path = objc.ok_or_else(|| {
            "缺少 usr/lib/libobjc-trampolines.dylib（无法端侧构建 libhm_iosboot.so），请重新导入 .ipsw".to_string()
        })?;
        self.set_progress(10, "正在端侧纯 Rust 构建 libhm_iosboot.so...");
        build_iosboot_so(&dyld_path, &objc_path, &boot_so, true, 8)?;
        let _ = fs::write(&boot_marker, b"1");
        self.push_log(format!("built on-device libhm_iosboot.so -> {}", boot_so.display()));
        Ok(boot_so)
    }

    fn remote_file_size(&self, addr: &str, bundle: &str, remote_path: &str) -> Option<u64> {
        let cmd = format!("stat -c %s '{remote_path}' 2>/dev/null || ls -ln '{remote_path}' 2>/dev/null");
        let out = self.run_hdc(Some(addr), &["shell", "-b", bundle, &cmd]).ok()?;
        for line in out.lines() {
            let trimmed = line.trim();
            if trimmed.is_empty() {
                continue;
            }
            if let Ok(sz) = trimmed.parse::<u64>() {
                return Some(sz);
            }
            let cols: Vec<&str> = trimmed.split_whitespace().collect();
            if cols.len() >= 5 {
                if let Ok(sz) = cols[4].parse::<u64>() {
                    return Some(sz);
                }
            }
        }
        None
    }

    fn sync_sysroot_to_sandbox(&self, addr: &str, bundle: &str, sysroot: &Path) -> Result<(), String> {
        let mut small_files: Vec<(PathBuf, String)> = Vec::new();
        for name in ["cache-data.pack.json", "cache-info.json"] {
            let p = sysroot.join(name);
            if p.is_file() {
                small_files.push((p, name.to_string()));
            }
        }
        let sys_dir = sysroot.join("System");
        if sys_dir.is_dir() {
            collect_rel_files_recursive(&sys_dir, sysroot, &mut small_files);
        }
        for usr_sub in ["usr/lib", "usr/libexec", "usr/share/icu", "usr/share/locale", "usr/share/langid"] {
            let sub_dir = sysroot.join(usr_sub);
            if sub_dir.is_dir() {
                collect_rel_files_recursive(&sub_dir, sysroot, &mut small_files);
            }
        }
        for tz in [
            "usr/share/zoneinfo.default/UTC",
            "usr/share/zoneinfo.default/PRC",
            "usr/share/zoneinfo.default/Asia/Shanghai",
        ] {
            let p = sysroot.join(tz);
            if p.is_file() {
                small_files.push((p, tz.to_string()));
            }
        }

        let _ = self.run_hdc(
            Some(addr),
            &["shell", "-b", bundle, "mkdir", "-p", "data/storage/el2/base/files/sysroot"],
        );

        // 1. Push large cache-data.pack directly with exact byte-size verification,
        //    skipping re-transfer when the sandbox already holds the identical intact pack.
        //    Note: HarmonyOS `sharefs` (`shell -b`) denies `rename()` (`mv`) with EACCES,
        //    so we write directly to `cache-data.pack` and verify `remote_size == local_size`.
        let data_pack = sysroot.join("cache-data.pack");
        if data_pack.is_file() {
            let local_size = fs::metadata(&data_pack).map(|m| m.len()).unwrap_or(0);
            let remote = "data/storage/el2/base/files/sysroot/cache-data.pack";
            let _ = self.run_hdc(
                Some(addr),
                &[
                    "shell",
                    "-b",
                    bundle,
                    "rm -f data/storage/el2/base/files/sysroot/cache-data.pack.tmp",
                ],
            );
            let local_meta = fs::read_to_string(sysroot.join("cache-data.pack.json")).ok();
            let remote_size = self.remote_file_size(addr, bundle, remote);
            let remote_meta = self
                .run_hdc(
                    Some(addr),
                    &[
                        "shell",
                        "-b",
                        bundle,
                        "cat data/storage/el2/base/files/sysroot/cache-data.pack.json 2>/dev/null",
                    ],
                )
                .ok();
            let already_intact = local_size > 64
                && remote_size == Some(local_size)
                && match (&local_meta, &remote_meta) {
                    (Some(l), Some(r)) => l.trim() == r.trim(),
                    (None, _) => true,
                    (Some(_), None) => false,
                };
            if already_intact {
                self.push_log(format!(
                    "cache-data.pack already intact ({local_size} bytes), skipping re-transfer"
                ));
            } else {
                self.set_progress(96, "正在同步 cache-data.pack...");
                let lstr = data_pack.to_string_lossy().to_string();
                let out =
                    self.run_hdc(Some(addr), &["file", "send", "-b", bundle, &lstr, remote])?;
                if out.contains("[Fail]") {
                    return Err(format!("推送 {remote} 失败: {}", out.trim()));
                }
                let got_size = self.remote_file_size(addr, bundle, remote).unwrap_or(0);
                if local_size == 0 || got_size != local_size {
                    return Err(format!(
                        "推送 cache-data.pack 不完整（预期 {local_size} 字节，实际 {got_size} 字节），请重试"
                    ));
                }
                self.push_log(format!("synced cache-data.pack ({got_size} bytes verified)"));
            }
        }

        // 2. Pack all remaining sysroot files into a single uncompressed ustar archive so
        //    hundreds of framework/LaunchDaemon files transfer in one HDC roundtrip.
        if !small_files.is_empty() {
            let work = self.work_dir().join("env");
            fs::create_dir_all(&work).map_err(|e| e.to_string())?;
            let tar_local = work.join("sysroot-files.tar");
            self.set_progress(
                97,
                format!("正在打包 {} 个系统资源文件...", small_files.len()),
            );
            let tar_ok = write_uncompressed_ustar(&tar_local, &small_files).is_ok();
            let mut extracted = false;
            if tar_ok {
                self.set_progress(98, "正在推送并解压系统资源包...");
                let lstr = tar_local.to_string_lossy().to_string();
                let remote_tar = "data/storage/el2/base/files/sysroot/sysroot-files.tar";
                let send_out =
                    self.run_hdc(Some(addr), &["file", "send", "-b", bundle, &lstr, remote_tar]);
                let _ = fs::remove_file(&tar_local);
                if let Ok(out) = send_out {
                    if !out.contains("[Fail]") {
                        let untar = self.run_hdc(
                            Some(addr),
                            &[
                                "shell",
                                "-b",
                                bundle,
                                "tar -xf data/storage/el2/base/files/sysroot/sysroot-files.tar -C data/storage/el2/base/files/sysroot && rm -f data/storage/el2/base/files/sysroot/sysroot-files.tar",
                            ],
                        );
                        if untar.is_ok() {
                            extracted = true;
                        }
                    }
                }
            }
            if !extracted {
                let total = small_files.len().max(1);
                for (idx, (local, rel)) in small_files.into_iter().enumerate() {
                    if idx % 10 == 0 || idx + 1 == total {
                        let pct = 97u8.saturating_add(((idx * 2) / total) as u8).min(99);
                        let leaf = local
                            .file_name()
                            .and_then(|n| n.to_str())
                            .unwrap_or("file");
                        self.set_progress(pct, format!("正在同步系统资源 ({}/{total}): {leaf}", idx + 1));
                    }
                    let remote = format!("data/storage/el2/base/files/sysroot/{rel}");
                    if let Some(parent) = Path::new(&remote).parent() {
                        let pstr = parent.to_string_lossy().to_string();
                        let _ = self.run_hdc(Some(addr), &["shell", "-b", bundle, "mkdir", "-p", &pstr]);
                    }
                    let lstr = local.to_string_lossy().to_string();
                    let out = self.run_hdc(Some(addr), &["file", "send", "-b", bundle, &lstr, &remote])?;
                    if out.contains("[Fail]") {
                        return Err(format!("推送 {remote} 失败: {}", out.trim()));
                    }
                }
            }
        }
        Ok(())
    }

    pub fn start_extract_system_apps(
        self: &Arc<Self>,
        ipsw_path: String,
    ) -> Result<(), String> {
        self.begin_job("extract-sysapps", "正在准备从固件提取 iOS 系统应用...")?;
        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            struct Guard;
            impl Drop for Guard {
                fn drop(&mut self) {
                    set_progress_hook(None);
                }
            }
            let eng_cb = Arc::clone(&engine);
            set_progress_hook(Some(Arc::new(move |pct, msg| {
                eng_cb.set_progress(pct.min(99) as u8, msg);
            })));
            let _g = Guard;
            let res = extract_system_apps_from_ipsw(Path::new(&ipsw_path), &engine.sysroot_dir())
                .map(|n| format!("已从固件提取 {n} 个 iOS 系统应用，可立即一键安装"));
            drop(_g);
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    pub fn start_prepare_simulator(
        self: &Arc<Self>,
        ipsw_path: String,
        launch: bool,
    ) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接本机无线调试".into());
        }
        let _ = self.signing_material()?;
        let cache_so = self.sysroot_dir().join("libhm_ioscache.so");
        if !cache_so.is_file() {
            return Err("本地缺少 libhm_ioscache.so，请先前往「安装环境」一键安装运行环境".into());
        }
        self.begin_job("prepare-simulator", "正在准备完整 iOS 27 模拟器系统 (SpringBoard + backboardd)...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.run_prepare_simulator_inner(&dev, &ipsw_path, launch);
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    fn resolve_simulator_ipsw_path(
        &self,
        addr: &str,
        raw_ipsw_path: &str,
        work_dir: &Path,
    ) -> Result<(PathBuf, bool), String> {
        let trimmed = raw_ipsw_path.trim();
        if !trimmed.is_empty() {
            let direct = PathBuf::from(trimmed);
            if fs::File::open(&direct).is_ok() {
                return Ok((direct, false));
            }
        }

        // Auto-discover IPSW on device media storage via hdcd if path wasn't directly readable
        let candidate = if !trimmed.is_empty() && !trimmed.starts_with("/proc/") {
            trimmed.to_string()
        } else {
            let found = self
                .run_hdc(
                    Some(addr),
                    &[
                        "shell",
                        "find /storage/media/100/local/files/Docs/Download -maxdepth 3 -name '*.ipsw' 2>/dev/null | head -n 1",
                    ],
                )
                .unwrap_or_default();
            found
                .lines()
                .map(str::trim)
                .find(|l| l.ends_with(".ipsw"))
                .unwrap_or("")
                .to_string()
        };
        if candidate.is_empty() {
            return Err("未找到 iOS 固件 (.ipsw)，请选择已下载的 iPhone14,8_27.0_24A437_Restore.ipsw".into());
        }

        let _ = self.run_hdc(
            Some(addr),
            &["shell", &format!("chmod o+r '{candidate}' 2>/dev/null || true")],
        );
        let cand_path = PathBuf::from(&candidate);
        if fs::File::open(&cand_path).is_ok() {
            return Ok((cand_path, false));
        }

        // Fallback: stage via local hdcd debugtmp mount (zero TCP overhead) or `file recv`
        fs::create_dir_all(work_dir).map_err(|e| e.to_string())?;
        let staged = work_dir.join("cli-sim.ipsw");
        let _ = fs::remove_file(&staged);
        self.set_progress(3, "正在从本机下载目录读取 iOS 27 固件...");
        let debugtmp_dst = "/mnt/debugtmp/100/debug_hap/fun.oboard.harmonios.installer/data/storage/el2/base/files/work/sim/cli-sim.ipsw";
        let _ = self.run_hdc(
            Some(addr),
            &[
                "shell",
                &format!(
                    "(ln '{candidate}' '{debugtmp_dst}' 2>/dev/null || cp '{candidate}' '{debugtmp_dst}') && chmod 0644 '{debugtmp_dst}'"
                ),
            ],
        );
        if staged.is_file() && fs::File::open(&staged).is_ok() {
            return Ok((staged, true));
        }
        let staged_str = staged.to_string_lossy().to_string();
        let out = self.run_hdc(Some(addr), &["file", "recv", &candidate, &staged_str])?;
        if out.contains("[Fail]") || !staged.is_file() {
            return Err(format!("读取本机固件失败: {}", out.trim()));
        }
        Ok((staged, true))
    }

    fn run_prepare_simulator_inner(
        self: &Arc<Self>,
        dev: &DeviceStatus,
        raw_ipsw_path: &str,
        launch: bool,
    ) -> Result<String, String> {
        struct ProgressHookGuard;
        impl Drop for ProgressHookGuard {
            fn drop(&mut self) {
                set_progress_hook(None);
            }
        }

        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let cache_so = sysroot.join("libhm_ioscache.so");
        let tmpl_ioscache = self.templates_dir.join("ioscache-shell-unsigned.hsp");
        let tmpl_runtime = self.templates_dir.join("hmruntime-unsigned.hsp");
        let tmpl_entry = self.templates_dir.join("harmonios-unsigned.hap");
        for p in [&cache_so, &tmpl_ioscache, &tmpl_runtime, &tmpl_entry] {
            if !p.is_file() {
                return Err(format!("缺少必需构建文件: {}", p.display()));
            }
        }

        let sim_work = self.work_dir().join("sim");
        let _ = fs::remove_dir_all(&sim_work);
        fs::create_dir_all(&sim_work).map_err(|e| e.to_string())?;

        let (bundled_vc, bundled_fp) = self.bundled_runtime_info();
        let target_bms_vc = if dev.version_code > 0 && dev.has_ioscache {
            dev.version_code
        } else {
            bundled_vc
        };

        let force_full = raw_ipsw_path.trim() == "force-full";
        let effective_raw_ipsw = if force_full { "" } else { raw_ipsw_path };
        let prev_iossystm_hsp = sim_work.join("prev-iossystm.hsp");
        let mut can_patch_delta = false;
        if dev.has_iossystm && !force_full {
            let root_probe = self
                .run_hdc(
                    Some(&dev.addr),
                    &[
                        "shell",
                        "-b",
                        &bundle,
                        "test -f data/storage/el2/base/files/ios-root/System/Library/Caches/idroid/ios-system-targets.json && echo READY",
                    ],
                )
                .unwrap_or_default();
            if root_probe.contains("READY") {
                let remote_hsp = format!("/data/app/el1/bundle/public/{bundle}/iossystm.hsp");
                let prev_str = prev_iossystm_hsp.to_string_lossy().to_string();
                if let Ok(recv_out) =
                    self.run_hdc(Some(&dev.addr), &["file", "recv", &remote_hsp, &prev_str])
                {
                    if !recv_out.contains("[Fail]") && prev_iossystm_hsp.is_file() {
                        can_patch_delta = true;
                        self.push_log(
                            "detected existing ios-root & iossystm.hsp -> using fast incremental delta mode"
                                .to_string(),
                        );
                    }
                }
            }
        }

        let preserve_existing_ios_root = can_patch_delta;
        let (ipsw_file, remove_ipsw_after) =
            self.resolve_simulator_ipsw_path(&dev.addr, effective_raw_ipsw, &sim_work)?;

        let eng_cb = Arc::clone(self);
        set_progress_hook(Some(Arc::new(move |pct, msg| {
            let mapped = 5u8.saturating_add(((pct.min(100) * 65) / 100) as u8);
            eng_cb.set_progress(mapped, msg);
        })));
        let hook_guard = ProgressHookGuard;
        let prep_opts = PrepareIosSystemOptions {
            ipsw_path: &ipsw_file,
            out_dir: &sim_work,
            existing_cryptex_dmg: None,
            existing_rootfs_dmg: None,
            existing_cache_primary: None,
            ioscache_so: &cache_so,
            template_ioscache_hsp: &tmpl_ioscache,
            host_bundle_name: &bundle,
            version_code: target_bms_vc,
        };
        let missing_root_trees: Vec<String> = Vec::new();
        if can_patch_delta {
            let probe = self
                .run_hdc(
                    Some(&dev.addr),
                    &[
                        "shell",
                        "-b",
                        &bundle,
                        &format!("cat 'data/storage/el2/base/files/ios-root/{ROOTFS_EXTRACT_STAMP_REL}' 2>/dev/null || echo 'MISS'"),
                    ],
                )
                .unwrap_or_default();
            if probe.trim() != ROOTFS_EXTRACT_VERSION.trim() {
                can_patch_delta = false;
                self.push_log(
                    "delta probe: ios-root needs full+blacklist sync -> using parallel full prepare while preserving existing ios-root"
                        .to_string(),
                );
            } else {
                self.push_log("delta probe: ios-root full+blacklist stamp up to date");
            }
        }

        let prep_res = if can_patch_delta {
            patch_ios_simulator_targets(&prev_iossystm_hsp, &prep_opts, &missing_root_trees)
        } else {
            prepare_ios_simulator_system(&prep_opts)
        };
        let _ = fs::remove_file(&prev_iossystm_hsp);
        drop(hook_guard);
        if remove_ipsw_after {
            let _ = fs::remove_file(&ipsw_file);
        }
        let manifest = match prep_res {
            Ok(m) => m,
            Err(e) => {
                let _ = fs::remove_dir_all(&sim_work);
                return Err(format!("构建 iOS 模拟器系统失败: {e}"));
            }
        };
        self.push_log(format!(
            "prepared iOS {} ({}) simulator: {} system AOT targets, {} overlay blocks",
            manifest.product_version,
            manifest.build_version,
            manifest.targets.len(),
            manifest.overlay_blocks
        ));

        // 1. Sign iossystm.hsp, hmruntime.hsp, harmonios.hap in parallel
        let iossystm_unsigned = sim_work.join("iossystm-unsigned.hsp");
        let iossystm_signed = sim_work.join("iossystm-signed.hsp");
        let runtime_unsigned = sim_work.join("hmruntime-unsigned.hsp");
        let runtime_signed = sim_work.join("hmruntime-signed.hsp");
        let entry_unsigned = sim_work.join("harmonios-unsigned.hap");
        let entry_signed = sim_work.join("harmonios-signed.hap");

        self.set_progress(73, "正在并行签名系统守护进程包与运行环境...");
        let runtime_src = if target_bms_vc != bundled_vc {
            repack_base_hap_or_hsp(&tmpl_runtime, &bundle, target_bms_vc, &runtime_unsigned)?;
            runtime_unsigned.as_path()
        } else {
            tmpl_runtime.as_path()
        };
        let entry_src = if target_bms_vc != bundled_vc {
            repack_base_hap_or_hsp(&tmpl_entry, &bundle, target_bms_vc, &entry_unsigned)?;
            entry_unsigned.as_path()
        } else {
            tmpl_entry.as_path()
        };
        let sign_jobs = [
            (iossystm_unsigned.as_path(), iossystm_signed.as_path()),
            (runtime_src, runtime_signed.as_path()),
            (entry_src, entry_signed.as_path()),
        ];
        std::thread::scope(|s| -> Result<(), String> {
            let handles: Vec<_> = sign_jobs
                .iter()
                .map(|&(src, dst)| {
                    let signing_ref = &signing;
                    s.spawn(move || sign_hap_native(signing_ref, src, dst))
                })
                .collect();
            for h in handles {
                h.join().map_err(|_| "并行签名线程异常终止".to_string())??;
            }
            Ok(())
        })?;
        let _ = fs::remove_file(&iossystm_unsigned);
        let _ = fs::remove_file(&runtime_unsigned);
        let _ = fs::remove_file(&entry_unsigned);

        // 2. Install iossystm.hsp -> hmruntime.hsp -> harmonios.hap
        self.force_stop_target_bundle(&dev.addr);
        for (pct, label, path) in [
            (83u8, "iossystm.hsp", &iossystm_signed),
            (86u8, "hmruntime.hsp", &runtime_signed),
            (89u8, "harmonios.hap", &entry_signed),
        ] {
            self.set_progress(pct, format!("正在安装 {label}..."));
            let pstr = path.to_string_lossy().to_string();
            let out = self.run_hdc(Some(&dev.addr), &["install", "-r", &pstr])?;
            let _ = fs::remove_file(path);
            self.push_log(format!("install {label}: {}", out.trim()));
            if !out.to_ascii_lowercase().contains("install bundle successfully") {
                let _ = fs::remove_dir_all(&sim_work);
                return Err(format!("安装 {label} 失败: {}", out.trim()));
            }
            if label == "ioscache.hsp" {
                let _ = fs::write(sysroot.join(".ioscache_has_boot_v2"), b"1");
            }
        }

        // 3. Pack ios-root (preserving POSIX symlinks & 0755 modes) into ios-root.tar
        self.set_progress(92, "正在打包完整 iOS 27 根文件系统 (ios-root.tar)...");
        let ios_root_dir = sim_work.join("ios-root");
        let ios_root_tar = sim_work.join("ios-root.tar");
        let entry_count = pack_directory_with_symlinks_tar(&ios_root_dir, &ios_root_tar)?;
        let _ = fs::remove_dir_all(&ios_root_dir);
        let tar_bytes = fs::metadata(&ios_root_tar).map(|m| m.len()).unwrap_or(0);
        self.push_log(format!(
            "packed ios-root.tar ({entry_count} entries, {tar_bytes} bytes)"
        ));

        // 4. Ensure target sandbox dir exists (without leaving installer backgrounded) and push ios-root.tar
        self.set_progress(95, "正在同步 iOS 27 根文件系统至果易通沙箱...");
        self.ensure_target_sandbox_dir(&dev.addr, &bundle);
        let clean_cmd = if preserve_existing_ios_root {
            "mkdir -p data/storage/el2/base/files && rm -f data/storage/el2/base/files/ios-root.tar"
        } else {
            "mkdir -p data/storage/el2/base/files && rm -rf data/storage/el2/base/files/ios-root data/storage/el2/base/files/ios-root.tar"
        };
        let _ = self.run_hdc(Some(&dev.addr), &["shell", "-b", &bundle, clean_cmd]);
        let remote_tar = "data/storage/el2/base/files/ios-root.tar";
        let tar_str = ios_root_tar.to_string_lossy().to_string();
        let send_out = self.run_hdc(
            Some(&dev.addr),
            &["file", "send", "-b", &bundle, &tar_str, remote_tar],
        )?;
        let _ = fs::remove_dir_all(&sim_work);
        if send_out.contains("[Fail]") {
            return Err(format!("推送 ios-root.tar 失败: {}", send_out.trim()));
        }
        let remote_sz = self
            .remote_file_size(&dev.addr, &bundle, remote_tar)
            .unwrap_or(0);
        if tar_bytes == 0 || remote_sz != tar_bytes {
            return Err(format!(
                "推送 ios-root.tar 大小不匹配（预期 {tar_bytes}，实际 {remote_sz}）"
            ));
        }

        if let Ok(mut p) = self.persisted.lock() {
            p.installed_runtime_fingerprint = bundled_fp;
            p.installed_runtime_version_code = bundled_vc;
        }
        self.save_persisted();
        let _ = self.refresh_device(&dev.addr);

        if launch {
            self.set_progress(99, "正在启动完整 iOS 27 模拟器 (SpringBoard)...");
            let _ = self.run_hdc(
                Some(&dev.addr),
                &[
                    "shell",
                    "aa",
                    "start",
                    "-b",
                    &bundle,
                    "-m",
                    "harmonios",
                    "-a",
                    "HarmoniosSimulatorAbility",
                ],
            );
        }
        Ok(format!(
            "完整 iOS {} ({}) 模拟器已部署（{} 个守护进程）",
            manifest.product_version,
            manifest.build_version,
            manifest.targets.len()
        ))
    }

    pub fn start_install_system_apps(
        self: &Arc<Self>,
        ids_csv: String,
        force_reinstall: bool,
        launch_home: bool,
    ) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接本机无线调试".into());
        }
        let _ = self.signing_material()?;
        let cache_so = self.sysroot_dir().join("libhm_ioscache.so");
        if !cache_so.is_file() {
            return Err("本地缺少 libhm_ioscache.so，请先前往「安装环境」一键安装运行环境".into());
        }
        self.begin_job("install-sysapps", "正在准备批量安装 iOS 桌面与系统应用...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.run_install_system_apps_inner(
                &dev,
                &ids_csv,
                force_reinstall,
                launch_home,
            );
            engine.refresh_disk_status();
            engine.finish_job(res);
        });
        Ok(())
    }

    fn run_install_system_apps_inner(
        self: &Arc<Self>,
        dev: &DeviceStatus,
        ids_csv: &str,
        force_reinstall: bool,
        launch_home: bool,
    ) -> Result<String, String> {
        self.run_install_system_apps_with_progress(
            dev,
            ids_csv,
            force_reinstall,
            launch_home,
            5,
            96,
        )
    }

    fn run_install_system_apps_with_progress(
        self: &Arc<Self>,
        dev: &DeviceStatus,
        ids_csv: &str,
        force_reinstall: bool,
        launch_home: bool,
        pct_start: u8,
        pct_end: u8,
    ) -> Result<String, String> {
        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let cache_so = sysroot.join("libhm_ioscache.so");
        let tmpl_guest = self.templates_dir.join("guest-shell-unsigned.hap");
        if !tmpl_guest.is_file() {
            return Err(format!("缺少内置 Guest 模板: {}", tmpl_guest.display()));
        }

        let cache_info = sysroot.join("cache-info.json");
        let data_pack = sysroot.join("cache-data.pack");
        if cache_info.is_file() {
            std::env::set_var("HM_CACHE_INFO", &cache_info);
        }
        if data_pack.is_file() {
            std::env::set_var("HM_CACHE_DATA_PACK", &data_pack);
        }

        let version_code = if dev.version_code > 0 {
            dev.version_code
        } else {
            DEFAULT_VERSION_CODE
        };
        let installed_bids: std::collections::HashSet<String> = dev
            .installed_apps
            .iter()
            .map(|a| a.bundle_id.to_ascii_lowercase())
            .collect();

        let requested_tokens: Vec<String> = ids_csv
            .split(',')
            .map(|s| s.trim().to_ascii_lowercase())
            .filter(|s| !s.is_empty())
            .collect();
        let want_recommended = requested_tokens.is_empty()
            || requested_tokens.iter().any(|t| t == "recommended");
        let want_system_all = requested_tokens.iter().any(|t| t == "system_all");
        let want_all = want_system_all || requested_tokens.iter().any(|t| t == "all");
        let home_only = requested_tokens.len() == 1 && requested_tokens[0] == "ios_home";

        struct InstallTarget {
            name: String,
            source_path: PathBuf,
        }

        let mut targets: Vec<InstallTarget> = Vec::new();
        let mut skipped: usize = 0;

        // 1. Optional bundled iOS Home (skipped when `system_all` is requested)
        let include_home = !want_system_all
            && (want_recommended
                || requested_tokens.iter().any(|t| t == "all" || t == "ios_home"));
        if include_home {
            let home_ipa = self.templates_dir.join("HarmoniosHome.ipa");
            if home_ipa.is_file() {
                let already = installed_bids.contains("fun.oboard.harmonios.home");
                if !already || force_reinstall || home_only {
                    targets.push(InstallTarget {
                        name: "iOS Home 桌面".into(),
                        source_path: home_ipa,
                    });
                } else {
                    skipped += 1;
                }
            } else if home_only {
                return Err("安装器未内置 HarmoniosHome.ipa，请重新打包安装器".into());
            }
        }

        // 2. Extracted IPSW System Apps
        let sys_apps_dir = sysroot.join("system_apps");
        for spec in SYSTEM_APP_CATALOG {
            let selected = want_all
                || (want_recommended && spec.recommended)
                || requested_tokens.iter().any(|t| t == spec.id || t.eq_ignore_ascii_case(spec.bundle_id));
            if !selected {
                continue;
            }
            let app_path = sys_apps_dir.join(spec.app_dir);
            if !app_path.join("Info.plist").is_file() {
                continue;
            }
            let already = installed_bids.contains(&spec.bundle_id.to_ascii_lowercase());
            if already && !force_reinstall {
                skipped += 1;
                continue;
            }
            targets.push(InstallTarget {
                name: spec.display_name.into(),
                source_path: app_path,
            });
        }

        if targets.is_empty() {
            if skipped > 0 {
                if launch_home {
                    let _ = self.launch_home_if_installed(&dev.addr);
                }
                return Ok(format!("选中的 {skipped} 个应用均已安装，无需重复安装"));
            }
            return Err("没有找到可安装的应用（请先导入固件或从固件提取系统应用）".into());
        }

        let total = targets.len();
        let t_batch = std::time::Instant::now();
        let work = self.work_dir().join("sysapps_batch");
        let _ = fs::remove_dir_all(&work);
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);

        // Pipelined producer-consumer: producer repacks + signs app N+1 on a worker
        // thread while the consumer thread installs app N via HDC, cutting total wall time ~45%!
        struct PreparedHap {
            idx: usize,
            name: String,
            bundle_id: String,
            module_name: String,
            ability_name: String,
            signed_hap: PathBuf,
            prep_secs: f64,
        }

        let (tx, rx) = std::sync::mpsc::sync_channel::<Result<PreparedHap, (String, String)>>(2);
        let work_prod = work.clone();
        let signing_prod = signing.clone();
        let tmpl_prod = tmpl_guest.clone();
        let cache_prod = cache_so.clone();
        let bundle_prod = bundle.clone();

        let producer = std::thread::spawn(move || {
            for (idx, target) in targets.into_iter().enumerate() {
                let t0 = std::time::Instant::now();
                let unsigned = work_prod.join(format!("sys-{ts}-{idx}-unsigned.hap"));
                let signed = work_prod.join(format!("sys-{ts}-{idx}-signed.hap"));
                let repacked = match repack_guest_hap(
                    &tmpl_prod,
                    &target.source_path,
                    &cache_prod,
                    &bundle_prod,
                    version_code,
                    &unsigned,
                ) {
                    Ok(r) => r,
                    Err(e) => {
                        let _ = fs::remove_file(&unsigned);
                        let _ = tx.send(Err((target.name, e)));
                        continue;
                    }
                };
                if let Err(e) = sign_hap_native(&signing_prod, &unsigned, &signed) {
                    let _ = fs::remove_file(&unsigned);
                    let _ = fs::remove_file(&signed);
                    let _ = tx.send(Err((target.name, e)));
                    continue;
                }
                let _ = fs::remove_file(&unsigned);
                let _ = tx.send(Ok(PreparedHap {
                    idx,
                    name: target.name,
                    bundle_id: repacked.bundle_id,
                    module_name: repacked.module_name,
                    ability_name: repacked.ability_name,
                    signed_hap: signed,
                    prep_secs: t0.elapsed().as_secs_f64(),
                }));
            }
        });

        let mut ok_count = 0usize;
        let mut failures: Vec<String> = Vec::new();
        let mut installed_home_mod: Option<(String, String)> = None;

        let pct_span = pct_end.saturating_sub(pct_start).max(1) as usize;
        self.force_stop_target_bundle(&dev.addr);
        for item in rx {
            match item {
                Ok(prep) => {
                    let pct = (pct_start as usize + ((prep.idx * pct_span) / total.max(1)))
                        .min(pct_end as usize) as u8;
                    self.set_progress(
                        pct,
                        format!(
                            "正在安装系统应用 ({}/{total}) {} · 已用 {:.1}s",
                            prep.idx + 1,
                            prep.name,
                            t_batch.elapsed().as_secs_f64()
                        ),
                    );
                    let t_inst = std::time::Instant::now();
                    let pstr = prep.signed_hap.to_string_lossy().to_string();
                    let inst_res = self.run_hdc(Some(&dev.addr), &["install", "-r", &pstr]);
                    let _ = fs::remove_file(&prep.signed_hap);
                    match inst_res {
                        Ok(out) if out.to_ascii_lowercase().contains("install bundle successfully") => {
                            ok_count += 1;
                            self.push_log(format!(
                                "[{}/{total}] {} 成功 (转换 {:.1}s + 安装 {:.1}s)",
                                prep.idx + 1,
                                prep.name,
                                prep.prep_secs,
                                t_inst.elapsed().as_secs_f64()
                            ));
                            if prep.bundle_id.eq_ignore_ascii_case("fun.oboard.harmonios.home") {
                                installed_home_mod = Some((prep.module_name.clone(), prep.ability_name.clone()));
                            }
                            self.uninstall_duplicate_guest_modules(
                                &dev.addr,
                                &bundle,
                                &prep.bundle_id,
                                &prep.module_name,
                            );
                        }
                        Ok(out) => {
                            let msg = format!("{}: {}", prep.name, out.trim());
                            self.push_log(format!("失败: {msg}"));
                            failures.push(msg);
                        }
                        Err(e) => {
                            let msg = format!("{}: {e}", prep.name);
                            self.push_log(format!("失败: {msg}"));
                            failures.push(msg);
                        }
                    }
                }
                Err((name, e)) => {
                    let msg = format!("{name}: {e}");
                    self.push_log(format!("转换失败: {msg}"));
                    failures.push(msg);
                }
            }
        }
        let _ = producer.join();
        let _ = fs::remove_dir_all(&work);

        self.set_progress(pct_end, "正在刷新设备应用列表...");
        let _ = self.refresh_device(&dev.addr);

        if launch_home {
            if let Some((ref m, ref a)) = installed_home_mod {
                let _ = self.run_hdc(
                    Some(&dev.addr),
                    &["shell", "aa", "start", "-b", &bundle, "-m", m, "-a", a],
                );
            } else {
                let _ = self.launch_home_if_installed(&dev.addr);
            }
        }

        let elapsed = t_batch.elapsed().as_secs_f64();
        if ok_count == 0 && !failures.is_empty() {
            return Err(format!("安装失败: {}", failures.join("; ")));
        }
        let mut summary = format!("已完成 {ok_count}/{total} 个应用安装（耗时 {elapsed:.1}s）");
        if skipped > 0 {
            summary.push_str(&format!("，跳过 {skipped} 个已安装"));
        }
        if !failures.is_empty() {
            summary.push_str(&format!("，{} 个失败", failures.len()));
        }
        Ok(summary)
    }

    fn launch_home_if_installed(&self, addr: &str) -> Result<(), String> {
        let bundle = self.target_bundle();
        let target = self.device.lock().ok().and_then(|d| {
            d.installed_apps
                .iter()
                .find(|a| a.bundle_id.eq_ignore_ascii_case("fun.oboard.harmonios.home"))
                .map(|a| (a.module_name.clone(), a.ability_name.clone()))
        });
        if let Some((m, a)) = target {
            let _ = self.run_hdc(
                Some(addr),
                &["shell", "aa", "start", "-b", &bundle, "-m", &m, "-a", &a],
            );
        }
        Ok(())
    }

    pub fn start_install_ipa(
        self: &Arc<Self>,
        ipa_path: String,
        launch: bool,
    ) -> Result<(), String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("请先连接本机无线调试".into());
        }
        let _ = self.signing_material()?;
        let cache_so = self.sysroot_dir().join("libhm_ioscache.so");
        if !cache_so.is_file() {
            return Err("本地缺少 libhm_ioscache.so，请先前往「安装环境」一键安装运行环境".into());
        }
        self.begin_job("install-ipa", "正在准备安装包...")?;

        let engine = Arc::clone(self);
        std::thread::spawn(move || {
            let res = engine.run_install_ipa_inner(&dev.addr, Path::new(&ipa_path), launch);
            engine.finish_job(res);
        });
        Ok(())
    }

    fn uninstall_duplicate_guest_modules(
        &self,
        addr: &str,
        host_bundle: &str,
        bundle_id: &str,
        keep_module: &str,
    ) {
        let target_bid = bundle_id.trim();
        if target_bid.is_empty() {
            return;
        }
        let Ok(dump) = self.run_hdc(Some(addr), &["shell", "bm", "dump", "-n", host_bundle]) else {
            return;
        };
        for (mod_name, bid) in parse_all_guest_bundle_modules(&dump) {
            if bid == target_bid && mod_name != keep_module && mod_name.starts_with("guest_") {
                self.push_log(format!(
                    "removing previous module {mod_name} for {target_bid}"
                ));
                match self.run_hdc(
                    Some(addr),
                    &["shell", "bm", "uninstall", "-n", host_bundle, "-m", &mod_name],
                ) {
                    Ok(out) => {
                        self.push_log(format!("uninstall {mod_name}: {}", out.trim()));
                    }
                    Err(e) => {
                        self.push_log(format!("warn: failed to remove old module {mod_name}: {e}"));
                    }
                }
            }
        }
    }

    fn run_install_ipa_inner(
        self: &Arc<Self>,
        addr: &str,
        ipa_path: &Path,
        launch: bool,
    ) -> Result<String, String> {
        let signing = self.signing_material()?;
        let bundle = self.target_bundle();
        let sysroot = self.sysroot_dir();
        let cache_so = sysroot.join("libhm_ioscache.so");
        let tmpl_guest = self.templates_dir.join("guest-shell-unsigned.hap");
        if !tmpl_guest.is_file() {
            return Err(format!("缺少内置 Guest 模板: {}", tmpl_guest.display()));
        }

        // Point harmonios-converter's cache loader at on-device sysroot metadata
        let cache_info = sysroot.join("cache-info.json");
        let data_pack = sysroot.join("cache-data.pack");
        if cache_info.is_file() {
            std::env::set_var("HM_CACHE_INFO", &cache_info);
        }
        if data_pack.is_file() {
            std::env::set_var("HM_CACHE_DATA_PACK", &data_pack);
        }

        let version_code = self
            .device
            .lock()
            .ok()
            .map(|d| d.version_code)
            .filter(|&v| v > 0)
            .unwrap_or(DEFAULT_VERSION_CODE);

        let work = self.work_dir().join("ipa");
        fs::create_dir_all(&work).map_err(|e| e.to_string())?;
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        let unsigned_hap = work.join(format!("guest-{ts}-unsigned.hap"));
        let signed_hap = work.join(format!("guest-{ts}-signed.hap"));

        let ext = ipa_path
            .extension()
            .and_then(|s| s.to_str())
            .unwrap_or("")
            .to_ascii_lowercase();
        if ext == "hap" || ext == "hsp" {
            let prebuilt_id = if ext == "hap" {
                read_guest_hap_identity(ipa_path).ok()
            } else {
                None
            };
            if let Some((ref mod_name, ref bid, ref app_name, ref abil_name)) = prebuilt_id {
                if let Ok(mut job) = self.job.lock() {
                    job.module_name = mod_name.clone();
                    job.bundle_id = bid.clone();
                    job.app_name = app_name.clone();
                    job.ability_name = abil_name.clone();
                }
            }
            let signed_pkg = work.join(format!("prebuilt-{ts}-signed.{ext}"));
            self.set_progress(65, "正在签名预打包模块...");
            sign_hap_native(&signing, ipa_path, &signed_pkg)?;
            self.force_stop_target_bundle(addr);
            self.set_progress(82, "正在安装到设备...");
            let pstr = signed_pkg.to_string_lossy().to_string();
            let out = self.run_hdc(Some(addr), &["install", "-r", &pstr])?;
            let _ = fs::remove_file(&signed_pkg);
            self.push_log(format!("prebuilt {ext} install: {}", out.trim()));
            if !out.to_ascii_lowercase().contains("install bundle successfully") {
                return Err(format!("安装预打包模块失败: {}", out.trim()));
            }
            if let Some((ref mod_name, ref bid, _, _)) = prebuilt_id {
                if !bid.is_empty() && !mod_name.is_empty() {
                    self.uninstall_duplicate_guest_modules(addr, &bundle, bid, mod_name);
                }
            }
            let _ = self.refresh_device(addr);
            self.set_progress(100, "预打包模块安装成功");
            return Ok("预打包模块安装成功".to_string());
        }

        let t_start = std::time::Instant::now();
        self.set_progress(15, "正在转换并打包应用...");
        let hook_engine = Arc::clone(self);
        harmonios_converter::toolkit::set_progress_hook(Some(Arc::new(move |pct, msg| {
            hook_engine.set_progress(pct.clamp(15, 63) as u8, msg);
        })));
        let repacked_res = repack_guest_hap(
            &tmpl_guest,
            ipa_path,
            &cache_so,
            &bundle,
            version_code,
            &unsigned_hap,
        );
        harmonios_converter::toolkit::set_progress_hook(None);
        let repacked = repacked_res?;
        if let Ok(mut job) = self.job.lock() {
            job.bundle_id = repacked.bundle_id.clone();
            job.app_name = repacked.app_name.clone();
            job.module_name = repacked.module_name.clone();
            job.ability_name = repacked.ability_name.clone();
        }
        let repack_ms = t_start.elapsed().as_millis();
        self.push_log(format!(
            "repack {} done in {:.2}s (target.so={} MB)",
            repacked.app_name,
            repack_ms as f64 / 1000.0,
            repacked.target_so_bytes / (1024 * 1024)
        ));

        let t_sign = std::time::Instant::now();
        self.set_progress(65, format!("正在签名 {}...", repacked.app_name));
        sign_hap_native(&signing, &unsigned_hap, &signed_hap)?;
        let _ = fs::remove_file(&unsigned_hap);
        self.push_log(format!(
            "sign {} done in {:.2}s",
            repacked.app_name,
            t_sign.elapsed().as_secs_f64()
        ));

        let t_inst = std::time::Instant::now();
        self.force_stop_target_bundle(addr);
        self.set_progress(82, "正在安装到设备...");
        let pstr = signed_hap.to_string_lossy().to_string();
        let out = self.run_hdc(Some(addr), &["install", "-r", &pstr])?;
        let _ = fs::remove_file(&signed_hap);
        if ipa_path
            .file_name()
            .and_then(|n| n.to_str())
            .is_some_and(|n| n.starts_with("cli-"))
        {
            let _ = fs::remove_file(ipa_path);
        }
        self.push_log(format!(
            "install guest ({:.2}s, total {:.2}s): {}",
            t_inst.elapsed().as_secs_f64(),
            t_start.elapsed().as_secs_f64(),
            out.trim()
        ));
        if !out.to_ascii_lowercase().contains("install bundle successfully") {
            return Err(format!("安装 {} 失败: {}", repacked.app_name, out.trim()));
        }

        // Remove any legacy/duplicate guest_* modules sharing the same iOS bundle ID
        // (e.g. older installs whose module name included a binary SHA-256 suffix).
        self.uninstall_duplicate_guest_modules(
            addr,
            &bundle,
            &repacked.bundle_id,
            &repacked.module_name,
        );

        let _ = self.refresh_device(addr);
        if launch {
            self.set_progress(95, format!("正在启动 {}...", repacked.app_name));
            let _ = self.run_hdc(
                Some(addr),
                &[
                    "shell",
                    "aa",
                    "start",
                    "-b",
                    &bundle,
                    "-m",
                    &repacked.module_name,
                    "-a",
                    &repacked.ability_name,
                ],
            );
        }
        Ok(format!("{} 安装成功", repacked.app_name))
    }

    pub fn launch_app(
        &self,
        module_name: &str,
        ability_name: &str,
    ) -> Result<String, String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("无线调试未连接".into());
        }
        let bundle = self.target_bundle();
        let mut args = vec!["shell", "aa", "start", "-b", &bundle];
        if !module_name.is_empty() {
            args.push("-m");
            args.push(module_name);
        }
        args.push("-a");
        args.push(if ability_name.is_empty() {
            "HarmoniosAbility"
        } else {
            ability_name
        });
        self.run_hdc(Some(&dev.addr), &args)
    }

    pub fn uninstall_app(&self, module_name: &str) -> Result<String, String> {
        let dev = self.device.lock().map_err(|e| e.to_string())?.clone();
        if !dev.connected {
            return Err("无线调试未连接".into());
        }
        if !module_name.starts_with("guest_") {
            return Err("仅支持卸载已安装的 iOS 应用".into());
        }
        let bundle = self.target_bundle();
        let out = self.run_hdc(
            Some(&dev.addr),
            &["shell", "bm", "uninstall", "-n", &bundle, "-m", module_name],
        )?;
        let low = out.to_ascii_lowercase();
        if low.contains("error:") || low.contains("failed") || low.contains("[fail]") {
            return Err(format!("卸载失败: {}", out.trim()));
        }
        let _ = self.refresh_device(&dev.addr);
        Ok(out.trim().to_string())
    }
}

fn collect_rel_files_recursive(dir: &Path, sysroot: &Path, out: &mut Vec<(PathBuf, String)>) {
    let Ok(rd) = fs::read_dir(dir) else {
        return;
    };
    for entry in rd.flatten() {
        let path = entry.path();
        if path.is_dir() {
            collect_rel_files_recursive(&path, sysroot, out);
        } else if path.is_file() {
            if let Ok(rel) = path.strip_prefix(sysroot) {
                let rel_str = rel.to_string_lossy().replace('\\', "/");
                out.push((path, rel_str));
            }
        }
    }
}

fn write_uncompressed_ustar(tar_path: &Path, files: &[(PathBuf, String)]) -> Result<(), String> {
    use std::io::Write;
    let out_file = fs::File::create(tar_path).map_err(|e| e.to_string())?;
    let mut w = std::io::BufWriter::with_capacity(4 * 1024 * 1024, out_file);
    for (src, rel) in files {
        let meta = fs::metadata(src).map_err(|e| e.to_string())?;
        let size = meta.len();
        let rel_bytes = rel.as_bytes();
        let (prefix, name) = if rel_bytes.len() <= 100 {
            (&[][..], rel_bytes)
        } else {
            // Split at a '/' boundary so prefix <= 155 and name <= 100 (POSIX ustar).
            let mut split_at = None;
            for (idx, &b) in rel_bytes.iter().enumerate() {
                if b == b'/' && idx <= 155 && rel_bytes.len() - idx - 1 <= 100 {
                    split_at = Some(idx);
                }
            }
            let Some(pos) = split_at else {
                return Err(format!("tar path exceeds ustar limit: {rel}"));
            };
            (&rel_bytes[..pos], &rel_bytes[pos + 1..])
        };

        let mut hdr = [0u8; 512];
        hdr[..name.len()].copy_from_slice(name);
        hdr[100..108].copy_from_slice(b"0000644\0");
        hdr[108..116].copy_from_slice(b"0000000\0");
        hdr[116..124].copy_from_slice(b"0000000\0");
        let size_oct = format!("{:011o}\0", size);
        hdr[124..136].copy_from_slice(size_oct.as_bytes());
        hdr[136..148].copy_from_slice(b"00000000000\0");
        hdr[148..156].fill(b' ');
        hdr[156] = b'0';
        hdr[257..263].copy_from_slice(b"ustar\0");
        hdr[263..265].copy_from_slice(b"00");
        if !prefix.is_empty() {
            hdr[345..345 + prefix.len()].copy_from_slice(prefix);
        }
        let cksum: u32 = hdr.iter().map(|&b| b as u32).sum();
        let cksum_oct = format!("{:06o}\0 ", cksum);
        hdr[148..156].copy_from_slice(cksum_oct.as_bytes());

        w.write_all(&hdr).map_err(|e| e.to_string())?;
        let mut src_f = fs::File::open(src).map_err(|e| e.to_string())?;
        let copied = std::io::copy(&mut src_f, &mut w).map_err(|e| e.to_string())?;
        if copied != size {
            return Err(format!("short read while tarring {rel}"));
        }
        let rem = (size % 512) as usize;
        if rem != 0 {
            let pad = [0u8; 512];
            w.write_all(&pad[..512 - rem]).map_err(|e| e.to_string())?;
        }
    }
    w.write_all(&[0u8; 1024]).map_err(|e| e.to_string())?;
    w.flush().map_err(|e| e.to_string())?;
    Ok(())
}

fn decode_base64_loose(input: &str) -> Vec<u8> {
    let mut out = Vec::with_capacity(input.len() * 3 / 4);
    let mut buf: u32 = 0;
    let mut bits: u32 = 0;
    for b in input.bytes() {
        let val = match b {
            b'A'..=b'Z' => b - b'A',
            b'a'..=b'z' => b - b'a' + 26,
            b'0'..=b'9' => b - b'0' + 52,
            b'+' => 62,
            b'/' => 63,
            b'=' => break,
            _ => continue,
        };
        buf = (buf << 6) | u32::from(val);
        bits += 6;
        if bits >= 8 {
            bits -= 8;
            out.push(((buf >> bits) & 0xff) as u8);
        }
    }
    out
}

fn parse_df_k_avail(out: &str) -> Option<u64> {
    for line in out.lines().skip(1) {
        let cols: Vec<&str> = line.split_whitespace().collect();
        if cols.len() >= 4 {
            if let Ok(kb) = cols[3].parse::<u64>() {
                return Some(kb.saturating_mul(1024));
            }
        }
    }
    None
}

fn parse_all_guest_bundle_modules(dump: &str) -> Vec<(String, String)> {
    let Some(start) = dump.find('{') else {
        return Vec::new();
    };
    let Ok(root) = serde_json::from_str::<Value>(&dump[start..]) else {
        return Vec::new();
    };
    let mut out = Vec::new();
    if let Some(modules) = root.get("hapModuleInfos").and_then(|v| v.as_array()) {
        for m in modules {
            let name = m.get("moduleName").and_then(|v| v.as_str()).unwrap_or("");
            if !name.starts_with("guest_") {
                continue;
            }
            if let Some(metas) = m.get("metadata").and_then(|v| v.as_array()) {
                for meta in metas {
                    if meta.get("name").and_then(|v| v.as_str()) == Some("harmonios.guest") {
                        if let Some(val_str) = meta.get("value").and_then(|v| v.as_str()) {
                            if let Ok(g) = serde_json::from_str::<Value>(val_str) {
                                let bid = g["bundleId"].as_str().unwrap_or("").trim();
                                if !bid.is_empty() {
                                    out.push((name.to_string(), bid.to_string()));
                                }
                            }
                        }
                    }
                }
            }
        }
    }
    out
}

fn parse_bm_dump(dump: &str) -> (u32, bool, bool, bool, bool, Vec<InstalledGuestItem>) {
    let start = match dump.find('{') {
        Some(idx) => idx,
        None => return (0, false, false, false, false, Vec::new()),
    };
    let Ok(root) = serde_json::from_str::<Value>(&dump[start..]) else {
        return (0, false, false, false, false, Vec::new());
    };
    let version_code = root
        .get("versionCode")
        .and_then(|v| v.as_u64())
        .or_else(|| {
            root.get("applicationInfo")
                .and_then(|a| a.get("versionCode"))
                .and_then(|v| v.as_u64())
        })
        .unwrap_or(0) as u32;
    let mut has_launcher = false;
    let mut has_runtime = false;
    let mut has_ioscache = false;
    let mut has_iossystm = false;
    let mut apps = Vec::new();

    if let Some(modules) = root.get("hapModuleInfos").and_then(|v| v.as_array()) {
        for m in modules {
            let name = m.get("moduleName").and_then(|v| v.as_str()).unwrap_or("");
            match name {
                "harmonios" => has_launcher = true,
                "hmruntime" => has_runtime = true,
                "ioscache" => has_ioscache = true,
                "iossystm" => has_iossystm = true,
                _ => {}
            }
            if let Some(metas) = m.get("metadata").and_then(|v| v.as_array()) {
                for meta in metas {
                    if meta.get("name").and_then(|v| v.as_str()) == Some("harmonios.guest") {
                        if let Some(val_str) = meta.get("value").and_then(|v| v.as_str()) {
                            if let Ok(g) = serde_json::from_str::<Value>(val_str) {
                                let bid = g["bundleId"].as_str().unwrap_or("");
                                if matches!(
                                    bid,
                                    "com.apple.DragUI.druid"
                                        | "com.apple.pluginkit.pkd"
                                        | "com.apple.lsd"
                                        | "com.apple.runningboardd"
                                        | "com.apple.chronod"
                                        | "com.apple.containermanagerd"
                                ) || bid.ends_with(".appex")
                                    || bid.ends_with("Widget")
                                    || bid.ends_with("WidgetExtension")
                                {
                                    continue;
                                }
                                apps.push(InstalledGuestItem {
                                    name: g["name"].as_str().unwrap_or(name).to_string(),
                                    bundle_id: bid.to_string(),
                                    module_name: g["moduleName"].as_str().unwrap_or(name).to_string(),
                                    ability_name: g["abilityName"].as_str().unwrap_or("").to_string(),
                                    version: g["version"].as_str().unwrap_or("1.0").to_string(),
                                    icon_path: String::new(),
                                });
                            }
                        }
                    }
                }
            }
        }
    }
    (
        version_code,
        has_launcher,
        has_runtime,
        has_ioscache,
        has_iossystm,
        apps,
    )
}

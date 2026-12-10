//! Fast desktop helper to repack and delegate signing+install to on-device
//! `fun.oboard.harmonios.installer` (which holds the device's active signing cert):
//! 1. `--update-runtime <hmruntime-unsigned.hsp>` at the device's current versionCode
//! 2. `<App.app>` (iOS system app) with automatic PrivateFramework cache overlays
//!    computed from the full 78-subcache `dyld_shared_cache_arm64e` vs `libhm_ioscache.so`.

use harmonios_converter::toolkit::hap_repack::{repack_base_hap_or_hsp, repack_guest_hap};
use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

fn push_and_install_via_device_installer(device: &str, local_pkg: &Path, ext: &str) -> Result<(), String> {
    const INST: &str = "fun.oboard.harmonios.installer";
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_millis())
        .unwrap_or(0);
    let job_id = format!("sys-{ts}");
    let remote_rel = format!("data/storage/el2/base/files/work/{job_id}.{ext}");
    let remote_abs = format!("/data/storage/el2/base/files/work/{job_id}.{ext}");
    let _ = Command::new("hdc")
        .args(["-t", device, "shell", "-b", INST, "mkdir", "-p", "data/storage/el2/base/files/work"])
        .output();
    let status = Command::new("hdc")
        .args(["-t", device, "file", "send", "-b", INST])
        .arg(local_pkg)
        .arg(&remote_rel)
        .status()
        .map_err(|e| format!("hdc file send: {e}"))?;
    if !status.success() {
        return Err(format!("hdc file send failed: {status}"));
    }
    let status = Command::new("hdc")
        .args([
            "-t",
            device,
            "shell",
            "aa",
            "start",
            "-a",
            "InstallerAbility",
            "-b",
            INST,
            "--ps",
            "autoInstallIpa",
            &remote_abs,
            "--ps",
            "cliJobId",
            &job_id,
        ])
        .status()
        .map_err(|e| format!("hdc aa start: {e}"))?;
    if !status.success() {
        return Err(format!("hdc aa start failed: {status}"));
    }
    for _ in 0..180 {
        std::thread::sleep(Duration::from_millis(500));
        if let Ok(out) = Command::new("hdc")
            .args([
                "-t",
                device,
                "shell",
                "-b",
                INST,
                "cat",
                "data/storage/el2/base/files/cli_status.json",
            ])
            .output()
        {
            let text = String::from_utf8_lossy(&out.stdout);
            if let Ok(v) = serde_json::from_str::<serde_json::Value>(text.trim()) {
                if v["jobId"].as_str() == Some(job_id.as_str()) {
                    let done = v["done"].as_bool().unwrap_or(false);
                    let ok = v["ok"].as_bool().unwrap_or(false);
                    let pct = v["progress"].as_u64().unwrap_or(0);
                    let stage = v["stage"].as_str().unwrap_or("");
                    let err = v["error"].as_str().unwrap_or("");
                    if done {
                        let _ = Command::new("hdc")
                            .args(["-t", device, "shell", "-b", INST, "rm", "-f", &remote_rel])
                            .status();
                        if ok {
                            eprintln!("    [{pct}%] {stage}");
                            return Ok(());
                        }
                        return Err(format!("on-device installer failed: {err} ({stage})"));
                    }
                }
            }
        }
    }
    Err("timed out waiting for on-device installer".into())
}

fn main() -> Result<(), String> {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        return Err("usage: install_system_app [--update-runtime <hsp> | <App.app>]".into());
    }
    let device = std::env::var("HM_DEVICE").unwrap_or_else(|_| "10.0.0.140:37269".into());
    let version_code: u32 = std::env::var("HM_VERSION_CODE")
        .ok()
        .and_then(|s| s.parse().ok())
        .unwrap_or(1000042);

    if args[0] == "--update-runtime" {
        let src_hsp = PathBuf::from(
            args.get(1)
                .map(String::as_str)
                .unwrap_or("hmruntime/build/default/outputs/default/hmruntime-default-unsigned.hsp"),
        );
        let unsigned = PathBuf::from("/tmp/hmruntime-repacked-unsigned.hsp");
        repack_base_hap_or_hsp(&src_hsp, "fun.oboard.harmonios", version_code, &unsigned)?;
        push_and_install_via_device_installer(&device, &unsigned, "hsp")?;
        let _ = std::fs::remove_file(&unsigned);
        eprintln!("==> Updated hmruntime HSP (versionCode={version_code}) on {device}");
        return Ok(());
    }

    let app_path = PathBuf::from(&args[0]);
    let tmpl = PathBuf::from("tools/installer/.cache/templates/guest-shell-unsigned.hap");
    let cryptex_cache = PathBuf::from(
        "/Volumes/Rave24A437.D28SystemCryptex/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e",
    );
    let full_cache = std::env::var("HM_FULL_CACHE")
        .map(PathBuf::from)
        .unwrap_or_else(|_| {
            if cryptex_cache.exists() {
                cryptex_cache
            } else {
                PathBuf::from("artifacts/ios27-system/cache/dyld_shared_cache_arm64e")
            }
        });
    let ioscache_so = PathBuf::from("ioscache/libs/arm64-v8a/libhm_ioscache.so");
    unsafe {
        std::env::set_var("HM_IOSCACHE_SO_FOR_OVERLAY", &ioscache_so);
        if std::env::var_os("HM_IOS_ROOTFS").is_none()
            && Path::new("/Volumes/Rave24A437.D28OS/System/Library/PrivateFrameworks").is_dir()
        {
            std::env::set_var("HM_IOS_ROOTFS", "/Volumes/Rave24A437.D28OS");
        }
    }

    let stem = app_path
        .file_stem()
        .and_then(|s| s.to_str())
        .unwrap_or("sysapp");
    let unsigned = PathBuf::from(format!("/tmp/hm_sys_{stem}_unsigned.hap"));

    let res = repack_guest_hap(
        &tmpl,
        &app_path,
        &full_cache,
        "fun.oboard.harmonios",
        version_code,
        &unsigned,
    )?;
    eprintln!(
        "==> Repacked {} ({}) module={} ability={} target_so={:.2} MiB",
        res.app_name,
        res.bundle_id,
        res.module_name,
        res.ability_name,
        res.target_so_bytes as f64 / (1024.0 * 1024.0)
    );
    push_and_install_via_device_installer(&device, &unsigned, "hap")?;
    let _ = std::fs::remove_file(&unsigned);
    eprintln!(
        "==> Installed {} ({}) module={} ability={} on {}",
        res.app_name, res.bundle_id, res.module_name, res.ability_name, device
    );
    Ok(())
}

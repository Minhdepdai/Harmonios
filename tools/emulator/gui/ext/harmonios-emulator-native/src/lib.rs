//! Embedded Rust native module bridging the `nsh` Mirroring GUI to the
//! shared `harmonios_runtime::host::{DeviceProfile, EmulatorSession}` kernel.

use harmonios_runtime::host::{DeviceProfile, EmulatorSession, ExecutionMode};
use nsh_core::prelude::*;
use std::path::PathBuf;
use std::process::Command;
use std::sync::OnceLock;

fn session() -> &'static EmulatorSession {
    static SESSION: OnceLock<EmulatorSession> = OnceLock::new();
    SESSION.get_or_init(|| {
        EmulatorSession::new(DeviceProfile::Iphone).expect("init EmulatorSession")
    })
}

fn find_hm_emulator_bin() -> PathBuf {
    let candidates = [
        PathBuf::from("../target/release/hm-emulator"),
        PathBuf::from("tools/emulator/target/release/hm-emulator"),
        PathBuf::from("../target/debug/hm-emulator"),
        PathBuf::from("tools/emulator/target/debug/hm-emulator"),
    ];
    for candidate in candidates {
        if candidate.exists() {
            return candidate;
        }
    }
    PathBuf::from("hm-emulator")
}

fn detect_ios273_cache() -> Option<(PathBuf, PathBuf, PathBuf)> {
    let rootfs = PathBuf::from("/tmp/hm_ios273_sysos");
    let cache = rootfs.join("System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e");
    let info_candidates = [
        PathBuf::from("../../../artifacts/ios273-sysroot/cache-info.json"),
        PathBuf::from("artifacts/ios273-sysroot/cache-info.json"),
    ];
    if !cache.exists() {
        return None;
    }
    for info in info_candidates {
        if info.exists() {
            return Some((cache, info, rootfs));
        }
    }
    None
}

#[native_module("harmonios-emulator-native")]
fn native(registry: &mut Registry) {
    registry.module::<EmulatorNative>();
}

/// Embedded Rust simulator session backed by `harmonios_runtime::host`.
#[module]
pub struct EmulatorNative;

#[module]
impl EmulatorNative {
    /// Return the current session snapshot as JSON (including `baseUrl` and `seq`).
    pub fn get_state() -> String {
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Switch display geometry between `"iphone"` and `"watch"`.
    pub fn set_profile(profile: String) -> String {
        let target = if profile.eq_ignore_ascii_case("watch") {
            DeviceProfile::Watch
        } else {
            DeviceProfile::Iphone
        };
        session().set_profile(target);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Switch kernel execution mode between `"single"` and `"multi"`.
    pub fn set_mode(mode: String) -> String {
        if let Some(parsed) = ExecutionMode::parse(&mode) {
            session().set_execution_mode(parsed);
        }
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Deliver a tap gesture at logical guest pixel coordinates `(x, y)`.
    pub fn send_tap(x: i32, y: i32) -> String {
        session().handle_tap(x, y);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Deliver a long-press gesture at logical guest pixel coordinates `(x, y)`.
    pub fn send_long_press(x: i32, y: i32) -> String {
        session().handle_long_press(x, y);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Deliver a swipe gesture from `(x1, y1)` to `(x2, y2)` with duration in ms.
    pub fn send_swipe(x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: i32) -> String {
        session().handle_swipe(x1, y1, x2, y2, duration_ms);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Deliver a virtual hardware key event (`home`, `power`, `app_switch`, `spotlight`).
    pub fn send_key(key: String) -> String {
        session().handle_key(&key);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Deliver text input to the guest session.
    pub fn send_text(text: String) -> String {
        session().handle_text(&text);
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Clear buffered guest console output.
    pub fn clear_logs() -> String {
        session().clear_logs();
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }

    /// Execute an arm64/arm64e iOS Mach-O image in an isolated `hm-emulator`
    /// worker process and feed its JSON report back into the live session.
    pub fn run_image(image_path: String) -> String {
        let path = image_path.trim();
        if path.is_empty() {
            session().append_log("ERROR: empty image path");
            session().render_frame();
            return serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into());
        }
        let bin = find_hm_emulator_bin();
        let mut cmd = Command::new(&bin);
        cmd.args([path, "--json", "--quiet"]);
        if path.ends_with("/launchd") {
            if let Some((cache, info, rootfs)) = detect_ios273_cache() {
                cmd.arg("--cache").arg(cache);
                cmd.arg("--cache-info").arg(info);
                cmd.arg("--rootfs").arg(rootfs);
                cmd.args(["--exe-path", "/sbin/launchd", "--run-ms", "500", "--max-traps", "200000"]);
                cmd.env("HM_PROBE_4CC664", "1");
            }
        }
        match cmd.output() {
            Ok(out) => {
                let stdout = String::from_utf8_lossy(&out.stdout);
                if let Ok(report) = serde_json::from_str::<serde_json::Value>(&stdout) {
                    let status = report
                        .get("status")
                        .and_then(|v| v.as_str())
                        .unwrap_or("stopped")
                        .to_string();
                    let traps = report.get("traps").and_then(|v| v.as_u64()).unwrap_or(0);
                    let tls_traps =
                        report.get("tlsTraps").and_then(|v| v.as_u64()).unwrap_or(0);
                    let pac_stripped = report
                        .get("pacStripped")
                        .or_else(|| report.pointer("/image/pacStripped"))
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0);
                    let elapsed_ms =
                        report.get("elapsedMs").and_then(|v| v.as_u64()).unwrap_or(0);
                    let returned = report.get("returned").and_then(|v| v.as_i64());
                    let console = report
                        .get("console")
                        .and_then(|v| v.as_str())
                        .unwrap_or("");
                    session().record_run_result(
                        path.to_string(),
                        status,
                        traps,
                        tls_traps,
                        pac_stripped,
                        elapsed_ms,
                        returned,
                        console,
                    );
                } else {
                    let stderr = String::from_utf8_lossy(&out.stderr);
                    session().record_run_result(
                        path.to_string(),
                        "error".into(),
                        0,
                        0,
                        0,
                        0,
                        None,
                        &format!("hm-emulator failed: {stderr}"),
                    );
                }
            }
            Err(err) => {
                session().record_run_result(
                    path.to_string(),
                    "error".into(),
                    0,
                    0,
                    0,
                    0,
                    None,
                    &format!("spawn {}: {err}", bin.display()),
                );
            }
        }
        serde_json::to_string(&session().snapshot()).unwrap_or_else(|_| "{}".into())
    }
}

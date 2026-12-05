//! Embedded Rust native backend (`nshm`) for Harmonios Inspector.
//!
//! Runs HDC device discovery, live `hilog` telemetry streaming, `/proc` CPU &
//! per-thread sampling, `hidumper` GPU/PSS memory polling, `hiperf` CPU
//! profiling with flamegraph aggregation, `uinput` remote control, and an
//! embedded localhost JPEG mirror endpoint directly inside the `nsh` host.

mod backend;
mod parsers;

use backend::Backend;
use nsh_core::prelude::*;

#[native_module("harmonios-inspector-native")]
fn native(registry: &mut Registry) {
    registry.module::<InspectorNative>();
}

/// Embedded Rust HDC telemetry, mirror, and CPU profiler backend.
#[module]
pub struct InspectorNative;

#[module]
impl InspectorNative {
    /// Discover connected HarmonyOS devices via `hdc list targets`.
    pub fn list_devices() -> String {
        let resp = Backend::global().list_devices();
        serde_json::to_string(&resp).unwrap_or_else(|_| "{\"hdcPath\":\"hdc\",\"devices\":[]}".into())
    }

    /// Connect a wireless HarmonyOS device via `hdc tconn <addr>`.
    pub fn connect_address(addr: String) -> String {
        let (ok, message) = Backend::global().connect_address(&addr);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Bind the inspector to a device target and start live telemetry + mirror server.
    pub fn select_device(target: String) -> String {
        let (ok, selected, mirror_base_url) = Backend::global().select_device(target);
        serde_json::json!({
            "ok": ok,
            "target": selected,
            "mirrorBaseUrl": mirror_base_url,
        })
        .to_string()
    }

    /// Stop background collectors for the current device and return to idle.
    pub fn disconnect_device() -> String {
        Backend::global().disconnect_device();
        "{\"ok\":true}".into()
    }

    /// Snapshot the current live telemetry state as JSON.
    pub fn get_state() -> String {
        Backend::global().get_state_json()
    }

    /// Query filtered live `hilog` entries as JSON.
    pub fn get_logs(tag: String, level: String, query: String) -> String {
        Backend::global().get_logs_json(&tag, &level, &query)
    }

    /// Clear buffered `hilog` entries.
    pub fn clear_logs() -> bool {
        Backend::global().clear_logs()
    }

    /// Start an on-device `hiperf` CPU profiling capture (`tid == 0` profiles the whole host PID).
    pub fn start_profile(duration: u32, frequency: u32, tid: u32) -> String {
        let (ok, message) = Backend::global().start_profile(duration, frequency, tid);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }

    /// Retrieve the latest `hiperf` profiler status and flamegraph/hotspots JSON.
    pub fn get_profile_result() -> String {
        Backend::global().get_profile_result_json()
    }

    /// Inject a touch tap at device pixel coordinates `(x, y)`.
    pub fn send_tap(x: i32, y: i32) -> String {
        let (ok, msg) = Backend::global().run_shell_async(format!("uinput -T -c {x} {y}"));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject a touch swipe from `(x1, y1)` to `(x2, y2)`.
    pub fn send_swipe(x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: i32) -> String {
        let dur = duration_ms.clamp(50, 2000);
        let (ok, msg) = Backend::global().run_shell_async(format!("uinput -T -m {x1} {y1} {x2} {y2} {dur}"));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject a hardware key (`home`, `back`, `enter`, `delete`).
    pub fn send_key(key: String) -> String {
        let code = match key.as_str() {
            "home" => "1",
            "back" => "2",
            "enter" => "2054",
            "delete" => "2055",
            _ => return "{\"ok\":false,\"message\":\"unknown key\"}".into(),
        };
        let (ok, msg) = Backend::global().run_shell_async(format!("uinput -K -c {code}"));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject UTF-8 text into the currently focused field.
    pub fn send_text(text: String) -> String {
        let clean = text.replace('"', "").replace('\'', "");
        if clean.is_empty() {
            return "{\"ok\":false,\"message\":\"empty text\"}".into();
        }
        let (ok, msg) = Backend::global()
            .run_shell_async(format!("uitest uiInput inputText 1 1 \"{clean}\""));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Launch an installed Harmonios guest module & ability.
    pub fn launch_app(module: String, ability: String) -> String {
        if module.is_empty() || ability.is_empty() {
            return "{\"ok\":false,\"message\":\"missing module/ability\"}".into();
        }
        let (ok, msg) = Backend::global()
            .run_shell_async(format!("aa start -b fun.oboard.hamintosh -m {module} -a {ability}"));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Force-stop the Harmonios host process (`fun.oboard.hamintosh`).
    pub fn stop_host() -> String {
        let (ok, msg) = Backend::global()
            .run_shell_async("aa force-stop fun.oboard.hamintosh".into());
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Refresh the list of installed Harmonios guest modules.
    pub fn refresh_apps() -> String {
        let apps = Backend::global().refresh_apps();
        serde_json::json!({ "ok": true, "apps": apps }).to_string()
    }

    /// Write a Harmonios runtime control flag file on the device.
    pub fn set_flag(name: String, value: String) -> String {
        let (ok, message) = Backend::global().set_flag(&name, &value);
        serde_json::json!({ "ok": ok, "message": message }).to_string()
    }
}

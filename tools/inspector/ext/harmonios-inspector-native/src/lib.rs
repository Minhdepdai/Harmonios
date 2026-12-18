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

    /// Query captured live network requests (`NSURLSession`, `WKWebView`, `DNS`) as JSON.
    pub fn get_network_requests(filter_type: String, query: String) -> String {
        Backend::global().get_network_requests_json(&filter_type, &query)
    }

    /// Clear captured network request history.
    pub fn clear_network_requests() -> bool {
        Backend::global().clear_network_requests()
    }

    /// Pause or resume live network request recording.
    pub fn set_network_recording(enabled: bool) -> bool {
        Backend::global().set_network_recording(enabled)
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

    /// Inject a touch tap at device pixel coordinates `(x, y)` via `uitest uiInput click`.
    pub fn send_tap(x: i32, y: i32) -> String {
        let (ok, msg) = Backend::global().run_input_async(
            format!("uitest uiInput click {x} {y}"),
            Some(format!("uinput -T -c {x} {y}")),
        );
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject a long press at device pixel coordinates `(x, y)` via `uitest uiInput longClick`.
    pub fn send_long_press(x: i32, y: i32) -> String {
        let (ok, msg) = Backend::global().run_input_async(
            format!("uitest uiInput longClick {x} {y}"),
            Some(format!("uinput -T -m {x} {y} {x} {y} 650")),
        );
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject a touch swipe from `(x1, y1)` to `(x2, y2)` via `uitest uiInput swipe`.
    pub fn send_swipe(x1: i32, y1: i32, x2: i32, y2: i32, duration_ms: i32) -> String {
        let dur = duration_ms.clamp(80, 2000);
        let dist = (((x2 - x1) as f64).hypot((y2 - y1) as f64)).max(40.0);
        let velocity = ((dist / (dur as f64 / 1000.0)).round() as i32).clamp(250, 12000);
        let (ok, msg) = Backend::global().run_input_async(
            format!("uitest uiInput swipe {x1} {y1} {x2} {y2} {velocity}"),
            Some(format!("uinput -T -m {x1} {y1} {x2} {y2} {dur}")),
        );
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject a hardware/system key (`home`, `back`, `power`, `app_switch`, `enter`, `delete`, `vol_up`, `vol_down`).
    pub fn send_key(key: String) -> String {
        let (primary, fallback) = match key.as_str() {
            "home" => ("uitest uiInput keyEvent Home", "uinput -K -c 1"),
            "back" => ("uitest uiInput keyEvent Back", "uinput -K -c 2"),
            "power" => ("uitest uiInput keyEvent Power", "uinput -K -c 18"),
            "app_switch" => ("uitest uiInput keyEvent 2078", "uinput -K -c 2078"),
            "enter" => ("uitest uiInput keyEvent 2054", "uinput -K -c 2054"),
            "delete" => ("uitest uiInput keyEvent 2055", "uinput -K -c 2055"),
            "vol_up" => ("uitest uiInput keyEvent 16", "uinput -K -c 16"),
            "vol_down" => ("uitest uiInput keyEvent 17", "uinput -K -c 17"),
            _ => return "{\"ok\":false,\"message\":\"unknown key\"}".into(),
        };
        let (ok, msg) = Backend::global()
            .run_input_async(primary.to_string(), Some(fallback.to_string()));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Inject UTF-8 text into the currently focused field via `uitest uiInput text`.
    pub fn send_text(text: String) -> String {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return "{\"ok\":false,\"message\":\"empty text\"}".into();
        }
        let escaped = trimmed.replace('\'', "'\\''");
        let (ok, msg) = Backend::global().run_input_async(
            format!("uitest uiInput text '{escaped}'"),
            Some(format!("uinput -T '{escaped}'")),
        );
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Configure background mirror capture thread (`active` & inter-frame sleep `interval_ms`).
    pub fn set_mirror_config(active: bool, interval_ms: u32) -> bool {
        Backend::global().set_mirror_config(active, interval_ms);
        true
    }

    /// Wake the background mirror thread immediately to capture a fresh frame now.
    pub fn trigger_mirror_capture() -> bool {
        Backend::global().wake_mirror();
        true
    }

    /// Fast non-blocking snapshot of latest mirror frame metadata (seq, dimensions, size, fps).
    pub fn get_mirror_meta() -> String {
        Backend::global().get_mirror_meta_json()
    }

    /// Save the latest mirror JPEG frame to ~/Downloads.
    pub fn save_screenshot() -> String {
        let (ok, path, bytes) = Backend::global().save_screenshot();
        serde_json::json!({ "ok": ok, "path": path, "bytes": bytes }).to_string()
    }

    /// Launch an installed Harmonios guest module & ability.
    pub fn launch_app(module: String, ability: String) -> String {
        if module.is_empty() || ability.is_empty() {
            return "{\"ok\":false,\"message\":\"missing module/ability\"}".into();
        }
        let (ok, msg) = Backend::global()
            .run_shell_async(format!("aa start -b fun.oboard.harmonios -m {module} -a {ability}"));
        serde_json::json!({ "ok": ok, "message": msg }).to_string()
    }

    /// Force-stop the Harmonios host process (`fun.oboard.harmonios`).
    pub fn stop_host() -> String {
        let (ok, msg) = Backend::global()
            .run_shell_async("aa force-stop fun.oboard.harmonios".into());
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

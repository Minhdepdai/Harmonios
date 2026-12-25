use std::sync::atomic::{AtomicBool, AtomicI64, Ordering};
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcDecoder, XpcReplyBuilder};

/// Seconds between Unix epoch (1970-01-01) and Apple CoreFoundation reference
/// epoch (2001-01-01 00:00:00 UTC).
const APPLE_REFERENCE_EPOCH_OFFSET_SECS: f64 = 978_307_200.0;

/// Native in-process replacement for iOS `timed` (`com.apple.timed.xpc`).
///
/// Serves `CoreTime.framework` XPC commands directly from the host OS clock
/// and timezone, avoiding a dedicated virtual `timed` process while keeping
/// system time, automatic time flags, and RTC reset queries accurate.
#[derive(Debug)]
pub struct NativeTimedEngine {
    boot_instant: Instant,
    auto_time_enabled: AtomicBool,
    auto_tz_enabled: AtomicBool,
    /// Optional manual time offset in milliseconds relative to host wall clock.
    manual_offset_ms: AtomicI64,
}

impl Default for NativeTimedEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl NativeTimedEngine {
    pub fn new() -> Self {
        Self {
            boot_instant: Instant::now(),
            auto_time_enabled: AtomicBool::new(true),
            auto_tz_enabled: AtomicBool::new(true),
            manual_offset_ms: AtomicI64::new(0),
        }
    }

    fn current_mach_time_secs(&self) -> f64 {
        #[cfg(unix)]
        {
            #[repr(C)]
            struct Timespec {
                tv_sec: i64,
                tv_nsec: i64,
            }
            unsafe extern "C" {
                fn clock_gettime(clk_id: i32, tp: *mut Timespec) -> i32;
            }
            #[cfg(target_os = "macos")]
            const CLOCK_MONOTONIC: i32 = 6;
            #[cfg(not(target_os = "macos"))]
            const CLOCK_MONOTONIC: i32 = 1;
            let mut ts = Timespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) } == 0 {
                return (ts.tv_sec as f64) + (ts.tv_nsec as f64) * 1e-9;
            }
        }
        self.boot_instant.elapsed().as_secs_f64()
    }

    fn current_apple_reference_time(&self) -> f64 {
        let unix_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs_f64())
            .unwrap_or(APPLE_REFERENCE_EPOCH_OFFSET_SECS);
        let offset_secs = (self.manual_offset_ms.load(Ordering::Relaxed) as f64) / 1000.0;
        (unix_secs - APPLE_REFERENCE_EPOCH_OFFSET_SECS) + offset_secs
    }

    fn extract_zoneinfo_name(path: &str) -> Option<String> {
        let (_, tz) = path.rsplit_once("zoneinfo/")?;
        let tz = tz.trim().trim_start_matches('/');
        if !tz.is_empty() && !tz.contains("..") {
            Some(tz.to_string())
        } else {
            None
        }
    }

    fn current_timezone_name() -> String {
        if let Ok(tz) = std::env::var("TZ") {
            let trimmed = tz.trim().trim_start_matches(':');
            if let Some(zone) = Self::extract_zoneinfo_name(trimmed) {
                return zone;
            }
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        if let Ok(target) = std::fs::read_link("/etc/localtime") {
            if let Some(zone) = target.to_str().and_then(Self::extract_zoneinfo_name) {
                return zone;
            }
        }
        if let Ok(canonical) = std::fs::canonicalize("/etc/localtime") {
            if let Some(zone) = canonical.to_str().and_then(Self::extract_zoneinfo_name) {
                return zone;
            }
        }
        if let Ok(contents) = std::fs::read_to_string("/etc/timezone") {
            let trimmed = contents.trim();
            if !trimmed.is_empty() {
                return trimmed.to_string();
            }
        }
        "UTC".to_string()
    }

    /// Handle an XPC message sent to `com.apple.timed.xpc`.
    /// Returns `Some(reply_bytes)` when `reply_port != 0`.
    pub fn handle_message(&self, payload: Option<&[u8]>, reply_port: u32) -> Option<Vec<u8>> {
        let root = payload.and_then(XpcDecoder::parse_root);
        let cmd = root
            .and_then(|r| XpcDecoder::dictionary_get(r, b"TMCommand"))
            .and_then(XpcDecoder::string)
            .map(|s| s.trim_end_matches('\0'));

        // Apply state-mutating commands even if fire-and-forget.
        if let (Some(r), Some(command)) = (root, cmd) {
            match command {
                "TMSetAutomaticTimeEnabled" => {
                    if let Some(v) = XpcDecoder::dictionary_get(r, b"TMAutomaticTimeEnabled")
                        .or_else(|| XpcDecoder::dictionary_get(r, b"TMValue"))
                        .and_then(XpcDecoder::bool_val)
                    {
                        self.auto_time_enabled.store(v, Ordering::Relaxed);
                    }
                }
                "TMSetAutomaticTimeZoneEnabled" => {
                    if let Some(v) = XpcDecoder::dictionary_get(r, b"TMAutomaticTimeZoneEnabled")
                        .or_else(|| XpcDecoder::dictionary_get(r, b"TMValue"))
                        .and_then(XpcDecoder::bool_val)
                    {
                        self.auto_tz_enabled.store(v, Ordering::Relaxed);
                    }
                }
                "TMSetManualTime" => {
                    if let Some(target_cf_secs) = XpcDecoder::dictionary_get(r, b"TMCurrentTime")
                        .and_then(XpcDecoder::double)
                    {
                        let host_cf_secs = SystemTime::now()
                            .duration_since(UNIX_EPOCH)
                            .map(|d| d.as_secs_f64() - APPLE_REFERENCE_EPOCH_OFFSET_SECS)
                            .unwrap_or(0.0);
                        let delta_ms = ((target_cf_secs - host_cf_secs) * 1000.0) as i64;
                        self.manual_offset_ms.store(delta_ms, Ordering::Relaxed);
                    }
                }
                _ => {}
            }
        }

        if reply_port == 0 {
            return None;
        }

        let mut buf = [0u8; 512];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, reply_port)?;
        b.set_message_id(0x2000_0000);

        match cmd {
            Some("TMGetReferenceTime" | "TMGetCurrentTime" | "TMFetchNTP") => {
                let now_cf = self.current_apple_reference_time();
                let mach_time = self.current_mach_time_secs();
                b.put_double(b"TMCurrentTime", now_cf)?;
                b.put_double(b"TMTimeError", 0.001)?;
                b.put_double(b"TMMachTime", mach_time)?;
                b.put_bool(b"TMReliability", true)?;
            }
            Some("TMIsAutomaticTimeEnabled") => {
                let enabled = self.auto_time_enabled.load(Ordering::Relaxed);
                b.put_bool(b"TMAutomaticTimeEnabled", enabled)?;
                b.put_bool(b"TMValue", enabled)?;
            }
            Some("TMIsAutomaticTimeZoneEnabled") => {
                let enabled = self.auto_tz_enabled.load(Ordering::Relaxed);
                b.put_bool(b"TMAutomaticTimeZoneEnabled", enabled)?;
                b.put_bool(b"TMValue", enabled)?;
            }
            Some("TMIsBBTimeActive") => {
                b.put_bool(b"TMValue", false)?;
            }
            Some("TMGetRTCResetCount") => {
                b.put_int64(b"TMRTCResetCount", 0)?;
                b.put_int64(b"TMValue", 0)?;
            }
            Some("TMGetTimeZone") => {
                let tz = Self::current_timezone_name();
                b.put_string(b"TMTimeZone", tz.as_bytes())?;
            }
            _ => {
                // Unknown or setter command: return an empty success dictionary.
            }
        }

        let len = b.finish()?;
        Some(buf[..len].to_vec())
    }
}

/// `SystemService` adapter for single-process mode compatibility.
#[derive(Debug, Default)]
pub struct TimedService {
    engine: NativeTimedEngine,
}

impl SystemService for TimedService {
    fn name(&self) -> &'static str {
        "com.apple.timed.xpc"
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        connections.contains(&remote_dest)
            && XpcDecoder::parse_root(payload)
                .and_then(|r| XpcDecoder::dictionary_get(r, b"TMCommand"))
                .is_some()
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let reply = self.engine.handle_message(Some(payload), reply_port)?;
        if reply.len() > reply_buf.len() {
            return None;
        }
        reply_buf[..reply.len()].copy_from_slice(&reply);
        Some(reply.len())
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_cmd(cmd: &str) -> Vec<u8> {
        let mut buf = [0u8; 256];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, 0).unwrap();
        b.put_string(b"TMCommand", cmd.as_bytes()).unwrap();
        let len = b.finish().unwrap();
        buf[24..len].to_vec()
    }

    #[test]
    fn get_reference_time_returns_valid_apple_epoch_and_reliability() {
        let engine = NativeTimedEngine::new();
        let req = build_cmd("TMGetReferenceTime");
        let reply = engine.handle_message(Some(&req), 0x203).expect("reply");
        let root = XpcDecoder::parse_root(&reply[24..]).expect("xpc root");
        let cf_time =
            XpcDecoder::double(XpcDecoder::dictionary_get(root, b"TMCurrentTime").unwrap())
                .expect("TMCurrentTime");
        assert!(
            cf_time > 700_000_000.0,
            "expected post-2023 Apple ref time, got {cf_time}"
        );
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"TMReliability").unwrap()),
            Some(true)
        );
    }

    #[test]
    fn automatic_time_toggle_persists_across_queries() {
        let engine = NativeTimedEngine::new();
        let mut buf = [0u8; 256];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, 0).unwrap();
        b.put_string(b"TMCommand", b"TMSetAutomaticTimeEnabled")
            .unwrap();
        b.put_bool(b"TMAutomaticTimeEnabled", false).unwrap();
        let len = b.finish().unwrap();
        assert!(engine.handle_message(Some(&buf[24..len]), 0x203).is_some());

        let q = build_cmd("TMIsAutomaticTimeEnabled");
        let reply = engine.handle_message(Some(&q), 0x203).expect("reply");
        let root = XpcDecoder::parse_root(&reply[24..]).expect("xpc root");
        assert_eq!(
            XpcDecoder::bool_val(
                XpcDecoder::dictionary_get(root, b"TMAutomaticTimeEnabled").unwrap()
            ),
            Some(false)
        );
    }

    #[test]
    fn extract_zoneinfo_parses_standard_localtime_targets() {
        assert_eq!(
            NativeTimedEngine::extract_zoneinfo_name("/var/db/timezone/zoneinfo/America/Los_Angeles"),
            Some("America/Los_Angeles".to_string())
        );
        assert_eq!(
            NativeTimedEngine::extract_zoneinfo_name("../usr/share/zoneinfo/Europe/Berlin"),
            Some("Europe/Berlin".to_string())
        );
        assert_eq!(
            NativeTimedEngine::extract_zoneinfo_name("/etc/localtime"),
            None
        );
        assert!(!NativeTimedEngine::current_timezone_name().is_empty());
    }
}

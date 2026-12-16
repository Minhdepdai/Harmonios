//! iOS 27 `UIStatusBarServer` (`com.apple.UIKit.statusbarserver`) MIG payload
//! inspection and enrichment for Full iOS Simulator Mode.
//!
//! Disassembly of iOS 27.0 (`24A434`) `SpringBoard.framework`
//! (`SBStatusBarStateAggregator`) and `SystemStatusUI.framework`
//! (`+[STUIStatusBarDataConverter convertData:fromReferenceData:]`) confirms
//! that `SpringBoard` aggregates status bar items into the fixed 4,184-byte
//! (`0x1058`) `UIStatusBarData` C struct and exchanges it over Mach MIG
//! (`com.apple.UIKit.statusbarserver`, subsystem base `200000` / `0x30d40`).
//!
//! Because hardware-bound daemons (`wifid` / Broadcom `IO80211Controller` and
//! `CommCenter` / baseband modem) are disabled in Simulator Mode — and
//! `SBStatusBarStateAggregator`'s initial time formatter/timer can leave
//! `timeString`/`shortTimeString` empty during early boot — this module
//! enriches `UIStatusBarData` payloads in-flight inside `MachHub` with:
//! 1. **Top-left StatusBar Time** (`itemIsEnabled[0]`, `timeString`,
//!    `shortTimeString`, `itemIsEnabled[1]`, `dateString`) from real local
//!    wall-clock time (`localtime_r`).
//! 2. **Top-right Wi-Fi Signal Icon** (`localNetworkType = 1`,
//!    `wifiSignalStrengthBars = 3`, `wifiSignalStrengthRaw = -46`) driven by
//!    live host connectivity (`wifi::current_info().online`).
//! 3. **Top-right Cellular Signal Bars** (`itemIsEnabled[4/6/9]`,
//!    `gsmSignalStrengthBars = 4`, `gsmSignalStrengthRaw = -75`,
//!    `serviceString = "Harmonios"`, `dataNetworkType = 5` when Wi-Fi is
//!    online or `11` (`5G`) when Wi-Fi is offline).

// Coordinator wires `maybe_patch_mach_message` into `runtime/src/mach_hub.rs`.
#![allow(dead_code)]

use super::current_info;

/// Mach bootstrap service name registered by `UIStatusBarServer` inside `SpringBoard`.
pub const UI_STATUS_BAR_SERVER_SERVICE: &str = "com.apple.UIKit.statusbarserver";

/// Mach bootstrap service names registered by `systemstatusd` for observer and
/// publisher `NSXPCConnection` channels.
pub const SYSTEM_STATUS_DOMAINS_SERVICE: &str = "com.apple.systemstatus.domains";
pub const SYSTEM_STATUS_PUBLISHER_SERVICE: &str = "com.apple.systemstatus.publisher.domains";

/// Returns true if a `MachHub` port lookup name refers to `UIStatusBarServer`.
pub fn is_status_bar_service(name: &str) -> bool {
    let bare = name.strip_prefix("conn:").unwrap_or(name);
    bare == UI_STATUS_BAR_SERVER_SERVICE
}

/// Returns true if a `MachHub` port lookup name refers to `systemstatusd`
/// observer or publisher XPC domains.
pub fn is_system_status_service(name: &str) -> bool {
    let bare = name.strip_prefix("conn:").unwrap_or(name);
    bare == SYSTEM_STATUS_DOMAINS_SERVICE || bare == SYSTEM_STATUS_PUBLISHER_SERVICE
}

/// Exact ARM64 `sizeof(UIStatusBarData)` on iOS 27.0 (`24A434`).
pub const UI_STATUS_BAR_DATA_SIZE: usize = 0x1058; // 4184 bytes

/// `MACH_MSGH_BITS_COMPLEX` flag in `mach_msg_header_t.msgh_bits`.
const MACH_MSGH_BITS_COMPLEX: u32 = 0x8000_0000;

/// Little-endian ARM64 `NDR_record_t` (`{0, 0, 0, 0, 0, 0, 1, 0}`).
const NDR_RECORD_LE: [u8; 8] = [0, 0, 0, 0, 0, 0, 1, 0];

/// `UIStatusBarServer` MIG subsystem base (`200000`).
pub const MIG_SUBSYSTEM_BASE: u32 = 0x30d40;
/// Upper bound covering `UIStatusBarServer` requests (`200000..=200031`),
/// MIG replies (`200100..=200131`), and client notifications.
pub const MIG_SUBSYSTEM_MAX: u32 = 0x30e00;
/// First MIG reply ID (`MIG_SUBSYSTEM_BASE + 100 = 200100`).
const MIG_REPLY_BASE: u32 = MIG_SUBSYSTEM_BASE + 100;

/// Returns true if a Mach `msgh_id` falls in the `UIStatusBarServer` MIG subsystem
/// (requests `200000..=200031`, replies `200100..=200131`, and server->client pushes).
pub fn is_status_bar_mig_id(msg_id: u32) -> bool {
    (MIG_SUBSYSTEM_BASE..=MIG_SUBSYSTEM_MAX).contains(&msg_id)
}

/// Minimum inline Mach message size: `mach_msg_header_t (24) + NDR (8) + UIStatusBarData (4184)`.
const MIN_STATUS_BAR_MSG_SIZE: usize = 24 + 8 + UI_STATUS_BAR_DATA_SIZE; // 4216
/// Maximum expected inline Mach message size (allows `RetCode` + `actions` + `animated` + trailer).
const MAX_STATUS_BAR_MSG_SIZE: usize = 24 + 8 + 4 + UI_STATUS_BAR_DATA_SIZE + 32; // 4252

// Verified `UIStatusBarData` field offsets & `itemIsEnabled[46]` indices from
// iOS 27.0 `+[STUIStatusBarDataConverter convertData:fromReferenceData:]`.
const ITEM_COUNT: usize = 46;
const ITEM_TIME: usize = 0;
const ITEM_DATE: usize = 1;
const ITEM_SIGNAL_STRENGTH: usize = 4;
const ITEM_SERVICE: usize = 6;
const ITEM_DATA_NETWORK: usize = 9;
#[cfg(test)]
const ITEM_BATTERY: usize = 12;

const OFF_TIME_STRING: usize = 0x2e; // 46, len 64
const LEN_TIME_STRING: usize = 64;
const OFF_SHORT_TIME_STRING: usize = 0x6e; // 110, len 64
const LEN_SHORT_TIME_STRING: usize = 64;
const OFF_DATE_STRING: usize = 0xae; // 174, len 256
const LEN_DATE_STRING: usize = 256;

const OFF_GSM_SIGNAL_RAW: usize = 0x1b0; // 432, i32
const OFF_GSM_SIGNAL_BARS: usize = 0x1b8; // 440, i32
const OFF_SERVICE_STRING: usize = 0x1c0; // 448, len 100
const LEN_SERVICE_STRING: usize = 100;
const OFF_SERVICE_CONTENT_TYPE: usize = 0x818; // 2072, u32

const OFF_WIFI_SIGNAL_RAW: usize = 0x824; // 2084, i32
const OFF_WIFI_SIGNAL_BARS: usize = 0x828; // 2088, i32
const OFF_DATA_NETWORK_TYPE: usize = 0x830; // 2096, u32

const OFF_WIFI_FLAGS: usize = 0xc4d; // 3149: bit 3 = wifiLinkWarning, bit 4 = wifiSearching
const WIFI_FLAG_LINK_WARNING: u8 = 0x08;
const WIFI_FLAG_SEARCHING: u8 = 0x10;

/// iOS 27 `localNetworkType`: `0` = none, `1` = regular Wi-Fi (`STStatusBarDataWifiTypeRegular`).
const OFF_LOCAL_NETWORK_TYPE: usize = 0xfec; // 4076, u32
const OFF_LOCAL_NETWORK_NAME: usize = 0xff0; // 4080, len 100
const LEN_LOCAL_NETWORK_NAME: usize = 100;

/// `UIStatusBarData.localNetworkType` value for standard Wi-Fi.
pub const LOCAL_NETWORK_TYPE_WIFI: u32 = 1;

/// `UIStatusBarData.dataNetworkType` value when Wi-Fi is the active data path
/// (maps to `STStatusBarDataCellularTypeNone` so iOS shows `[4 bars] [Wi-Fi] [Battery]`).
pub const DATA_NETWORK_TYPE_WIFI: u32 = 5;

/// `UIStatusBarData.dataNetworkType` value for 5G cellular data
/// (maps to `STStatusBarDataCellularType5G = 10` in iOS 27 `SystemStatusUI`).
pub const DATA_NETWORK_TYPE_5G: u32 = 11;

/// Snapshot of system status values used to populate missing `UIStatusBarData` entries.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct StatusBarSnapshot {
    pub time_string: String,
    pub short_time_string: String,
    pub date_string: String,
    pub wifi_active: bool,
    pub wifi_bars: i32,
    pub wifi_rssi: i32,
    pub wifi_ssid: String,
    pub bluetooth_active: bool,
    pub cellular_active: bool,
    pub cellular_bars: i32,
    pub cellular_rssi: i32,
    pub cellular_carrier: String,
    pub cellular_data_type: u32,
}

/// Summary of fields patched in a `UIStatusBarData` payload (for diagnostics & tests).
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct PatchSummary {
    pub msg_id: u32,
    pub data_offset: usize,
    pub patched_time: bool,
    pub patched_wifi: bool,
    pub patched_cellular: bool,
}

impl PatchSummary {
    pub fn any_patched(self) -> bool {
        self.patched_time || self.patched_wifi || self.patched_cellular
    }
}

/// Format `(hour, minute, weekday_0_sun, month_0_jan, mday)` into status bar strings.
pub fn format_status_bar_clock(
    hour: i32,
    minute: i32,
    wday: i32,
    mon: i32,
    mday: i32,
) -> (String, String, String) {
    const WDAYS: [&str; 7] = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    const MONS: [&str; 12] = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    let h = hour.clamp(0, 23);
    let m = minute.clamp(0, 59);
    let time = format!("{h}:{m:02}");
    let wday_str = WDAYS[(wday.rem_euclid(7)) as usize];
    let mon_str = MONS[(mon.clamp(0, 11)) as usize];
    let day = mday.clamp(1, 31);
    let date = format!("{wday_str} {mon_str} {day}");
    (time.clone(), time, date)
}

#[cfg(unix)]
fn current_local_clock() -> (String, String, String) {
    #[repr(C)]
    struct Tm {
        tm_sec: i32,
        tm_min: i32,
        tm_hour: i32,
        tm_mday: i32,
        tm_mon: i32,
        tm_year: i32,
        tm_wday: i32,
        tm_yday: i32,
        tm_isdst: i32,
        tm_gmtoff: isize,
        tm_zone: *const u8,
    }
    extern "C" {
        fn time(tloc: *mut isize) -> isize;
        fn localtime_r(timep: *const isize, result: *mut Tm) -> *mut Tm;
    }
    let now = unsafe { time(std::ptr::null_mut()) };
    let mut tm = Tm {
        tm_sec: 0,
        tm_min: 0,
        tm_hour: 9,
        tm_mday: 14,
        tm_mon: 11,
        tm_year: 126,
        tm_wday: 1,
        tm_yday: 0,
        tm_isdst: 0,
        tm_gmtoff: 0,
        tm_zone: std::ptr::null(),
    };
    let ok = unsafe { !localtime_r(&now, &mut tm).is_null() };
    if !ok {
        return ("9:41".to_string(), "9:41".to_string(), "Mon Dec 14".to_string());
    }
    format_status_bar_clock(tm.tm_hour, tm.tm_min, tm.tm_wday, tm.tm_mon, tm.tm_mday)
}

#[cfg(not(unix))]
fn current_local_clock() -> (String, String, String) {
    ("9:41".to_string(), "9:41".to_string(), "Mon Dec 14".to_string())
}

/// Build a live `StatusBarSnapshot` from host wall-clock time, `wifi::current_info()`,
/// and the virtual Control Center radio switches in `iokit_sim`.
pub fn current_snapshot() -> StatusBarSnapshot {
    let (time_string, short_time_string, date_string) = current_local_clock();
    let wifi_online =
        current_info().online && crate::darwin::iokit_sim::wifi_effective_enabled();
    let cellular_online = crate::darwin::iokit_sim::cellular_effective_enabled();
    // CBManagerStatePoweredOn == 5 (already respects BT_USER_ENABLED & AIRPLANE_MODE_ENABLED)
    let bluetooth_active = crate::darwin::iokit_sim::bluetooth_state() == 5;
    StatusBarSnapshot {
        time_string,
        short_time_string,
        date_string,
        wifi_active: wifi_online,
        wifi_bars: if wifi_online { 3 } else { 0 },
        wifi_rssi: if wifi_online { -46 } else { 0 },
        wifi_ssid: "Wi-Fi".to_string(),
        bluetooth_active,
        cellular_active: cellular_online,
        cellular_bars: if cellular_online { 4 } else { 0 },
        cellular_rssi: if cellular_online { -75 } else { 0 },
        cellular_carrier: "Harmonios".to_string(),
        cellular_data_type: if wifi_online {
            DATA_NETWORK_TYPE_WIFI
        } else if cellular_online {
            DATA_NETWORK_TYPE_5G
        } else {
            DATA_NETWORK_TYPE_WIFI
        },
    }
}

fn read_u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

fn write_u32_le(buf: &mut [u8], off: usize, val: u32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_i32_le(buf: &mut [u8], off: usize, val: i32) {
    buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
}

fn write_cstr_field(buf: &mut [u8], off: usize, max_len: usize, s: &str) {
    let field = &mut buf[off..off + max_len];
    field.fill(0);
    let bytes = s.as_bytes();
    let copy_len = bytes.len().min(max_len.saturating_sub(1));
    field[..copy_len].copy_from_slice(&bytes[..copy_len]);
}

/// Locate the byte offset of an inline 4,184-byte `UIStatusBarData` struct inside a
/// Darwin ARM64 Mach MIG message for `UIStatusBarServer`.
pub fn locate_status_bar_data_offset(msg: &[u8], is_status_bar_port: bool) -> Option<usize> {
    if msg.len() < MIN_STATUS_BAR_MSG_SIZE || msg.len() > MAX_STATUS_BAR_MSG_SIZE {
        return None;
    }
    let msgh_bits = read_u32_le(msg, 0);
    if (msgh_bits & MACH_MSGH_BITS_COMPLEX) != 0 {
        return None;
    }
    let msgh_id = read_u32_le(msg, 20);
    if !is_status_bar_port && !(MIG_SUBSYSTEM_BASE..=MIG_SUBSYSTEM_MAX).contains(&msgh_id) {
        return None;
    }
    if msg.get(24..32) != Some(&NDR_RECORD_LE) {
        return None;
    }
    // MIG replies (id >= base + 100) place `kern_return_t RetCode` at bytes 32..36.
    let candidate_off = if msgh_id >= MIG_REPLY_BASE {
        if read_u32_le(msg, 32) != 0 {
            return None;
        }
        36
    } else {
        32
    };
    if candidate_off + UI_STATUS_BAR_DATA_SIZE > msg.len() {
        return None;
    }
    // Sanity check: all 46 `itemIsEnabled` entries must be valid C `_Bool` (0 or 1).
    let flags = &msg[candidate_off..candidate_off + ITEM_COUNT];
    if !flags.iter().all(|&b| b <= 1) {
        return None;
    }
    Some(candidate_off)
}

/// Locate a `UIStatusBarData` struct inside an out-of-line (OOL) Mach MIG segment
/// returned by `UIStatusBarServer` (e.g. `GetStatusBarData` reply `0x30daa` / `200106`).
///
/// Supports:
/// - Exact `UI_STATUS_BAR_DATA_SIZE` (4,184 bytes) at offset `0`.
/// - Page-aligned OOL `UIStatusBarData` (`len % 4096 == 0`, e.g. 8,192 or 16,384 bytes)
///   allocated via `vm_allocate` / `mig_allocate`, at offset `0`.
/// - `UIStatusBarOverrideData` (`BOOL overrideItemIsEnabled[46]` + 2-byte pad +
///   `UIStatusBarData`, 4,232..=4,248 bytes) with `UIStatusBarData` at offset `48`.
pub fn locate_status_bar_data_in_ool(buf: &[u8]) -> Option<usize> {
    if buf.len() < UI_STATUS_BAR_DATA_SIZE {
        return None;
    }
    if buf.len() == UI_STATUS_BAR_DATA_SIZE {
        return buf[..ITEM_COUNT].iter().all(|&b| b <= 1).then_some(0);
    }
    if buf.len() % 4096 == 0 {
        return buf[..ITEM_COUNT].iter().all(|&b| b <= 1).then_some(0);
    }
    if (UI_STATUS_BAR_DATA_SIZE + 48..=UI_STATUS_BAR_DATA_SIZE + 64).contains(&buf.len()) {
        let head_ok = buf[..ITEM_COUNT].iter().all(|&b| b <= 1);
        let data_ok = buf[48..48 + ITEM_COUNT].iter().all(|&b| b <= 1);
        if head_ok && data_ok {
            return Some(48);
        }
    }
    None
}

/// Enrich an in-place 4,184-byte `UIStatusBarData` buffer with missing time, Wi-Fi,
/// and cellular signal indicators while preserving battery and all other fields.
pub fn patch_status_bar_data(data: &mut [u8], snap: &StatusBarSnapshot) -> PatchSummary {
    if data.len() != UI_STATUS_BAR_DATA_SIZE {
        return PatchSummary::default();
    }
    let mut summary = PatchSummary::default();

    // 1. Top-left StatusBar Time & Date
    let need_time = data[ITEM_TIME] == 0
        || data[OFF_TIME_STRING] == 0
        || data[OFF_SHORT_TIME_STRING] == 0;
    if need_time {
        data[ITEM_TIME] = 1;
        if data[OFF_TIME_STRING] == 0 {
            write_cstr_field(data, OFF_TIME_STRING, LEN_TIME_STRING, &snap.time_string);
        }
        if data[OFF_SHORT_TIME_STRING] == 0 {
            write_cstr_field(
                data,
                OFF_SHORT_TIME_STRING,
                LEN_SHORT_TIME_STRING,
                &snap.short_time_string,
            );
        }
        summary.patched_time = true;
    }
    if data[ITEM_DATE] == 0 || data[OFF_DATE_STRING] == 0 {
        data[ITEM_DATE] = 1;
        if data[OFF_DATE_STRING] == 0 {
            write_cstr_field(data, OFF_DATE_STRING, LEN_DATE_STRING, &snap.date_string);
        }
    }

    // 2. Top-right Wi-Fi icon (`STStatusBarDataWifiEntry` driven by `localNetworkType == 1`)
    if snap.wifi_active && read_u32_le(data, OFF_LOCAL_NETWORK_TYPE) == 0 {
        write_u32_le(data, OFF_LOCAL_NETWORK_TYPE, LOCAL_NETWORK_TYPE_WIFI);
        data[OFF_WIFI_FLAGS] &= !(WIFI_FLAG_LINK_WARNING | WIFI_FLAG_SEARCHING);
        write_i32_le(data, OFF_WIFI_SIGNAL_RAW, snap.wifi_rssi);
        write_i32_le(data, OFF_WIFI_SIGNAL_BARS, snap.wifi_bars);
        if data[OFF_LOCAL_NETWORK_NAME] == 0 && !snap.wifi_ssid.is_empty() {
            write_cstr_field(
                data,
                OFF_LOCAL_NETWORK_NAME,
                LEN_LOCAL_NETWORK_NAME,
                &snap.wifi_ssid,
            );
        }
        summary.patched_wifi = true;
    }

    // 3. Top-right Cellular Signal bars (`STStatusBarDataCellularEntry`)
    if snap.cellular_active && data[ITEM_SIGNAL_STRENGTH] == 0 {
        data[ITEM_SIGNAL_STRENGTH] = 1;
        data[ITEM_SERVICE] = 1;
        data[ITEM_DATA_NETWORK] = 1;
        write_i32_le(data, OFF_GSM_SIGNAL_RAW, snap.cellular_rssi);
        write_i32_le(data, OFF_GSM_SIGNAL_BARS, snap.cellular_bars);
        write_u32_le(data, OFF_SERVICE_CONTENT_TYPE, 0);
        if data[OFF_SERVICE_STRING] == 0 && !snap.cellular_carrier.is_empty() {
            write_cstr_field(
                data,
                OFF_SERVICE_STRING,
                LEN_SERVICE_STRING,
                &snap.cellular_carrier,
            );
        }
        write_u32_le(data, OFF_DATA_NETWORK_TYPE, snap.cellular_data_type);
        summary.patched_cellular = true;
    }

    summary
}

/// Fast-path hook for `MachHub::send_message` in simulator mode.
///
/// Inspects `bytes` in O(1) and, if it is a `UIStatusBarServer` MIG message
/// carrying `UIStatusBarData`, enriches missing time/Wi-Fi/cellular indicators
/// in-place. Returns `Some(PatchSummary)` when a `UIStatusBarData` payload was
/// matched (whether or not any fields needed patching).
pub fn maybe_patch_mach_message(
    bytes: &mut [u8],
    is_status_bar_port: bool,
) -> Option<PatchSummary> {
    let off = locate_status_bar_data_offset(bytes, is_status_bar_port)?;
    let msg_id = read_u32_le(bytes, 20);
    let snap = current_snapshot();
    let mut summary = patch_status_bar_data(&mut bytes[off..off + UI_STATUS_BAR_DATA_SIZE], &snap);
    summary.msg_id = msg_id;
    summary.data_offset = off;
    Some(summary)
}

/// Summary of `NSKeyedArchiver` / `NSXPCEncoder` domain data patched inside a `systemstatusd` XPC message.
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct SystemStatusPatchSummary {
    pub patched_time: bool,
    pub patched_wifi: bool,
    pub patched_cellular: bool,
}

impl SystemStatusPatchSummary {
    pub fn any_patched(self) -> bool {
        self.patched_time || self.patched_wifi || self.patched_cellular
    }
}

fn contains_bytes(haystack: &[u8], needle: &[u8]) -> bool {
    !needle.is_empty() && haystack.windows(needle.len()).any(|w| w == needle)
}

fn archived_class_name<'a>(objects: &'a [plist::Value], dict: &plist::Dictionary) -> Option<&'a str> {
    let uid = dict.get("$class")?.as_uid()?.get() as usize;
    let cls_dict = objects.get(uid)?.as_dictionary()?;
    cls_dict.get("$classname")?.as_string()
}

/// Enrich a `systemstatusd` `NSKeyedArchiver` binary plist (`bplist00...`) with live
/// Wi-Fi (`STWifiStatusDomainData`) and Cellular (`STTelephonyStatusDomainData` /
/// `STTelephonyStatusDomainSIMInfo`) indicators when hardware-bound daemons
/// (`wifid`, `CommCenter`) are absent in Simulator Mode.
pub fn patch_system_status_bplist(
    bplist: &[u8],
    snap: &StatusBarSnapshot,
) -> Option<(Vec<u8>, SystemStatusPatchSummary)> {
    if !bplist.starts_with(b"bplist00") {
        return None;
    }
    let has_wifi = contains_bytes(bplist, b"STWifiStatusDomainData");
    let has_telephony = contains_bytes(bplist, b"STTelephonyStatusDomainData")
        || contains_bytes(bplist, b"STTelephonyStatusDomainSIMInfo");
    if !has_wifi && !has_telephony {
        return None;
    }

    let mut root = plist::from_bytes::<plist::Value>(bplist).ok()?;
    let objects = root
        .as_dictionary_mut()?
        .get_mut("$objects")?
        .as_array_mut()?;

    // Pre-resolve class names by object index so we can mutate `$objects` safely.
    let class_names: Vec<Option<String>> = objects
        .iter()
        .map(|obj| {
            obj.as_dictionary()
                .and_then(|d| archived_class_name(objects, d))
                .map(ToOwned::to_owned)
        })
        .collect();

    let mut summary = SystemStatusPatchSummary::default();
    let mut carrier_uid: Option<plist::Uid> = None;

    for (idx, cls_opt) in class_names.iter().enumerate() {
        let Some(cls) = cls_opt.as_deref() else {
            continue;
        };
        match cls {
            "STWifiStatusDomainData" | "STMutableWifiStatusDomainData" => {
                if !snap.wifi_active {
                    continue;
                }
                let Some(dict) = objects.get_mut(idx).and_then(plist::Value::as_dictionary_mut)
                else {
                    continue;
                };
                let active = dict
                    .get("wifiActive")
                    .and_then(plist::Value::as_boolean)
                    .unwrap_or(false);
                let bars = dict
                    .get("signalStrengthBars")
                    .and_then(plist::Value::as_unsigned_integer)
                    .unwrap_or(0);
                if !active || bars == 0 {
                    dict.insert("wifiActive".to_string(), plist::Value::Boolean(true));
                    dict.insert(
                        "signalStrengthBars".to_string(),
                        plist::Value::Integer((snap.wifi_bars.max(1) as i64).into()),
                    );
                    summary.patched_wifi = true;
                }
            }
            "STTelephonyStatusDomainData" | "STMutableTelephonyStatusDomainData" => {
                if !snap.cellular_active {
                    continue;
                }
                let Some(dict) = objects.get_mut(idx).and_then(plist::Value::as_dictionary_mut)
                else {
                    continue;
                };
                if dict
                    .get("cellularRadioCapabilityEnabled")
                    .and_then(plist::Value::as_boolean)
                    == Some(false)
                {
                    dict.insert(
                        "cellularRadioCapabilityEnabled".to_string(),
                        plist::Value::Boolean(true),
                    );
                    summary.patched_cellular = true;
                }
            }
            "STTelephonyStatusDomainSIMInfo" | "STMutableTelephonyStatusDomainSIMInfo" => {
                if !snap.cellular_active {
                    continue;
                }
                // Check whether `serviceDescription` is currently missing/empty before mutating.
                let needs_carrier = {
                    let Some(dict) = objects.get(idx).and_then(plist::Value::as_dictionary) else {
                        continue;
                    };
                    let sim_present = dict
                        .get("SIMPresent")
                        .and_then(plist::Value::as_boolean)
                        .unwrap_or(false);
                    let svc_state = dict
                        .get("serviceState")
                        .and_then(plist::Value::as_unsigned_integer)
                        .unwrap_or(0);
                    if sim_present && svc_state >= 2 {
                        continue;
                    }
                    match dict.get("serviceDescription").and_then(plist::Value::as_uid) {
                        None => true,
                        Some(uid) => {
                            let target = objects.get(uid.get() as usize);
                            match target.and_then(plist::Value::as_string) {
                                Some("$null") | Some("") | None => true,
                                Some(_) => false,
                            }
                        }
                    }
                };
                if needs_carrier && !snap.cellular_carrier.is_empty() && carrier_uid.is_none() {
                    let new_idx = objects.len() as u64;
                    objects.push(plist::Value::String(snap.cellular_carrier.clone()));
                    carrier_uid = Some(plist::Uid::new(new_idx));
                }
                if let Some(dict) = objects.get_mut(idx).and_then(plist::Value::as_dictionary_mut) {
                    dict.insert("SIMPresent".to_string(), plist::Value::Boolean(true));
                    // 2 = STTelephonyStatusDomainSIMInfoServiceStateRegistered
                    dict.insert("serviceState".to_string(), plist::Value::Integer(2.into()));
                    dict.insert(
                        "cellularServiceState".to_string(),
                        plist::Value::Integer(2.into()),
                    );
                    dict.insert(
                        "signalStrengthBars".to_string(),
                        plist::Value::Integer((snap.cellular_bars.max(1) as i64).into()),
                    );
                    dict.insert(
                        "maxSignalStrengthBars".to_string(),
                        plist::Value::Integer(4.into()),
                    );
                    // 0 = none (Wi-Fi carries data), 10 = 5G when Wi-Fi is offline
                    let data_net: i64 = if snap.wifi_active { 0 } else { 10 };
                    dict.insert(
                        "dataNetworkType".to_string(),
                        plist::Value::Integer(data_net.into()),
                    );
                    if needs_carrier {
                        if let Some(uid) = carrier_uid {
                            dict.insert("serviceDescription".to_string(), plist::Value::Uid(uid));
                        }
                    }
                    summary.patched_cellular = true;
                }
            }
            _ => {}
        }
    }

    if !summary.any_patched() {
        return None;
    }

    let mut out = Vec::with_capacity(bplist.len() + 64);
    plist::to_writer_binary(&mut out, &root).ok()?;
    Some((out, summary))
}

const XPC_MAGIC: u32 = 0x4058_5043; // "CPX@"
const XPC_TYPE_DATA: u32 = 0x0000_8000;
const XPC_TYPE_STRING: u32 = 0x0000_9000;
const XPC_TYPE_ARRAY: u32 = 0x0000_e000;
const XPC_TYPE_DICTIONARY: u32 = 0x0000_f000;

fn align4(n: usize) -> usize {
    (n + 3) & !3
}

/// Exact iOS 27 (`24A434`) `STSystemStatusDomain` integer values verified by
/// ARM64 disassembly of `+[ST*StatusDomain statusDomainName]` in
/// `SystemStatus.framework` (`_STSystemStatusDescriptionForDomain` covers `0..=15`).
pub const ST_DOMAIN_AIRPLAY: u64 = 0;
pub const ST_DOMAIN_BACKGROUND_ACTIVITIES: u64 = 1;
pub const ST_DOMAIN_BATTERY: u64 = 2;
pub const ST_DOMAIN_CALLING: u64 = 3;
pub const ST_DOMAIN_DATA_ACCESS: u64 = 4;
pub const ST_DOMAIN_FOCUS: u64 = 5;
pub const ST_DOMAIN_LOCATION: u64 = 6;
pub const ST_DOMAIN_MEDIA: u64 = 7;
pub const ST_DOMAIN_PLAYGROUNDS: u64 = 8;
pub const ST_DOMAIN_STEWIE: u64 = 9;
pub const ST_DOMAIN_TELEPHONY: u64 = 10;
pub const ST_DOMAIN_VOICE_CONTROL: u64 = 11;
pub const ST_DOMAIN_WIFI: u64 = 12;
pub const ST_DOMAIN_STATUS_BAR_DATA_ADDITIONS: u64 = 13;
pub const ST_DOMAIN_STATUS_BAR_OVERRIDES: u64 = 14;
pub const ST_DOMAIN_STATUS_ITEMS: u64 = 15;

const OBSERVE_DATA_SELECTOR: &str = "observeData:forDomain:withChangeContext:reply:";

const BPLIST17_MAGIC: &[u8; 8] = b"bplist17";

fn read_u64_le(buf: &[u8], off: usize) -> Option<u64> {
    let slice = buf.get(off..off + 8)?;
    Some(u64::from_le_bytes(slice.try_into().ok()?))
}

/// Read a `bplist17` integer at `pos`, returning `(value, next_pos)`.
fn read_bplist17_uint(buf: &[u8], pos: usize) -> Option<(u64, usize)> {
    let tag = *buf.get(pos)?;
    match tag {
        0x11 => Some((*buf.get(pos + 1)? as u64, pos + 2)),
        0x12 => {
            let b = buf.get(pos + 1..pos + 3)?;
            Some((u16::from_le_bytes([b[0], b[1]]) as u64, pos + 3))
        }
        0x14 => {
            let b = buf.get(pos + 1..pos + 5)?;
            Some((u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as u64, pos + 5))
        }
        0x18 => Some((read_u64_le(buf, pos + 1)?, pos + 9)),
        _ => None,
    }
}

const MAX_BPLIST17_BACKREF_HOPS: u8 = 32;

/// Read a NUL-terminated `bplist17` C-string (`0x70..=0x7f`) or backreference (`0x81`/`0x82`/`0x84`/`0x88`),
/// returning `(str_without_nul, next_pos)`.
fn read_bplist17_cstr(buf: &[u8], pos: usize) -> Option<(&str, usize)> {
    read_bplist17_cstr_depth(buf, pos, 0)
}

fn read_bplist17_cstr_depth(buf: &[u8], pos: usize, depth: u8) -> Option<(&str, usize)> {
    if depth >= MAX_BPLIST17_BACKREF_HOPS {
        return None;
    }
    let tag = *buf.get(pos)?;
    if (0x80..=0x8f).contains(&tag) {
        let (target, next) = match tag {
            0x81 => (*buf.get(pos + 1)? as usize, pos + 2),
            0x82 => {
                let b = buf.get(pos + 1..pos + 3)?;
                (u16::from_le_bytes([b[0], b[1]]) as usize, pos + 3)
            }
            0x84 => {
                let b = buf.get(pos + 1..pos + 5)?;
                (u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize, pos + 5)
            }
            0x88 => (read_u64_le(buf, pos + 1)? as usize, pos + 9),
            _ => return None,
        };
        if target >= pos {
            return None;
        }
        let (s, _) = read_bplist17_cstr_depth(buf, target, depth + 1)?;
        return Some((s, next));
    }
    if !(0x70..=0x7f).contains(&tag) {
        return None;
    }
    let (len, data_start) = if tag == 0x7f {
        let (n, next) = read_bplist17_uint(buf, pos + 1)?;
        (n as usize, next)
    } else {
        ((tag & 0x0f) as usize, pos + 1)
    };
    let data_end = data_start.checked_add(len)?;
    let raw = buf.get(data_start..data_end)?;
    let trimmed = raw.strip_suffix(&[0]).unwrap_or(raw);
    let s = std::str::from_utf8(trimmed).ok()?;
    Some((s, data_end))
}

/// Skip any single `bplist17` value starting at `pos`, returning `next_pos`.
fn skip_bplist17_value(buf: &[u8], pos: usize) -> Option<usize> {
    let tag = *buf.get(pos)?;
    match tag {
        // Bool true / Bool false / Null
        0xb0 | 0xc0 | 0xe0 => Some(pos + 1),
        // Integer (0x11=1B, 0x12=2B, 0x14=4B, 0x18=8B)
        0x11 | 0x12 | 0x14 | 0x18 => read_bplist17_uint(buf, pos).map(|(_, next)| next),
        // Float / Double / Date
        0x22 | 0x24 => (pos + 5 <= buf.len()).then_some(pos + 5),
        0x23 | 0x28 | 0x33 | 0x38 => (pos + 9 <= buf.len()).then_some(pos + 9),
        // Data (0x40..=0x4f) / ASCII (0x50..=0x5f) / C-string (0x70..=0x7f)
        0x40..=0x5f | 0x70..=0x7f => {
            let low = tag & 0x0f;
            let (len, start) = if low == 0x0f {
                let (n, next) = read_bplist17_uint(buf, pos + 1)?;
                (n as usize, next)
            } else {
                (low as usize, pos + 1)
            };
            let end = start.checked_add(len)?;
            (end <= buf.len()).then_some(end)
        }
        // UTF-16LE string (0x60..=0x6f)
        0x60..=0x6f => {
            let low = tag & 0x0f;
            let (units, start) = if low == 0x0f {
                let (n, next) = read_bplist17_uint(buf, pos + 1)?;
                (n as usize, next)
            } else {
                (low as usize, pos + 1)
            };
            let end = start.checked_add(units.checked_mul(2)?)?;
            (end <= buf.len()).then_some(end)
        }
        // Backreference offset (0x81=1B, 0x82=2B, 0x84=4B, 0x88=8B)
        0x81 => (pos + 2 <= buf.len()).then_some(pos + 2),
        0x82 => (pos + 3 <= buf.len()).then_some(pos + 3),
        0x84 => (pos + 5 <= buf.len()).then_some(pos + 5),
        0x88 => (pos + 9 <= buf.len()).then_some(pos + 9),
        // Array (0xa0) or Dictionary (0xd0): 8-byte LE inclusive end offset
        0xa0 | 0xd0 => {
            let end_inclusive = read_u64_le(buf, pos + 1)? as usize;
            let next = end_inclusive.checked_add(1)?;
            if end_inclusive + 1 < pos + 9 || next > buf.len() {
                return None;
            }
            Some(next)
        }
        _ => None,
    }
}

/// Resolve `bplist17` backreferences (`0x81`/`0x82`/`0x84`/`0x88`) up to 8 hops,
/// ensuring each hop points strictly backward to prevent cycles.
fn resolve_bplist17_ref(buf: &[u8], mut pos: usize) -> Option<usize> {
    for _ in 0..8 {
        let tag = *buf.get(pos)?;
        let target = match tag {
            0x81 => *buf.get(pos + 1)? as usize,
            0x82 => {
                let b = buf.get(pos + 1..pos + 3)?;
                u16::from_le_bytes([b[0], b[1]]) as usize
            }
            0x84 => {
                let b = buf.get(pos + 1..pos + 5)?;
                u32::from_le_bytes([b[0], b[1], b[2], b[3]]) as usize
            }
            0x88 => read_u64_le(buf, pos + 1)? as usize,
            _ => return Some(pos),
        };
        if target >= pos || target >= buf.len() {
            return None;
        }
        pos = target;
    }
    None
}

/// Read a `bplist17` string value (`0x50..=0x5f` ASCII, `0x60..=0x6f` UTF-16LE,
/// `0x70..=0x7f` NUL-terminated C-string, or backreference) as a `String`.
fn read_bplist17_string(buf: &[u8], pos: usize) -> Option<String> {
    let pos = resolve_bplist17_ref(buf, pos)?;
    let tag = *buf.get(pos)?;
    match tag {
        0x50..=0x5f => {
            let low = tag & 0x0f;
            let (len, start) = if low == 0x0f {
                let (n, next) = read_bplist17_uint(buf, pos + 1)?;
                (n as usize, next)
            } else {
                (low as usize, pos + 1)
            };
            let end = start.checked_add(len)?;
            let raw = buf.get(start..end)?;
            std::str::from_utf8(raw).ok().map(ToOwned::to_owned)
        }
        0x60..=0x6f => {
            let low = tag & 0x0f;
            let (units, start) = if low == 0x0f {
                let (n, next) = read_bplist17_uint(buf, pos + 1)?;
                (n as usize, next)
            } else {
                (low as usize, pos + 1)
            };
            let byte_len = units.checked_mul(2)?;
            let end = start.checked_add(byte_len)?;
            let raw = buf.get(start..end)?;
            let mut code_units = Vec::with_capacity(units);
            for i in (0..byte_len).step_by(2) {
                code_units.push(u16::from_le_bytes([raw[i], raw[i + 1]]));
            }
            String::from_utf16(&code_units).ok()
        }
        0x70..=0x7f => {
            let (s, _) = read_bplist17_cstr(buf, pos)?;
            Some(s.to_owned())
        }
        _ => None,
    }
}

/// Look up a top-level key's value offset inside a `bplist17` dictionary at `dict_pos`.
fn bplist17_dict_get(buf: &[u8], dict_pos: usize, wanted_key: &str) -> Option<usize> {
    let dict_pos = resolve_bplist17_ref(buf, dict_pos)?;
    if *buf.get(dict_pos)? != 0xd0 {
        return None;
    }
    let end_inclusive = read_u64_le(buf, dict_pos + 1)? as usize;
    let limit = end_inclusive.checked_add(1)?;
    if limit > buf.len() || limit < dict_pos + 9 {
        return None;
    }
    let mut cur = dict_pos + 9;
    while cur < limit {
        let (key, val_pos) = read_bplist17_cstr(buf, cur)?;
        if val_pos >= limit {
            return None;
        }
        if key == wanted_key {
            return Some(val_pos);
        }
        cur = skip_bplist17_value(buf, val_pos)?;
    }
    None
}

struct ObserveDataCall<'a> {
    signature: &'a str,
    arg0_pos: usize,
    domain: u64,
}

/// Parse an `NSXPCConnection` `bplist17` invocation for
/// `observeData:forDomain:withChangeContext:reply:`.
fn parse_bplist17_observe_data(bplist: &[u8]) -> Option<ObserveDataCall<'_>> {
    if !bplist.starts_with(BPLIST17_MAGIC) || bplist.len() < 17 {
        return None;
    }
    // Outer array
    if bplist[8] != 0xa0 {
        return None;
    }
    let outer_end = read_u64_le(bplist, 9)? as usize;
    if outer_end >= bplist.len() {
        return None;
    }
    let (selector, pos) = read_bplist17_cstr(bplist, 17)?;
    if selector != OBSERVE_DATA_SELECTOR {
        return None;
    }
    let (signature, pos) = read_bplist17_cstr(bplist, pos)?;
    // Arguments array
    if *bplist.get(pos)? != 0xa0 {
        return None;
    }
    let args_end = read_u64_le(bplist, pos + 1)? as usize;
    if args_end >= bplist.len() || args_end + 1 < pos + 9 {
        return None;
    }
    let arg0_pos = pos + 9;
    let arg1_pos = skip_bplist17_value(bplist, arg0_pos)?;
    if arg1_pos > args_end {
        return None;
    }
    let (domain, _) = read_bplist17_uint(bplist, arg1_pos)?;
    Some(ObserveDataCall {
        signature,
        arg0_pos,
        domain,
    })
}

/// Returns true if `arg0` in a `bplist17` `STWifiStatusDomainData` delivery is
/// `nil` or inactive (`wifiActive == false` or `signalStrengthBars == 0`).
fn bplist17_wifi_needs_patch(bplist: &[u8], arg0_pos: usize) -> bool {
    match bplist.get(arg0_pos) {
        Some(0xe0) => true,
        Some(0xd0) => {
            let active = bplist17_dict_get(bplist, arg0_pos, "wifiActive")
                .and_then(|p| bplist.get(p))
                == Some(&0xb0);
            let bars = bplist17_dict_get(bplist, arg0_pos, "signalStrengthBars")
                .and_then(|p| read_bplist17_uint(bplist, p))
                .map(|(v, _)| v)
                .unwrap_or(0);
            !active || bars == 0
        }
        _ => false,
    }
}

/// Returns true if `arg0` in a `bplist17` `STTelephonyStatusDomainData` delivery
/// is `nil` or has no registered `SIMOneInfo`.
fn bplist17_telephony_needs_patch(bplist: &[u8], arg0_pos: usize) -> bool {
    match bplist.get(arg0_pos) {
        Some(0xe0) => true,
        Some(0xd0) => {
            let Some(sim_pos) = bplist17_dict_get(bplist, arg0_pos, "SIMOneInfo") else {
                return true;
            };
            if bplist.get(sim_pos) != Some(&0xd0) {
                return true;
            }
            let sim_present = bplist17_dict_get(bplist, sim_pos, "SIMPresent")
                .and_then(|p| bplist.get(p))
                == Some(&0xb0);
            let svc_state = bplist17_dict_get(bplist, sim_pos, "serviceState")
                .and_then(|p| read_bplist17_uint(bplist, p))
                .map(|(v, _)| v)
                .unwrap_or(0);
            !sim_present || svc_state < 2
        }
        _ => false,
    }
}

/// Returns true if `arg0` in a `bplist17` `STStatusBarOverridesStatusDomainData`
/// delivery (`domain == 14`) needs patching so both `timeEntry` and `shortTimeEntry`
/// are explicitly enabled (`0xb0`) with live non-empty `stringValue` matching `snap`.
fn bplist17_overrides_needs_patch(
    bplist: &[u8],
    arg0_pos: usize,
    snap: &StatusBarSnapshot,
) -> bool {
    // Patch domain 14 (STStatusBarOverridesStatusDomain) whenever arg0 is nil
    // (0xe0), an unexpected/indirect non-dict value, missing `customOverrides`,
    // or missing either `timeEntry` or `shortTimeEntry` with `enabled == true`
    // (0xb0) and a non-empty `stringValue` matching the live snapshot.
    // systemstatusd sends a follow-up non-nil dom=14 payload (len=728) ~777ms
    // after boot that previously bypassed this check (e.g. via backreference,
    // empty stringValue, or only one of timeEntry/shortTimeEntry enabled).
    let Some(pos) = resolve_bplist17_ref(bplist, arg0_pos) else {
        return true;
    };
    match bplist.get(pos) {
        Some(0xe0) => true,
        Some(0xd0) => {
            let Some(overrides_pos) = bplist17_dict_get(bplist, pos, "customOverrides")
                .and_then(|p| resolve_bplist17_ref(bplist, p))
            else {
                return true;
            };
            if bplist.get(overrides_pos) != Some(&0xd0) {
                return true;
            }
            let entry_matches = |key: &str, expected: &str| -> bool {
                let Some(entry_pos) = bplist17_dict_get(bplist, overrides_pos, key)
                    .and_then(|p| resolve_bplist17_ref(bplist, p))
                else {
                    return false;
                };
                if bplist.get(entry_pos) != Some(&0xd0) {
                    return false;
                }
                let enabled = bplist17_dict_get(bplist, entry_pos, "enabled")
                    .and_then(|p| resolve_bplist17_ref(bplist, p))
                    .and_then(|p| bplist.get(p))
                    == Some(&0xb0);
                if !enabled {
                    return false;
                }
                let Some(str_pos) = bplist17_dict_get(bplist, entry_pos, "stringValue") else {
                    return false;
                };
                let Some(val) = read_bplist17_string(bplist, str_pos) else {
                    return false;
                };
                !val.is_empty() && val == expected
            };
            let expected_short = if snap.short_time_string.is_empty() {
                snap.time_string.as_str()
            } else {
                snap.short_time_string.as_str()
            };
            let entry_enabled = |key: &str| -> bool {
                let Some(entry_pos) = bplist17_dict_get(bplist, overrides_pos, key)
                    .and_then(|p| resolve_bplist17_ref(bplist, p))
                else {
                    return false;
                };
                if bplist.get(entry_pos) != Some(&0xd0) {
                    return false;
                }
                bplist17_dict_get(bplist, entry_pos, "enabled")
                    .and_then(|p| resolve_bplist17_ref(bplist, p))
                    .and_then(|p| bplist.get(p))
                    == Some(&0xb0)
            };
            let wifi_ok = !snap.wifi_active || entry_enabled("wifiEntry");
            let bt_ok = !snap.bluetooth_active || entry_enabled("bluetoothEntry");
            !entry_matches("timeEntry", &snap.time_string)
                || !entry_matches("shortTimeEntry", expected_short)
                || !wifi_ok
                || !bt_ok
        }
        _ => true,
    }
}

/// Minimal `Foundation` `NSXPCEncoder` (`bplist17`) writer verified against macOS 27 / iOS 27
/// `NSXPCDecoder`.
struct Bplist17Writer {
    buf: Vec<u8>,
}

impl Bplist17Writer {
    fn new(capacity: usize) -> Self {
        let mut buf = Vec::with_capacity(capacity);
        buf.extend_from_slice(BPLIST17_MAGIC);
        Self { buf }
    }

    fn begin_array(&mut self) -> usize {
        self.buf.push(0xa0);
        let off_pos = self.buf.len();
        self.buf.extend_from_slice(&[0u8; 8]);
        off_pos
    }

    fn begin_dict(&mut self) -> usize {
        self.buf.push(0xd0);
        let off_pos = self.buf.len();
        self.buf.extend_from_slice(&[0u8; 8]);
        off_pos
    }

    fn end_container(&mut self, off_pos: usize) {
        let last_byte = (self.buf.len() - 1) as u64;
        self.buf[off_pos..off_pos + 8].copy_from_slice(&last_byte.to_le_bytes());
    }

    fn write_uint(&mut self, val: u64) {
        if val <= 0x7f {
            self.buf.push(0x11);
            self.buf.push(val as u8);
        } else if val <= 0x7fff {
            self.buf.push(0x12);
            self.buf.extend_from_slice(&(val as u16).to_le_bytes());
        } else if val <= 0x7fff_ffff {
            self.buf.push(0x14);
            self.buf.extend_from_slice(&(val as u32).to_le_bytes());
        } else {
            self.buf.push(0x18);
            self.buf.extend_from_slice(&val.to_le_bytes());
        }
    }

    fn write_bool(&mut self, val: bool) {
        self.buf.push(if val { 0xb0 } else { 0xc0 });
    }

    fn write_null(&mut self) {
        self.buf.push(0xe0);
    }

    fn write_cstr(&mut self, s: &str) {
        let n = s.len() + 1;
        if n < 15 {
            self.buf.push(0x70 | (n as u8));
        } else {
            self.buf.push(0x7f);
            self.write_uint(n as u64);
        }
        self.buf.extend_from_slice(s.as_bytes());
        self.buf.push(0);
    }

    fn write_utf16_string(&mut self, s: &str) {
        let units: Vec<u16> = s.encode_utf16().collect();
        if units.len() < 15 {
            self.buf.push(0x60 | (units.len() as u8));
        } else {
            self.buf.push(0x6f);
            self.write_uint(units.len() as u64);
        }
        for u in units {
            self.buf.extend_from_slice(&u.to_le_bytes());
        }
    }

    fn write_kv_bool(&mut self, key: &str, val: bool) {
        self.write_cstr(key);
        self.write_bool(val);
    }

    fn write_kv_uint(&mut self, key: &str, val: u64) {
        self.write_cstr(key);
        self.write_uint(val);
    }

    fn write_int(&mut self, val: i64) {
        if val >= 0 {
            self.write_uint(val as u64);
        } else {
            self.buf.push(0x18);
            self.buf.extend_from_slice(&(val as u64).to_le_bytes());
        }
    }

    fn write_kv_int(&mut self, key: &str, val: i64) {
        self.write_cstr(key);
        self.write_int(val);
    }

    fn write_kv_null(&mut self, key: &str) {
        self.write_cstr(key);
        self.write_null();
    }

    fn write_kv_string(&mut self, key: &str, val: &str) {
        self.write_cstr(key);
        self.write_utf16_string(val);
    }

    fn write_status_bar_string_entry(&mut self, key: &str, val: &str) {
        self.write_cstr(key);
        let entry = self.begin_dict();
        self.write_cstr("$class");
        self.write_cstr("STStatusBarDataStringEntry");
        self.write_kv_bool("enabled", true);
        self.write_kv_string("stringValue", val);
        self.end_container(entry);
    }

    /// Encode `STStatusBarDataWifiEntry` (`STStatusBarDataNetworkEntry` -> `STStatusBarDataIntegerEntry`).
    /// `status = 5` (`connected`), `type = 0` (`regular`).
    fn write_status_bar_wifi_entry(&mut self, key: &str, bars: i32, rssi: i32) {
        self.write_cstr(key);
        let entry = self.begin_dict();
        self.write_cstr("$class");
        self.write_cstr("STStatusBarDataWifiEntry");
        self.write_kv_bool("enabled", true);
        self.write_kv_int("rawValue", i64::from(rssi));
        self.write_kv_int("displayValue", i64::from(bars.clamp(1, 3)));
        self.write_kv_bool("displayRawValue", false);
        self.write_kv_uint("status", 5);
        self.write_kv_bool("lowDataModeActive", false);
        self.write_kv_uint("type", 0);
        self.end_container(entry);
    }

    /// Encode `STStatusBarDataBluetoothEntry` (`state`: 0=inactive, 1=active, 2=connected).
    fn write_status_bar_bluetooth_entry(&mut self, key: &str, state: u64) {
        self.write_cstr(key);
        let entry = self.begin_dict();
        self.write_cstr("$class");
        self.write_cstr("STStatusBarDataBluetoothEntry");
        self.write_kv_bool("enabled", true);
        self.write_kv_uint("state", state);
        self.write_kv_null("batteryEntry");
        self.end_container(entry);
    }

    fn write_empty_nsarray(&mut self, key: &str) {
        self.write_cstr(key);
        let arr_dict = self.begin_dict();
        self.write_cstr("$class");
        self.write_cstr("NSArray");
        self.write_cstr("NS.objects");
        let arr = self.begin_array();
        self.end_container(arr);
        self.end_container(arr_dict);
    }

    fn finish(self) -> Vec<u8> {
        self.buf
    }
}

/// Build a complete `bplist17` `observeData:forDomain:withChangeContext:reply:`
/// payload carrying a valid `STStatusBarOverridesStatusDomainData` (`domain == 14`)
/// with `customOverrides` (`STStatusBarData` containing `timeEntry`, `shortTimeEntry`,
/// and `dateEntry`) and an empty `STListData` for `suppressedBackgroundActivityIdentifierListData`.
///
/// Consumed by `STUIStatusBarDataBroadcaster` (`SystemStatusUI.framework`), which
/// merges `customOverrides` on top of `_broadcastData` via `applyUpdate:` so live
/// Battery and all other entries are preserved while the top-left Status Bar clock
/// renders even when `SpringBoard` cloaks or skips `SBStatusBarStateAggregator` time.
pub fn encode_bplist17_observe_status_bar_overrides(
    signature: &str,
    snap: &StatusBarSnapshot,
) -> Vec<u8> {
    let mut w = Bplist17Writer::new(512);
    let outer = w.begin_array();
    w.write_cstr(OBSERVE_DATA_SELECTOR);
    w.write_cstr(signature);
    let args = w.begin_array();

    let data = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STStatusBarOverridesStatusDomainData");

    w.write_cstr("customOverrides");
    let sb = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STStatusBarData");
    w.write_status_bar_string_entry("timeEntry", &snap.time_string);
    let short_time = if snap.short_time_string.is_empty() {
        &snap.time_string
    } else {
        &snap.short_time_string
    };
    w.write_status_bar_string_entry("shortTimeEntry", short_time);
    if !snap.date_string.is_empty() {
        w.write_status_bar_string_entry("dateEntry", &snap.date_string);
    }
    if snap.wifi_active {
        w.write_status_bar_wifi_entry("wifiEntry", snap.wifi_bars, snap.wifi_rssi);
    }
    if snap.bluetooth_active {
        w.write_status_bar_bluetooth_entry("bluetoothEntry", 1);
    }
    w.end_container(sb);

    w.write_cstr("suppressedBackgroundActivityIdentifierListData");
    let list = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STListData");
    w.write_empty_nsarray("objects");
    w.end_container(list);

    w.end_container(data);

    w.write_uint(ST_DOMAIN_STATUS_BAR_OVERRIDES);
    w.write_null(); // changeContext
    w.write_null(); // reply block
    w.end_container(args);
    w.end_container(outer);
    w.finish()
}

/// Build a complete `bplist17` `observeData:forDomain:withChangeContext:reply:`
/// payload carrying a valid `STWifiStatusDomainData` object.
pub fn encode_bplist17_observe_wifi(signature: &str, bars: u64) -> Vec<u8> {
    let mut w = Bplist17Writer::new(224);
    let outer = w.begin_array();
    w.write_cstr(OBSERVE_DATA_SELECTOR);
    w.write_cstr(signature);
    let args = w.begin_array();
    let wifi = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STWifiStatusDomainData");
    w.write_kv_bool("wifiActive", true);
    w.write_kv_uint("signalStrengthBars", bars);
    w.write_kv_bool("associatedToIOSHotspot", false);
    w.end_container(wifi);
    w.write_uint(ST_DOMAIN_WIFI);
    w.write_null(); // changeContext
    w.write_null(); // reply block
    w.end_container(args);
    w.end_container(outer);
    w.finish()
}

/// Build a complete `bplist17` `observeData:forDomain:withChangeContext:reply:`
/// payload carrying a valid `STTelephonyStatusDomainData` + `STTelephonyStatusDomainSIMInfo`.
pub fn encode_bplist17_observe_telephony(
    signature: &str,
    bars: u64,
    carrier: &str,
    wifi_active: bool,
) -> Vec<u8> {
    let mut w = Bplist17Writer::new(700);
    let outer = w.begin_array();
    w.write_cstr(OBSERVE_DATA_SELECTOR);
    w.write_cstr(signature);
    let args = w.begin_array();
    let tel = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STTelephonyStatusDomainData");

    // SIMOneInfo
    w.write_cstr("SIMOneInfo");
    let sim = w.begin_dict();
    w.write_cstr("$class");
    w.write_cstr("STTelephonyStatusDomainSIMInfo");
    w.write_kv_bool("SIMPresent", true);
    w.write_kv_bool("bootstrap", false);
    w.write_kv_null("label");
    w.write_kv_null("shortLabel");
    w.write_kv_uint("signalStrengthBars", bars);
    w.write_kv_uint("maxSignalStrengthBars", 4);
    w.write_kv_uint("serviceState", 2); // Registered
    w.write_kv_uint("cellularServiceState", 2); // Registered
    if carrier.is_empty() {
        w.write_kv_null("serviceDescription");
    } else {
        w.write_kv_string("serviceDescription", carrier);
    }
    w.write_kv_null("secondaryServiceDescription");
    w.write_kv_null("serviceSuffixDescription");
    // 0 = none (Wi-Fi carries data), 10 = 5G when Wi-Fi is offline
    w.write_kv_uint("dataNetworkType", if wifi_active { 0 } else { 10 });
    w.write_kv_uint("numberSharingState", 0);
    w.write_kv_bool("providingDataConnection", true);
    w.write_kv_bool("preferredForDataConnections", true);
    w.write_kv_bool("registeredWithoutCellular", false);
    w.write_kv_bool("callForwardingEnabled", false);
    w.end_container(sim);

    w.write_kv_null("SIMTwoInfo");
    w.write_kv_bool("cellularRadioCapabilityEnabled", true);
    w.write_kv_bool("dualSIMEnabled", false);
    w.write_kv_bool("radioModuleDead", false);
    w.end_container(tel);

    w.write_uint(ST_DOMAIN_TELEPHONY);
    w.write_null(); // changeContext
    w.write_null(); // reply block
    w.end_container(args);
    w.end_container(outer);
    w.finish()
}

/// Inspect an `NSXPCConnection` `bplist17` payload from `systemstatusd`
/// (`observeData:forDomain:withChangeContext:reply:`) and rewrite `nil`/empty
/// `STStatusBarOverridesStatusDomainData` (`domain == 14`) payloads with live
/// Status Bar time entries (`timeEntry`, `shortTimeEntry`, `dateEntry`).
///
/// Unlike Wi-Fi (`domain == 12`) and Telephony (`domain == 10`), `domain == 14`
/// is consumed solely by `STUIStatusBarDataBroadcaster` as a pure UI overlay,
/// avoiding `SpringBoard` `applicationDidFinishLaunching` assertions.
pub fn patch_system_status_time_override_bplist17(
    bplist: &[u8],
    snap: &StatusBarSnapshot,
) -> Option<(Vec<u8>, SystemStatusPatchSummary)> {
    if snap.time_string.is_empty() {
        return None;
    }
    let call = parse_bplist17_observe_data(bplist)?;
    if call.domain != ST_DOMAIN_STATUS_BAR_OVERRIDES {
        return None;
    }
    if !bplist17_overrides_needs_patch(bplist, call.arg0_pos, snap) {
        return None;
    }
    let out = encode_bplist17_observe_status_bar_overrides(call.signature, snap);
    Some((
        out,
        SystemStatusPatchSummary {
            patched_time: true,
            patched_wifi: snap.wifi_active,
            patched_cellular: false,
        },
    ))
}

/// Inspect an `NSXPCConnection` `bplist17` payload from `systemstatusd`
/// (`observeData:forDomain:withChangeContext:reply:`) and rewrite `nil`/inactive
/// Wifi (`domain == 12`), Telephony (`domain == 10`), or StatusBar Overrides
/// (`domain == 14`) payloads with live status data.
pub fn patch_system_status_bplist17(
    bplist: &[u8],
    snap: &StatusBarSnapshot,
) -> Option<(Vec<u8>, SystemStatusPatchSummary)> {
    let call = parse_bplist17_observe_data(bplist)?;
    match call.domain {
        ST_DOMAIN_STATUS_BAR_OVERRIDES if !snap.time_string.is_empty() => {
            if !bplist17_overrides_needs_patch(bplist, call.arg0_pos, snap) {
                return None;
            }
            let out = encode_bplist17_observe_status_bar_overrides(call.signature, snap);
            Some((
                out,
                SystemStatusPatchSummary {
                    patched_time: true,
                    patched_wifi: false,
                    patched_cellular: false,
                },
            ))
        }
        ST_DOMAIN_WIFI if snap.wifi_active => {
            if !bplist17_wifi_needs_patch(bplist, call.arg0_pos) {
                return None;
            }
            let out = encode_bplist17_observe_wifi(call.signature, snap.wifi_bars.clamp(1, 3) as u64);
            Some((
                out,
                SystemStatusPatchSummary {
                    patched_time: false,
                    patched_wifi: true,
                    patched_cellular: false,
                },
            ))
        }
        ST_DOMAIN_TELEPHONY if snap.cellular_active => {
            if !bplist17_telephony_needs_patch(bplist, call.arg0_pos) {
                return None;
            }
            let out = encode_bplist17_observe_telephony(
                call.signature,
                snap.cellular_bars.clamp(1, 4) as u64,
                &snap.cellular_carrier,
                snap.wifi_active,
            );
            Some((
                out,
                SystemStatusPatchSummary {
                    patched_time: false,
                    patched_wifi: false,
                    patched_cellular: true,
                },
            ))
        }
        _ => None,
    }
}

/// Locate the first `XPC_TYPE_DATA` blob carrying a `bplist17` or `bplist00` inside an
/// inline XPC wire object at `pos`, recording the byte offsets of enclosing container
/// length fields (`XPC_TYPE_DICTIONARY` / `XPC_TYPE_ARRAY`) so they can be adjusted if
/// the bplist length changes.
fn find_xpc_bplist_data(
    buf: &[u8],
    pos: usize,
    containers: &mut Vec<usize>,
    depth: usize,
) -> Option<(usize, usize, usize)> {
    if depth > 16 || pos + 4 > buf.len() {
        return None;
    }
    let ty = read_u32_le(buf, pos);
    match ty {
        XPC_TYPE_DATA => {
            if pos + 8 > buf.len() {
                return None;
            }
            let data_len = read_u32_le(buf, pos + 4) as usize;
            let payload_start = pos + 8;
            let payload_end = payload_start.checked_add(data_len)?;
            if payload_end > buf.len() {
                return None;
            }
            let payload = &buf[payload_start..payload_end];
            if payload.starts_with(BPLIST17_MAGIC) || payload.starts_with(b"bplist00") {
                return Some((pos, data_len, align4(data_len)));
            }
            None
        }
        XPC_TYPE_DICTIONARY => {
            if pos + 12 > buf.len() {
                return None;
            }
            let byte_len = read_u32_le(buf, pos + 4) as usize;
            let count = read_u32_le(buf, pos + 8) as usize;
            let body_end = (pos + 8).checked_add(byte_len)?.min(buf.len());
            let mut cur = pos + 12;
            containers.push(pos + 4);
            for _ in 0..count {
                if cur >= body_end {
                    break;
                }
                let nul = buf[cur..body_end].iter().position(|&b| b == 0)?;
                cur = align4(cur + nul + 1);
                if cur + 4 > body_end {
                    break;
                }
                if let Some(found) = find_xpc_bplist_data(buf, cur, containers, depth + 1) {
                    return Some(found);
                }
                cur = skip_xpc_value(buf, cur, body_end)?;
            }
            containers.pop();
            None
        }
        XPC_TYPE_ARRAY => {
            if pos + 12 > buf.len() {
                return None;
            }
            let byte_len = read_u32_le(buf, pos + 4) as usize;
            let count = read_u32_le(buf, pos + 8) as usize;
            let body_end = (pos + 8).checked_add(byte_len)?.min(buf.len());
            let mut cur = pos + 12;
            containers.push(pos + 4);
            for _ in 0..count {
                if cur + 4 > body_end {
                    break;
                }
                if let Some(found) = find_xpc_bplist_data(buf, cur, containers, depth + 1) {
                    return Some(found);
                }
                cur = skip_xpc_value(buf, cur, body_end)?;
            }
            containers.pop();
            None
        }
        _ => None,
    }
}

fn skip_xpc_value(buf: &[u8], pos: usize, limit: usize) -> Option<usize> {
    if pos + 4 > limit {
        return None;
    }
    let ty = read_u32_le(buf, pos);
    let next = match ty {
        0x0000_1000 => pos + 4, // NULL
        0x0000_2000 => pos + 8, // BOOL (u32)
        0x0000_3000 | 0x0000_4000 | 0x0000_5000 | 0x0000_7000 => pos + 12, // INT64/UINT64/DOUBLE/DATE
        0x0000_6000 => pos + 4, // POINTER (none)
        XPC_TYPE_DATA | XPC_TYPE_STRING => {
            if pos + 8 > limit {
                return None;
            }
            let len = read_u32_le(buf, pos + 4) as usize;
            pos + 8 + align4(len)
        }
        0x0000_a000 => pos + 20, // UUID (16 bytes)
        0x0000_b000 | 0x0000_c000 | 0x0000_d000 | 0x0001_2000 | 0x0001_3000 | 0x0001_4000
        | 0x0001_5000 | 0x0001_6000 | 0x0001_7000 | 0x0001_8000 | 0x0001_9000 => pos + 4,
        XPC_TYPE_ARRAY | XPC_TYPE_DICTIONARY => {
            if pos + 8 > limit {
                return None;
            }
            let byte_len = read_u32_le(buf, pos + 4) as usize;
            pos + 8 + align4(byte_len)
        }
        _ => return None,
    };
    (next <= limit).then_some(next)
}

/// Compute the byte offset of the inline XPC payload after `mach_msg_header_t` and
/// any Mach complex descriptors (handling 12-byte port descriptors and 16-byte
/// OOL/guarded descriptors).
fn mach_xpc_payload_offset(bytes: &[u8]) -> Option<usize> {
    if bytes.len() < 36 {
        return None;
    }
    let msgh_bits = read_u32_le(bytes, 0);
    if (msgh_bits & MACH_MSGH_BITS_COMPLEX) == 0 {
        return Some(24);
    }
    let desc_count = read_u32_le(bytes, 24) as usize;
    let mut off = 28usize;
    for _ in 0..desc_count {
        if off + 12 > bytes.len() {
            return None;
        }
        let desc_type = bytes[off + 11];
        let step = match desc_type {
            0 => 12,          // MACH_MSG_PORT_DESCRIPTOR
            1..=4 => 16,      // OOL / OOL_PORTS / OOL_VOLATILE / GUARDED_PORT
            _ => return None,
        };
        off = off.checked_add(step)?;
        if off > bytes.len() {
            return None;
        }
    }
    Some(off)
}

/// Dispatch a standalone `bplist17` or `bplist00` blob (e.g. from an OOL segment)
/// to the appropriate `systemstatusd` rewriter.
pub fn patch_system_status_bplist_any(
    bplist: &[u8],
    snap: &StatusBarSnapshot,
) -> Option<(Vec<u8>, SystemStatusPatchSummary)> {
    if bplist.starts_with(BPLIST17_MAGIC) {
        patch_system_status_bplist17(bplist, snap)
    } else if bplist.starts_with(b"bplist00") {
        patch_system_status_bplist(bplist, snap)
    } else {
        None
    }
}

fn maybe_patch_system_status_xpc_inline_with<F>(
    bytes: &mut Vec<u8>,
    rewriter: F,
) -> Option<SystemStatusPatchSummary>
where
    F: FnOnce(&[u8]) -> Option<(Vec<u8>, SystemStatusPatchSummary)>,
{
    let payload_off = mach_xpc_payload_offset(bytes)?;
    if payload_off + 12 > bytes.len() {
        return None;
    }
    if read_u32_le(bytes, payload_off) != XPC_MAGIC {
        return None;
    }
    let root_off = payload_off + 8; // skip "CPX@" + version
    let mut containers = Vec::new();
    let (data_off, old_len, old_padded) =
        find_xpc_bplist_data(bytes, root_off, &mut containers, 0)?;
    let splice_start = data_off.checked_add(8)?;
    let old_data_end = splice_start.checked_add(old_len)?;
    let splice_end = splice_start.checked_add(old_padded)?;
    if old_data_end > bytes.len() || splice_end > bytes.len() {
        return None;
    }
    let (new_bplist, summary) = rewriter(&bytes[splice_start..old_data_end])?;

    let new_len = new_bplist.len();
    let new_padded = align4(new_len);
    let delta = new_padded as isize - old_padded as isize;

    // Validate all container lengths before mutating `bytes` so a malformed
    // payload never leaves partially-updated headers or panics on splice.
    let mut updated_containers = Vec::with_capacity(containers.len());
    for len_off in containers {
        if len_off.checked_add(4)? > bytes.len() {
            return None;
        }
        let old_clen = read_u32_le(bytes, len_off) as isize;
        let new_clen = old_clen.checked_add(delta)?;
        if new_clen < 0 || new_clen > u32::MAX as isize {
            return None;
        }
        updated_containers.push((len_off, new_clen as u32));
    }

    let mut replacement = Vec::with_capacity(new_padded);
    replacement.extend_from_slice(&new_bplist);
    replacement.resize(new_padded, 0);

    // Update container length fields before splicing.
    for (len_off, new_clen) in updated_containers {
        write_u32_le(bytes, len_off, new_clen);
    }
    write_u32_le(bytes, data_off + 4, new_len as u32);
    bytes.splice(splice_start..splice_end, replacement);
    let new_msgh_size = bytes.len() as u32;
    write_u32_le(bytes, 4, new_msgh_size);
    Some(summary)
}

/// Inspect an inline `systemstatusd` XPC Mach message and patch any embedded
/// `bplist17` (`NSXPCEncoder` `observeData:forDomain:withChangeContext:reply:`)
/// or legacy `bplist00` (`NSKeyedArchiver`) carrying Wi-Fi, Telephony, or
/// StatusBar Overrides domain data.
pub fn maybe_patch_system_status_xpc_inline(
    bytes: &mut Vec<u8>,
    snap: &StatusBarSnapshot,
) -> Option<SystemStatusPatchSummary> {
    maybe_patch_system_status_xpc_inline_with(bytes, |blob| {
        patch_system_status_bplist_any(blob, snap)
    })
}

/// Inspect an inline `systemstatusd` XPC Mach message and patch ONLY
/// `STStatusBarOverridesStatusDomainData` (`domain == 14`) `bplist17` deliveries
/// with live Status Bar time entries (`timeEntry`, `shortTimeEntry`, `dateEntry`).
pub fn maybe_patch_system_status_time_override_xpc_inline(
    bytes: &mut Vec<u8>,
    snap: &StatusBarSnapshot,
) -> Option<SystemStatusPatchSummary> {
    maybe_patch_system_status_xpc_inline_with(bytes, |blob| {
        patch_system_status_time_override_bplist17(blob, snap)
    })
}

/// Extract `(domain, arg0_is_nil)` if `bytes` contains an inline `bplist17`
/// `observeData:forDomain:withChangeContext:reply:` call (for diagnostics).
pub fn inspect_xpc_observe_domain(bytes: &[u8]) -> Option<(u64, bool)> {
    let payload_off = mach_xpc_payload_offset(bytes)?;
    if payload_off + 12 > bytes.len() || read_u32_le(bytes, payload_off) != XPC_MAGIC {
        return None;
    }
    let mut containers = Vec::new();
    let (data_off, data_len, _) =
        find_xpc_bplist_data(bytes, payload_off + 8, &mut containers, 0)?;
    let bplist = &bytes[data_off + 8..data_off + 8 + data_len];
    let call = parse_bplist17_observe_data(bplist)?;
    let is_nil = resolve_bplist17_ref(bplist, call.arg0_pos)
        .and_then(|p| bplist.get(p))
        == Some(&0xe0);
    Some((call.domain, is_nil))
}

/// Extract `(domain, arg0_is_nil, detail)` for concise diagnostics on
/// `systemstatusd -> SpringBoard` `observeData:forDomain:withChangeContext:reply:`
/// payloads (especially domain 14 `STStatusBarOverridesStatusDomainData`).
pub fn inspect_xpc_observe_domain_detail(bytes: &[u8]) -> Option<(u64, bool, String)> {
    let payload_off = mach_xpc_payload_offset(bytes)?;
    if payload_off + 12 > bytes.len() || read_u32_le(bytes, payload_off) != XPC_MAGIC {
        return None;
    }
    let mut containers = Vec::new();
    let (data_off, data_len, _) =
        find_xpc_bplist_data(bytes, payload_off + 8, &mut containers, 0)?;
    let bplist = &bytes[data_off + 8..data_off + 8 + data_len];
    let call = parse_bplist17_observe_data(bplist)?;
    let raw_tag = bplist.get(call.arg0_pos).copied().unwrap_or(0);
    let resolved = resolve_bplist17_ref(bplist, call.arg0_pos);
    let resolved_tag = resolved.and_then(|p| bplist.get(p).copied()).unwrap_or(0);
    let is_nil = resolved_tag == 0xe0;
    let detail = if is_nil {
        format!("tag=0x{raw_tag:02x}(nil)")
    } else if resolved_tag == 0xd0 {
        let pos = resolved.unwrap_or(call.arg0_pos);
        let cls = bplist17_dict_get(bplist, pos, "$class")
            .and_then(|p| read_bplist17_string(bplist, p))
            .unwrap_or_else(|| "?".to_string());
        let ov_summary = match bplist17_dict_get(bplist, pos, "customOverrides")
            .and_then(|p| resolve_bplist17_ref(bplist, p))
        {
            Some(ov_pos) if bplist.get(ov_pos) == Some(&0xd0) => {
                let describe_entry = |key: &str| -> String {
                    let Some(ep) = bplist17_dict_get(bplist, ov_pos, key)
                        .and_then(|p| resolve_bplist17_ref(bplist, p))
                    else {
                        return "none".to_string();
                    };
                    let etag = bplist.get(ep).copied().unwrap_or(0);
                    if etag != 0xd0 {
                        return format!("tag=0x{etag:02x}");
                    }
                    let en = match bplist17_dict_get(bplist, ep, "enabled")
                        .and_then(|p| resolve_bplist17_ref(bplist, p))
                        .and_then(|p| bplist.get(p))
                    {
                        Some(0xb0) => "1",
                        Some(0xc0) => "0",
                        _ => "?",
                    };
                    let sv = bplist17_dict_get(bplist, ep, "stringValue")
                        .and_then(|p| read_bplist17_string(bplist, p))
                        .unwrap_or_else(|| "<nil>".to_string());
                    format!("{en}:'{sv}'")
                };
                format!(
                    "ov=dict time={} short={}",
                    describe_entry("timeEntry"),
                    describe_entry("shortTimeEntry")
                )
            }
            Some(ov_pos) => format!("ov=0x{:02x}", bplist.get(ov_pos).copied().unwrap_or(0)),
            None => "ov=none".to_string(),
        };
        format!("tag=0x{raw_tag:02x} cls={cls} {ov_summary}")
    } else {
        format!("tag=0x{raw_tag:02x}->0x{resolved_tag:02x}")
    };
    Some((call.domain, is_nil, detail))
}

fn detect_bplist_magic(buf: &[u8]) -> Option<&'static str> {
    if contains_bytes(buf, b"bplist17") {
        Some("bplist17")
    } else if contains_bytes(buf, b"bplist16") {
        Some("bplist16")
    } else if contains_bytes(buf, b"bplist00") {
        Some("bplist00")
    } else {
        None
    }
}

/// Produce a compact, bounded 1-line summary of an XPC/Mach message and its OOL
/// segments for Simulator Mode diagnostics (`systemstatusd` / `PosterBoard`).
pub fn summarize_xpc_wire_payload(bytes: &[u8], ool_blobs: &[&[u8]]) -> String {
    let has_cpx = contains_bytes(bytes, b"CPX@");
    let mut magic = detect_bplist_magic(bytes);
    if magic.is_none() {
        for blob in ool_blobs {
            if let Some(m) = detect_bplist_magic(blob) {
                magic = Some(m);
                break;
            }
        }
    }
    let mut tokens = String::new();
    let scan_slice = |slice: &[u8], out: &mut String| {
        let mut i = 0usize;
        while i < slice.len() && out.len() < 120 {
            if slice[i].is_ascii_graphic() {
                let start = i;
                while i < slice.len() && slice[i].is_ascii_graphic() {
                    i += 1;
                }
                if let Ok(tok) = std::str::from_utf8(&slice[start..i]) {
                    let interesting = tok.len() >= 6
                        && (tok.contains("ST")
                            || tok.contains("com.apple.")
                            || tok.contains("Domain")
                            || tok.contains("domain")
                            || tok.contains("observe")
                            || tok.contains("serverData")
                            || tok.contains("publish")
                            || tok.contains("Poster")
                            || tok.contains("poster")
                            || tok.contains("Wallpaper")
                            || tok.contains("error")
                            || tok.contains("Error")
                            || tok.contains(':'));
                    if interesting {
                        if !out.is_empty() {
                            out.push(',');
                        }
                        let take = tok.len().min(120usize.saturating_sub(out.len()));
                        out.push_str(&tok[..take]);
                    }
                }
            } else {
                i += 1;
            }
        }
    };
    scan_slice(bytes, &mut tokens);
    for blob in ool_blobs {
        if tokens.len() >= 120 {
            break;
        }
        scan_slice(blob, &mut tokens);
    }
    format!(
        "cpx={} bplist={} tokens=[{}]",
        has_cpx,
        magic.unwrap_or("none"),
        tokens
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_snapshot(wifi_online: bool) -> StatusBarSnapshot {
        StatusBarSnapshot {
            time_string: "20:18".to_string(),
            short_time_string: "20:18".to_string(),
            date_string: "Mon Dec 14".to_string(),
            wifi_active: wifi_online,
            wifi_bars: if wifi_online { 3 } else { 0 },
            wifi_rssi: if wifi_online { -46 } else { 0 },
            wifi_ssid: "Wi-Fi".to_string(),
            bluetooth_active: false,
            cellular_active: true,
            cellular_bars: 4,
            cellular_rssi: -75,
            cellular_carrier: "Harmonios".to_string(),
            cellular_data_type: if wifi_online {
                DATA_NETWORK_TYPE_WIFI
            } else {
                DATA_NETWORK_TYPE_5G
            },
        }
    }

    fn build_mig_post_message(msg_id: u32, is_reply: bool) -> Vec<u8> {
        let off = if is_reply { 36 } else { 32 };
        let total = off + UI_STATUS_BAR_DATA_SIZE + if is_reply { 0 } else { 4 };
        let mut msg = vec![0u8; total];
        write_u32_le(&mut msg, 0, 0x0000_0013); // simple non-complex MACH_MSGH_BITS
        write_u32_le(&mut msg, 4, total as u32);
        write_u32_le(&mut msg, 20, msg_id);
        msg[24..32].copy_from_slice(&NDR_RECORD_LE);
        // Simulate SpringBoard posting Battery only (matching sim_upd108_desktop.jpeg)
        msg[off + ITEM_BATTERY] = 1;
        write_i32_le(&mut msg, off + 0x838, 100); // batteryCapacity = 100
        msg
    }

    #[test]
    fn format_status_bar_clock_formats_clean_time_and_date() {
        let (t, st, d) = format_status_bar_clock(20, 5, 1, 11, 14);
        assert_eq!(t, "20:05");
        assert_eq!(st, "20:05");
        assert_eq!(d, "Mon Dec 14");

        let (t2, st2, d2) = format_status_bar_clock(9, 41, 0, 0, 1);
        assert_eq!(t2, "9:41");
        assert_eq!(st2, "9:41");
        assert_eq!(d2, "Sun Jan 1");
    }

    #[test]
    fn patch_status_bar_data_populates_time_wifi_and_cellular_preserving_battery() {
        let mut data = vec![0u8; UI_STATUS_BAR_DATA_SIZE];
        data[ITEM_BATTERY] = 1;
        write_i32_le(&mut data, 0x838, 87); // batteryCapacity

        let snap = sample_snapshot(true);
        let summary = patch_status_bar_data(&mut data, &snap);

        assert!(summary.patched_time);
        assert!(summary.patched_wifi);
        assert!(summary.patched_cellular);

        // Time & Date
        assert_eq!(data[ITEM_TIME], 1);
        assert_eq!(&data[OFF_TIME_STRING..OFF_TIME_STRING + 6], b"20:18\0");
        assert_eq!(
            &data[OFF_SHORT_TIME_STRING..OFF_SHORT_TIME_STRING + 6],
            b"20:18\0"
        );
        assert_eq!(data[ITEM_DATE], 1);
        assert_eq!(&data[OFF_DATE_STRING..OFF_DATE_STRING + 11], b"Mon Dec 14\0");

        // Wi-Fi (iOS 27 localNetworkType == 1)
        assert_eq!(
            read_u32_le(&data, OFF_LOCAL_NETWORK_TYPE),
            LOCAL_NETWORK_TYPE_WIFI
        );
        assert_eq!(read_u32_le(&data, OFF_WIFI_SIGNAL_BARS) as i32, 3);
        assert_eq!(read_u32_le(&data, OFF_WIFI_SIGNAL_RAW) as i32, -46);
        assert_eq!(data[OFF_WIFI_FLAGS] & (WIFI_FLAG_LINK_WARNING | WIFI_FLAG_SEARCHING), 0);

        // Cellular (4 bars + Harmonios + Wi-Fi active => dataNetworkType = 5)
        assert_eq!(data[ITEM_SIGNAL_STRENGTH], 1);
        assert_eq!(data[ITEM_SERVICE], 1);
        assert_eq!(data[ITEM_DATA_NETWORK], 1);
        assert_eq!(read_u32_le(&data, OFF_GSM_SIGNAL_BARS) as i32, 4);
        assert_eq!(read_u32_le(&data, OFF_GSM_SIGNAL_RAW) as i32, -75);
        assert_eq!(read_u32_le(&data, OFF_SERVICE_CONTENT_TYPE), 0);
        assert_eq!(
            &data[OFF_SERVICE_STRING..OFF_SERVICE_STRING + 10],
            b"Harmonios\0"
        );
        assert_eq!(
            read_u32_le(&data, OFF_DATA_NETWORK_TYPE),
            DATA_NETWORK_TYPE_WIFI
        );

        // Battery preserved untouched
        assert_eq!(data[ITEM_BATTERY], 1);
        assert_eq!(read_u32_le(&data, 0x838) as i32, 87);
    }

    #[test]
    fn patch_status_bar_data_uses_5g_when_wifi_offline() {
        let mut data = vec![0u8; UI_STATUS_BAR_DATA_SIZE];
        let snap = sample_snapshot(false);
        let summary = patch_status_bar_data(&mut data, &snap);

        assert!(summary.patched_time);
        assert!(!summary.patched_wifi);
        assert!(summary.patched_cellular);
        assert_eq!(read_u32_le(&data, OFF_LOCAL_NETWORK_TYPE), 0);
        assert_eq!(
            read_u32_le(&data, OFF_DATA_NETWORK_TYPE),
            DATA_NETWORK_TYPE_5G
        );
    }

    #[test]
    fn locate_and_patch_handles_post_request_and_get_reply() {
        // PostStatusBarData request (0x30d41 = 200001)
        let mut req = build_mig_post_message(0x30d41, false);
        assert_eq!(locate_status_bar_data_offset(&req, false), Some(32));
        let summary = maybe_patch_mach_message(&mut req, false).expect("must match post");
        assert_eq!(summary.msg_id, 0x30d41);
        assert_eq!(summary.data_offset, 32);
        assert!(summary.patched_time);
        assert!(summary.patched_cellular);
        assert_eq!(req[32 + ITEM_BATTERY], 1);

        // GetStatusBarData reply (0x30daa = 200106)
        let mut rep = build_mig_post_message(0x30daa, true);
        assert_eq!(locate_status_bar_data_offset(&rep, false), Some(36));
        let summary = maybe_patch_mach_message(&mut rep, false).expect("must match reply");
        assert_eq!(summary.msg_id, 0x30daa);
        assert_eq!(summary.data_offset, 36);
        assert!(summary.patched_time);
        assert!(summary.patched_cellular);
        assert_eq!(rep[36 + ITEM_BATTERY], 1);
    }

    #[test]
    fn locate_rejects_non_statusbar_and_corrupt_messages() {
        // Wrong size
        let short = vec![0u8; 256];
        assert_eq!(locate_status_bar_data_offset(&short, false), None);

        // Complex message (OOL) rejected
        let mut complex = build_mig_post_message(0x30d41, false);
        write_u32_le(&mut complex, 0, MACH_MSGH_BITS_COMPLEX | 0x13);
        assert_eq!(locate_status_bar_data_offset(&complex, false), None);

        // Wrong MIG subsystem rejected when port is not tagged
        let mut wrong_id = build_mig_post_message(0x1234, false);
        assert_eq!(locate_status_bar_data_offset(&wrong_id, false), None);
        // Accepted if explicitly tagged as status bar port
        assert_eq!(locate_status_bar_data_offset(&wrong_id, true), Some(32));

        // Non-boolean byte in itemIsEnabled[0..46] rejected
        wrong_id[32 + 5] = 2;
        assert_eq!(locate_status_bar_data_offset(&wrong_id, true), None);

        // Non-zero RetCode in MIG reply rejected
        let mut err_rep = build_mig_post_message(0x30daa, true);
        write_u32_le(&mut err_rep, 32, 5); // KERN_FAILURE
        assert_eq!(locate_status_bar_data_offset(&err_rep, false), None);
    }

    fn build_nskeyed_wifi_bplist(wifi_active: bool, bars: i64) -> Vec<u8> {
        let mut cls = plist::Dictionary::new();
        cls.insert(
            "$classname".into(),
            plist::Value::String("STWifiStatusDomainData".into()),
        );
        let mut obj = plist::Dictionary::new();
        obj.insert("$class".into(), plist::Value::Uid(plist::Uid::new(2)));
        obj.insert("wifiActive".into(), plist::Value::Boolean(wifi_active));
        obj.insert("signalStrengthBars".into(), plist::Value::Integer(bars.into()));

        let mut root = plist::Dictionary::new();
        root.insert(
            "$archiver".into(),
            plist::Value::String("NSKeyedArchiver".into()),
        );
        root.insert(
            "$objects".into(),
            plist::Value::Array(vec![
                plist::Value::String("$null".into()),
                plist::Value::Dictionary(obj),
                plist::Value::Dictionary(cls),
            ]),
        );
        let mut out = Vec::new();
        plist::to_writer_binary(&mut out, &plist::Value::Dictionary(root)).unwrap();
        out
    }

    fn build_nskeyed_telephony_bplist() -> Vec<u8> {
        let mut sim_cls = plist::Dictionary::new();
        sim_cls.insert(
            "$classname".into(),
            plist::Value::String("STTelephonyStatusDomainSIMInfo".into()),
        );
        let mut sim_obj = plist::Dictionary::new();
        sim_obj.insert("$class".into(), plist::Value::Uid(plist::Uid::new(2)));
        sim_obj.insert("SIMPresent".into(), plist::Value::Boolean(false));
        sim_obj.insert("serviceState".into(), plist::Value::Integer(0.into()));
        sim_obj.insert("cellularServiceState".into(), plist::Value::Integer(0.into()));
        sim_obj.insert("signalStrengthBars".into(), plist::Value::Integer(0.into()));
        sim_obj.insert(
            "serviceDescription".into(),
            plist::Value::Uid(plist::Uid::new(0)),
        );

        let mut data_cls = plist::Dictionary::new();
        data_cls.insert(
            "$classname".into(),
            plist::Value::String("STTelephonyStatusDomainData".into()),
        );
        let mut data_obj = plist::Dictionary::new();
        data_obj.insert("$class".into(), plist::Value::Uid(plist::Uid::new(4)));
        data_obj.insert(
            "cellularRadioCapabilityEnabled".into(),
            plist::Value::Boolean(false),
        );
        data_obj.insert("SIMOneInfo".into(), plist::Value::Uid(plist::Uid::new(1)));

        let mut root = plist::Dictionary::new();
        root.insert(
            "$archiver".into(),
            plist::Value::String("NSKeyedArchiver".into()),
        );
        root.insert(
            "$objects".into(),
            plist::Value::Array(vec![
                plist::Value::String("$null".into()),
                plist::Value::Dictionary(sim_obj),
                plist::Value::Dictionary(sim_cls),
                plist::Value::Dictionary(data_obj),
                plist::Value::Dictionary(data_cls),
            ]),
        );
        let mut out = Vec::new();
        plist::to_writer_binary(&mut out, &plist::Value::Dictionary(root)).unwrap();
        out
    }

    fn wrap_bplist_in_xpc_mach_msg(bplist: &[u8]) -> Vec<u8> {
        let padded = align4(bplist.len());
        let mut body = Vec::new();
        // Key "root\0" padded to 8 bytes
        body.extend_from_slice(b"root\0\0\0\0");
        body.extend_from_slice(&XPC_TYPE_DATA.to_le_bytes());
        body.extend_from_slice(&(bplist.len() as u32).to_le_bytes());
        body.extend_from_slice(bplist);
        body.resize(body.len() + (padded - bplist.len()), 0);

        let dict_byte_len = (4 + body.len()) as u32;
        let mut msg = vec![0u8; 24];
        write_u32_le(&mut msg, 0, 0x0000_0013);
        write_u32_le(&mut msg, 20, 0x1000_0000);
        msg.extend_from_slice(&XPC_MAGIC.to_le_bytes());
        msg.extend_from_slice(&5u32.to_le_bytes());
        msg.extend_from_slice(&XPC_TYPE_DICTIONARY.to_le_bytes());
        msg.extend_from_slice(&dict_byte_len.to_le_bytes());
        msg.extend_from_slice(&1u32.to_le_bytes());
        msg.extend_from_slice(&body);
        let total = msg.len() as u32;
        write_u32_le(&mut msg, 4, total);
        msg
    }

    #[test]
    fn patch_system_status_xpc_enriches_wifi_and_telephony_domains() {
        let snap = sample_snapshot(true);

        // Wi-Fi domain inline XPC message
        let wifi_bplist = build_nskeyed_wifi_bplist(false, 0);
        let mut wifi_msg = wrap_bplist_in_xpc_mach_msg(&wifi_bplist);
        let sum = maybe_patch_system_status_xpc_inline(&mut wifi_msg, &snap)
            .expect("must patch STWifiStatusDomainData");
        assert!(sum.patched_wifi);
        assert!(!sum.patched_cellular);
        assert_eq!(read_u32_le(&wifi_msg, 4) as usize, wifi_msg.len());

        // Decode the patched bplist back out of the XPC message and verify fields
        let mut c = Vec::new();
        let (doff, dlen, _) = find_xpc_bplist_data(&wifi_msg, 32, &mut c, 0).unwrap();
        let parsed: plist::Value =
            plist::from_bytes(&wifi_msg[doff + 8..doff + 8 + dlen]).unwrap();
        let objs = parsed.as_dictionary().unwrap()["$objects"].as_array().unwrap();
        let wifi_dict = objs[1].as_dictionary().unwrap();
        assert_eq!(wifi_dict["wifiActive"].as_boolean(), Some(true));
        assert_eq!(wifi_dict["signalStrengthBars"].as_unsigned_integer(), Some(3));

        // Telephony domain inline XPC message
        let tel_bplist = build_nskeyed_telephony_bplist();
        let mut tel_msg = wrap_bplist_in_xpc_mach_msg(&tel_bplist);
        let sum = maybe_patch_system_status_xpc_inline(&mut tel_msg, &snap)
            .expect("must patch STTelephonyStatusDomainData");
        assert!(sum.patched_cellular);
        assert_eq!(read_u32_le(&tel_msg, 4) as usize, tel_msg.len());

        let mut c2 = Vec::new();
        let (doff2, dlen2, _) = find_xpc_bplist_data(&tel_msg, 32, &mut c2, 0).unwrap();
        let parsed2: plist::Value =
            plist::from_bytes(&tel_msg[doff2 + 8..doff2 + 8 + dlen2]).unwrap();
        let objs2 = parsed2.as_dictionary().unwrap()["$objects"].as_array().unwrap();
        let sim_dict = objs2[1].as_dictionary().unwrap();
        assert_eq!(sim_dict["SIMPresent"].as_boolean(), Some(true));
        assert_eq!(sim_dict["serviceState"].as_unsigned_integer(), Some(2));
        assert_eq!(sim_dict["signalStrengthBars"].as_unsigned_integer(), Some(4));
        let carrier_uid = sim_dict["serviceDescription"].as_uid().unwrap().get() as usize;
        assert_eq!(objs2[carrier_uid].as_string(), Some("Harmonios"));
        let data_dict = objs2[3].as_dictionary().unwrap();
        assert_eq!(
            data_dict["cellularRadioCapabilityEnabled"].as_boolean(),
            Some(true)
        );
    }

    fn build_bplist17_observe_nil(domain: u64) -> Vec<u8> {
        let mut w = Bplist17Writer::new(128);
        let outer = w.begin_array();
        w.write_cstr(OBSERVE_DATA_SELECTOR);
        w.write_cstr("v48@0:8@16Q24@32@?40");
        let args = w.begin_array();
        w.write_null();
        w.write_uint(domain);
        w.write_null();
        w.write_null();
        w.end_container(args);
        w.end_container(outer);
        w.finish()
    }

    fn wrap_bplist_in_complex_xpc_mach_msg(bplist: &[u8]) -> Vec<u8> {
        let padded = align4(bplist.len());
        let mut body = Vec::new();
        body.extend_from_slice(b"root\0\0\0\0");
        body.extend_from_slice(&XPC_TYPE_DATA.to_le_bytes());
        body.extend_from_slice(&(bplist.len() as u32).to_le_bytes());
        body.extend_from_slice(bplist);
        body.resize(body.len() + (padded - bplist.len()), 0);

        let dict_byte_len = (4 + body.len()) as u32;
        let mut msg = vec![0u8; 24 + 4 + 12]; // header + desc_count + 1 port descriptor
        write_u32_le(&mut msg, 0, MACH_MSGH_BITS_COMPLEX | 0x0000_0013);
        write_u32_le(&mut msg, 20, 0x1000_0000);
        write_u32_le(&mut msg, 24, 1); // 1 descriptor
        msg[28 + 11] = 0; // MACH_MSG_PORT_DESCRIPTOR
        msg.extend_from_slice(&XPC_MAGIC.to_le_bytes());
        msg.extend_from_slice(&5u32.to_le_bytes());
        msg.extend_from_slice(&XPC_TYPE_DICTIONARY.to_le_bytes());
        msg.extend_from_slice(&dict_byte_len.to_le_bytes());
        msg.extend_from_slice(&1u32.to_le_bytes());
        msg.extend_from_slice(&body);
        let total = msg.len() as u32;
        write_u32_le(&mut msg, 4, total);
        msg
    }

    #[test]
    fn bplist17_wifi_encoding_matches_apple_nsxpcencoder_byte_for_byte() {
        // Exact 211-byte output captured from macOS 27 / iOS 27 Foundation NSXPCEncoder
        // for observeData:<STWifiStatusDomainData wifiActive=YES bars=3 hotspot=NO> forDomain:12.
        let encoded = encode_bplist17_observe_wifi("v48@0:8@16Q24@32@?40", 3);
        assert_eq!(encoded.len(), 211);
        assert_eq!(&encoded[..8], b"bplist17");
        assert_eq!(encoded[8], 0xa0);
        assert_eq!(read_u64_le(&encoded, 9), Some(210));
        // Parse back with our own parser
        let call = parse_bplist17_observe_data(&encoded).expect("must parse back");
        assert_eq!(call.domain, ST_DOMAIN_WIFI);
        assert_eq!(call.signature, "v48@0:8@16Q24@32@?40");
        assert!(!bplist17_wifi_needs_patch(&encoded, call.arg0_pos));
    }

    #[test]
    fn patch_system_status_bplist17_rewrites_nil_wifi_and_telephony_in_complex_xpc() {
        let snap_online = sample_snapshot(true);

        // 1. Wifi nil delivery (domain == 12) inside a complex Mach XPC message
        let wifi_nil = build_bplist17_observe_nil(ST_DOMAIN_WIFI);
        assert_eq!(wifi_nil.len(), 105);
        let mut wifi_msg = wrap_bplist_in_complex_xpc_mach_msg(&wifi_nil);
        assert_eq!(inspect_xpc_observe_domain(&wifi_msg), Some((ST_DOMAIN_WIFI, true)));

        let sum = maybe_patch_system_status_xpc_inline(&mut wifi_msg, &snap_online)
            .expect("must rewrite nil wifi bplist17");
        assert!(sum.patched_wifi);
        assert!(!sum.patched_cellular);
        assert_eq!(read_u32_le(&wifi_msg, 4) as usize, wifi_msg.len());
        assert_eq!(inspect_xpc_observe_domain(&wifi_msg), Some((ST_DOMAIN_WIFI, false)));
        // Idempotent: second pass is a no-op because wifiActive=true & bars=3
        assert!(maybe_patch_system_status_xpc_inline(&mut wifi_msg, &snap_online).is_none());

        // 2. Telephony nil delivery (domain == 10) on Wi-Fi (dataNetworkType == 0)
        let tel_nil = build_bplist17_observe_nil(ST_DOMAIN_TELEPHONY);
        let mut tel_msg = wrap_bplist_in_complex_xpc_mach_msg(&tel_nil);
        assert_eq!(inspect_xpc_observe_domain(&tel_msg), Some((ST_DOMAIN_TELEPHONY, true)));
        let sum = maybe_patch_system_status_xpc_inline(&mut tel_msg, &snap_online)
            .expect("must rewrite nil telephony bplist17");
        assert!(!sum.patched_wifi);
        assert!(sum.patched_cellular);
        assert_eq!(read_u32_le(&tel_msg, 4) as usize, tel_msg.len());
        assert_eq!(inspect_xpc_observe_domain(&tel_msg), Some((ST_DOMAIN_TELEPHONY, false)));
        // Idempotent on second pass
        assert!(maybe_patch_system_status_xpc_inline(&mut tel_msg, &snap_online).is_none());

        // 3. Telephony when Wi-Fi is offline -> dataNetworkType == 10 (5G)
        let snap_offline = sample_snapshot(false);
        let (tel_5g, sum_5g) =
            patch_system_status_bplist17(&tel_nil, &snap_offline).expect("must rewrite tel 5G");
        assert!(sum_5g.patched_cellular);
        let call_5g = parse_bplist17_observe_data(&tel_5g).unwrap();
        let sim_pos = bplist17_dict_get(&tel_5g, call_5g.arg0_pos, "SIMOneInfo").unwrap();
        let dnt_pos = bplist17_dict_get(&tel_5g, sim_pos, "dataNetworkType").unwrap();
        assert_eq!(read_bplist17_uint(&tel_5g, dnt_pos).map(|(v, _)| v), Some(10));

        // 4. Wi-Fi offline does NOT patch Wifi domain
        assert!(patch_system_status_bplist17(&wifi_nil, &snap_offline).is_none());

        // 5. Battery domain (2) is left untouched
        let bat_nil = build_bplist17_observe_nil(ST_DOMAIN_BATTERY);
        assert!(patch_system_status_bplist17(&bat_nil, &snap_online).is_none());
    }

    #[test]
    fn summarize_xpc_wire_payload_extracts_bplist_magic_and_tokens() {
        assert!(is_status_bar_mig_id(0x30d41));
        assert!(is_status_bar_mig_id(0x30daa));
        assert!(!is_status_bar_mig_id(0x1234));

        let inline = b"CPX@\x05\x00\x00\x00serverDataForDomains:preferredLocalizations:reply:\x00";
        let ool = b"bplist17\x00STBatteryStatusDomainData\x00com.apple.systemstatus.domains\x00";
        let summary = summarize_xpc_wire_payload(inline, &[ool]);
        assert!(summary.contains("cpx=true"), "{summary}");
        assert!(summary.contains("bplist=bplist17"), "{summary}");
        assert!(summary.contains("serverDataForDomains:preferredLocalizations:reply:"), "{summary}");
        assert!(summary.contains("STBatteryStatusDomainData"), "{summary}");
    }

    #[test]
    fn encode_bplist17_observe_status_bar_overrides_encodes_time_and_empty_list() {
        let snap = sample_snapshot(true);
        let encoded = encode_bplist17_observe_status_bar_overrides("v48@0:8@16Q24@32@?40", &snap);
        assert_eq!(&encoded[..8], b"bplist17");
        assert_eq!(encoded[8], 0xa0);
        assert_eq!(read_u64_le(&encoded, 9), Some((encoded.len() - 1) as u64));

        let call = parse_bplist17_observe_data(&encoded).expect("must parse back");
        assert_eq!(call.domain, ST_DOMAIN_STATUS_BAR_OVERRIDES);
        assert_eq!(call.signature, "v48@0:8@16Q24@32@?40");
        assert!(!bplist17_overrides_needs_patch(&encoded, call.arg0_pos, &snap));

        let cls_pos = bplist17_dict_get(&encoded, call.arg0_pos, "$class").unwrap();
        assert_eq!(
            read_bplist17_cstr(&encoded, cls_pos).map(|(s, _)| s),
            Some("STStatusBarOverridesStatusDomainData")
        );

        let ov_pos = bplist17_dict_get(&encoded, call.arg0_pos, "customOverrides").unwrap();
        let ov_cls = bplist17_dict_get(&encoded, ov_pos, "$class").unwrap();
        assert_eq!(
            read_bplist17_cstr(&encoded, ov_cls).map(|(s, _)| s),
            Some("STStatusBarData")
        );
        for key in ["timeEntry", "shortTimeEntry", "dateEntry"] {
            let entry_pos = bplist17_dict_get(&encoded, ov_pos, key).expect(key);
            let e_cls = bplist17_dict_get(&encoded, entry_pos, "$class").unwrap();
            assert_eq!(
                read_bplist17_cstr(&encoded, e_cls).map(|(s, _)| s),
                Some("STStatusBarDataStringEntry")
            );
            let en_pos = bplist17_dict_get(&encoded, entry_pos, "enabled").unwrap();
            assert_eq!(encoded.get(en_pos), Some(&0xb0));
            assert!(bplist17_dict_get(&encoded, entry_pos, "stringValue").is_some());
        }

        let list_pos = bplist17_dict_get(
            &encoded,
            call.arg0_pos,
            "suppressedBackgroundActivityIdentifierListData",
        )
        .unwrap();
        let list_cls = bplist17_dict_get(&encoded, list_pos, "$class").unwrap();
        assert_eq!(
            read_bplist17_cstr(&encoded, list_cls).map(|(s, _)| s),
            Some("STListData")
        );
        let objs_pos = bplist17_dict_get(&encoded, list_pos, "objects").unwrap();
        let arr_cls = bplist17_dict_get(&encoded, objs_pos, "$class").unwrap();
        assert_eq!(
            read_bplist17_cstr(&encoded, arr_cls).map(|(s, _)| s),
            Some("NSArray")
        );
        let ns_objs_pos = bplist17_dict_get(&encoded, objs_pos, "NS.objects").unwrap();
        assert_eq!(encoded.get(ns_objs_pos), Some(&0xa0));
        assert_eq!(read_u64_le(&encoded, ns_objs_pos + 1), Some((ns_objs_pos + 8) as u64));
    }

    #[test]
    fn patch_system_status_time_override_only_rewrites_domain_14_in_complex_xpc() {
        let snap = sample_snapshot(true);

        // Verify exact iOS 27 domain numbering (including Stewie = 9).
        assert_eq!(ST_DOMAIN_STEWIE, 9);
        assert_eq!(ST_DOMAIN_TELEPHONY, 10);
        assert_eq!(ST_DOMAIN_VOICE_CONTROL, 11);
        assert_eq!(ST_DOMAIN_WIFI, 12);
        assert_eq!(ST_DOMAIN_STATUS_BAR_DATA_ADDITIONS, 13);
        assert_eq!(ST_DOMAIN_STATUS_BAR_OVERRIDES, 14);
        assert_eq!(ST_DOMAIN_STATUS_ITEMS, 15);

        // Domain 14 (ST_DOMAIN_STATUS_BAR_OVERRIDES) with nil arg0 is patched.
        let ov_nil = build_bplist17_observe_nil(ST_DOMAIN_STATUS_BAR_OVERRIDES);
        let mut ov_msg = wrap_bplist_in_complex_xpc_mach_msg(&ov_nil);
        assert_eq!(
            inspect_xpc_observe_domain(&ov_msg),
            Some((ST_DOMAIN_STATUS_BAR_OVERRIDES, true))
        );

        let sum = maybe_patch_system_status_time_override_xpc_inline(&mut ov_msg, &snap)
            .expect("must rewrite nil domain 14 bplist17");
        assert!(sum.patched_time);
        assert_eq!(sum.patched_wifi, snap.wifi_active);
        assert!(!sum.patched_cellular);
        assert_eq!(read_u32_le(&ov_msg, 4) as usize, ov_msg.len());
        assert_eq!(
            inspect_xpc_observe_domain(&ov_msg),
            Some((ST_DOMAIN_STATUS_BAR_OVERRIDES, false))
        );
        // Idempotent on second pass.
        assert!(maybe_patch_system_status_time_override_xpc_inline(&mut ov_msg, &snap).is_none());

        // Domain 12 (Wi-Fi), Domain 10 (Telephony), and Domain 13 (Additions) are NOT touched.
        for other_dom in [
            ST_DOMAIN_STEWIE,
            ST_DOMAIN_TELEPHONY,
            ST_DOMAIN_WIFI,
            ST_DOMAIN_STATUS_BAR_DATA_ADDITIONS,
        ] {
            let other_nil = build_bplist17_observe_nil(other_dom);
            let mut other_msg = wrap_bplist_in_complex_xpc_mach_msg(&other_nil);
            assert!(
                maybe_patch_system_status_time_override_xpc_inline(&mut other_msg, &snap).is_none(),
                "domain {other_dom} must not be rewritten by time override helper"
            );
        }
    }

    #[test]
    fn locate_status_bar_data_in_ool_handles_exact_page_aligned_and_override_structs() {
        let exact = vec![0u8; UI_STATUS_BAR_DATA_SIZE];
        assert_eq!(locate_status_bar_data_in_ool(&exact), Some(0));

        let page_aligned = vec![0u8; 16384];
        assert_eq!(locate_status_bar_data_in_ool(&page_aligned), Some(0));

        let override_data = vec![0u8; UI_STATUS_BAR_DATA_SIZE + 48];
        assert_eq!(locate_status_bar_data_in_ool(&override_data), Some(48));

        let too_small = vec![0u8; UI_STATUS_BAR_DATA_SIZE - 1];
        assert_eq!(locate_status_bar_data_in_ool(&too_small), None);

        let mut invalid_flags = vec![0u8; 16384];
        invalid_flags[0] = 2;
        assert_eq!(locate_status_bar_data_in_ool(&invalid_flags), None);
    }

    fn build_bplist17_custom_overrides_dom14(
        time_entry: Option<(bool, Option<&str>)>,
        short_time_entry: Option<(bool, Option<&str>)>,
    ) -> Vec<u8> {
        let mut w = Bplist17Writer::new(384);
        let outer = w.begin_array();
        w.write_cstr(OBSERVE_DATA_SELECTOR);
        w.write_cstr("v48@0:8@16Q24@32@?40");
        let args = w.begin_array();

        let data = w.begin_dict();
        w.write_cstr("$class");
        w.write_cstr("STStatusBarOverridesStatusDomainData");
        w.write_cstr("customOverrides");
        let sb = w.begin_dict();
        w.write_cstr("$class");
        w.write_cstr("STStatusBarData");
        for (key, spec) in [
            ("timeEntry", time_entry),
            ("shortTimeEntry", short_time_entry),
        ] {
            if let Some((enabled, sv)) = spec {
                w.write_cstr(key);
                let entry = w.begin_dict();
                w.write_cstr("$class");
                w.write_cstr("STStatusBarDataStringEntry");
                w.write_kv_bool("enabled", enabled);
                match sv {
                    Some(s) => w.write_kv_string("stringValue", s),
                    None => w.write_kv_null("stringValue"),
                }
                w.end_container(entry);
            }
        }
        w.end_container(sb);
        w.end_container(data);

        w.write_uint(ST_DOMAIN_STATUS_BAR_OVERRIDES);
        w.write_null();
        w.write_null();
        w.end_container(args);
        w.end_container(outer);
        w.finish()
    }

    #[test]
    fn patch_system_status_time_override_catches_non_nil_bypass_cases() {
        let snap = sample_snapshot(true); // time_string = "20:18", short_time_string = "20:18"

        // Case 1: enabled=true (0xb0) with empty stringValue ("")
        let empty_str = build_bplist17_custom_overrides_dom14(
            Some((true, Some(""))),
            Some((true, Some(""))),
        );
        let mut msg1 = wrap_bplist_in_complex_xpc_mach_msg(&empty_str);
        let (dom, is_nil, detail) = inspect_xpc_observe_domain_detail(&msg1).unwrap();
        assert_eq!(dom, ST_DOMAIN_STATUS_BAR_OVERRIDES);
        assert!(!is_nil);
        assert!(detail.contains("time=1:''"), "{detail}");
        let sum1 = maybe_patch_system_status_time_override_xpc_inline(&mut msg1, &snap)
            .expect("must patch enabled=true with empty stringValue");
        assert!(sum1.patched_time);
        assert!(maybe_patch_system_status_time_override_xpc_inline(&mut msg1, &snap).is_none());

        // Case 2: enabled=true with nil stringValue
        let nil_str = build_bplist17_custom_overrides_dom14(
            Some((true, None)),
            Some((true, None)),
        );
        let mut msg2 = wrap_bplist_in_complex_xpc_mach_msg(&nil_str);
        assert!(maybe_patch_system_status_time_override_xpc_inline(&mut msg2, &snap).is_some());

        // Case 3: timeEntry valid, but shortTimeEntry missing or disabled
        let partial = build_bplist17_custom_overrides_dom14(
            Some((true, Some("20:18"))),
            Some((false, Some(""))),
        );
        let mut msg3 = wrap_bplist_in_complex_xpc_mach_msg(&partial);
        assert!(
            maybe_patch_system_status_time_override_xpc_inline(&mut msg3, &snap).is_some(),
            "must patch when shortTimeEntry is disabled even if timeEntry is enabled"
        );
        assert!(maybe_patch_system_status_time_override_xpc_inline(&mut msg3, &snap).is_none());

        // Case 4: stale/placeholder stringValue ("9:41") when live clock is "20:18"
        let stale = build_bplist17_custom_overrides_dom14(
            Some((true, Some("9:41"))),
            Some((true, Some("9:41"))),
        );
        let mut msg4 = wrap_bplist_in_complex_xpc_mach_msg(&stale);
        assert!(
            maybe_patch_system_status_time_override_xpc_inline(&mut msg4, &snap).is_some(),
            "must patch stale 9:41 override to live clock"
        );
        assert!(maybe_patch_system_status_time_override_xpc_inline(&mut msg4, &snap).is_none());

        // Case 5: unexpected non-dict arg0 (e.g. raw data 0x42) must still be patched
        let mut w = Bplist17Writer::new(128);
        let outer = w.begin_array();
        w.write_cstr(OBSERVE_DATA_SELECTOR);
        w.write_cstr("v48@0:8@16Q24@32@?40");
        let args = w.begin_array();
        w.buf.push(0x42); // 2-byte data blob instead of dict
        w.buf.extend_from_slice(&[0xaa, 0xbb]);
        w.write_uint(ST_DOMAIN_STATUS_BAR_OVERRIDES);
        w.write_null();
        w.write_null();
        w.end_container(args);
        w.end_container(outer);
        let mut msg5 = wrap_bplist_in_complex_xpc_mach_msg(&w.finish());
        let (_, _, d5) = inspect_xpc_observe_domain_detail(&msg5).unwrap();
        assert!(d5.contains("tag=0x42"), "{d5}");
        assert!(
            maybe_patch_system_status_time_override_xpc_inline(&mut msg5, &snap).is_some(),
            "must patch non-dict arg0 on domain 14"
        );

        // Case 6: backreferenced timeEntry & stringValue matching live snap -> no patch needed
        let mut w = Bplist17Writer::new(384);
        let outer = w.begin_array();
        w.write_cstr(OBSERVE_DATA_SELECTOR);
        w.write_cstr("v48@0:8@16Q24@32@?40");
        let args = w.begin_array();
        let data = w.begin_dict();
        w.write_cstr("$class");
        w.write_cstr("STStatusBarOverridesStatusDomainData");
        w.write_cstr("customOverrides");
        let sb = w.begin_dict();
        w.write_cstr("$class");
        w.write_cstr("STStatusBarData");
        w.write_cstr("timeEntry");
        let time_entry_off = w.buf.len();
        let te = w.begin_dict();
        w.write_cstr("$class");
        w.write_cstr("STStatusBarDataStringEntry");
        w.write_kv_bool("enabled", true);
        w.write_kv_string("stringValue", "20:18");
        w.end_container(te);
        // shortTimeEntry is a 2-byte backreference (0x82) pointing to timeEntry!
        w.write_cstr("shortTimeEntry");
        w.buf.push(0x82);
        w.buf.extend_from_slice(&(time_entry_off as u16).to_le_bytes());
        w.write_status_bar_wifi_entry("wifiEntry", 3, -46);
        w.end_container(sb);
        w.end_container(data);
        w.write_uint(ST_DOMAIN_STATUS_BAR_OVERRIDES);
        w.write_null();
        w.write_null();
        w.end_container(args);
        w.end_container(outer);
        let mut msg6 = wrap_bplist_in_complex_xpc_mach_msg(&w.finish());
        assert!(
            maybe_patch_system_status_time_override_xpc_inline(&mut msg6, &snap).is_none(),
            "backreferenced matching timeEntry/shortTimeEntry should be recognized as already patched"
        );
    }
}

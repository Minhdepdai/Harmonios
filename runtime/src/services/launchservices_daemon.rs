//! Local XPC service for Apple's LaunchServices daemon (`lsd`):
//! - `com.apple.lsd.mapdb`
//! - `com.apple.lsd.open`
//! - `com.apple.lsd.advertisingidentifiers`
//! - `com.apple.lsd.modifydb`
//! - `com.apple.lsd.icons`
//!
//! Provides an in-memory app record and URL-scheme registry along with bounded
//! XPC request/reply handling for bundle record lookups, URL scheme checks, and
//! deterministic advertising identifier queries.

use super::system_service::{MachServiceResult, SystemService};
use crate::darwin::xpc::{console_line, word};
use crate::darwin::Process;
use crate::xpc::{XpcDecoder, XpcReplyBuilder, XPC_MAGIC};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::RwLock;

const XPC_PIPE_REQUEST: u32 = 0x4000_0000;
const XPC_PIPE_REPLY: u32 = 0x2000_0000;
const XPC_CONN_REPLY: u32 = 0x3000_0000;

/// Zeroed RFC-4122 UUID returned when Limit Ad Tracking is active.
pub const ZERO_ADVERTISING_IDENTIFIER: &str = "00000000-0000-0000-0000-000000000000";

/// Mach/XPC service names handled by `LaunchServicesDaemonService`.
pub const SERVICE_NAMES: [&str; 5] = [
    "com.apple.lsd.mapdb",
    "com.apple.lsd.open",
    "com.apple.lsd.advertisingidentifiers",
    "com.apple.lsd.modifydb",
    "com.apple.lsd.icons",
];

const BUILTIN_URL_SCHEMES: [&str; 6] = ["http", "https", "tel", "mailto", "sms", "app-settings"];

/// Metadata for an installed application registered with LaunchServices.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AppRecord {
    pub bundle_id: String,
    pub bundle_path: String,
    pub container_path: String,
    pub version: String,
    pub url_schemes: Vec<String>,
}

impl AppRecord {
    pub fn new(
        bundle_id: impl Into<String>,
        bundle_path: impl Into<String>,
        container_path: impl Into<String>,
        version: impl Into<String>,
        url_schemes: Vec<String>,
    ) -> Self {
        Self {
            bundle_id: bundle_id.into(),
            bundle_path: bundle_path.into(),
            container_path: container_path.into(),
            version: version.into(),
            url_schemes,
        }
    }
}

/// In-memory LaunchServices database state.
#[derive(Debug, Default)]
pub struct LaunchServicesState {
    records: HashMap<String, AppRecord>,
    scheme_index: HashMap<String, String>,
    advertising_tracking_enabled: bool,
    advertising_identifier: String,
}

impl LaunchServicesState {
    pub fn new() -> Self {
        Self {
            records: HashMap::new(),
            scheme_index: HashMap::new(),
            advertising_tracking_enabled: false,
            advertising_identifier: ZERO_ADVERTISING_IDENTIFIER.to_string(),
        }
    }

    pub fn register_app(&mut self, record: AppRecord) {
        if let Some(old) = self.records.remove(&record.bundle_id) {
            for scheme in old.url_schemes {
                let lower = scheme.to_ascii_lowercase();
                if self.scheme_index.get(&lower) == Some(&old.bundle_id) {
                    self.scheme_index.remove(&lower);
                }
            }
        }
        for scheme in &record.url_schemes {
            let lower = scheme.trim().to_ascii_lowercase();
            if !lower.is_empty() {
                self.scheme_index.insert(lower, record.bundle_id.clone());
            }
        }
        self.records.insert(record.bundle_id.clone(), record);
    }

    pub fn unregister_app(&mut self, bundle_id: &str) -> bool {
        let Some(old) = self.records.remove(bundle_id) else {
            return false;
        };
        for scheme in old.url_schemes {
            let lower = scheme.to_ascii_lowercase();
            if self.scheme_index.get(&lower) == Some(&old.bundle_id) {
                self.scheme_index.remove(&lower);
            }
        }
        true
    }

    pub fn lookup_bundle(&self, bundle_id: &str) -> Option<&AppRecord> {
        self.records.get(bundle_id)
    }

    pub fn lookup_by_path(&self, bundle_path: &str) -> Option<&AppRecord> {
        self.records.values().find(|r| r.bundle_path == bundle_path)
    }

    pub fn first_record(&self) -> Option<&AppRecord> {
        self.records.values().next()
    }

    pub fn lookup_url_scheme(&self, scheme: &str) -> Option<&AppRecord> {
        let lower = scheme.trim().to_ascii_lowercase();
        let bundle_id = self.scheme_index.get(&lower)?;
        self.records.get(bundle_id)
    }

    pub fn can_open_scheme(&self, scheme: &str) -> bool {
        let lower = scheme.trim().to_ascii_lowercase();
        if lower.is_empty() {
            return false;
        }
        BUILTIN_URL_SCHEMES.contains(&lower.as_str()) || self.scheme_index.contains_key(&lower)
    }
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum LsdOperation<'a> {
    AdvertisingIdentifier,
    CanOpenUrl,
    OpenUrl,
    UrlSchemeQuery,
    BundleQuery,
    Ack,
    Unknown(&'a str),
}

#[derive(Debug)]
pub struct LaunchServicesDaemonService {
    port: AtomicU32,
    calls: AtomicUsize,
    state: RwLock<LaunchServicesState>,
}

impl Default for LaunchServicesDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl LaunchServicesDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            calls: AtomicUsize::new(0),
            state: RwLock::new(LaunchServicesState::new()),
        }
    }

    /// Register or update an application record and its URL schemes.
    pub fn register_app(&self, record: AppRecord) {
        self.state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .register_app(record);
    }

    /// Remove an application record by bundle identifier.
    pub fn unregister_app(&self, bundle_id: &str) -> bool {
        self.state
            .write()
            .unwrap_or_else(|e| e.into_inner())
            .unregister_app(bundle_id)
    }

    /// Look up an application record by `bundle_id`.
    pub fn lookup_bundle(&self, bundle_id: &str) -> Option<AppRecord> {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .lookup_bundle(bundle_id)
            .cloned()
    }

    /// Look up an application record by `bundle_path`.
    pub fn lookup_by_path(&self, bundle_path: &str) -> Option<AppRecord> {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .lookup_by_path(bundle_path)
            .cloned()
    }

    /// Return the first registered application record (used for current-process queries).
    pub fn first_registered_app(&self) -> Option<AppRecord> {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .first_record()
            .cloned()
    }

    /// Look up the application record handling a given URL scheme.
    pub fn lookup_url_scheme(&self, scheme: &str) -> Option<AppRecord> {
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .lookup_url_scheme(scheme)
            .cloned()
    }

    /// Check whether a URL or bare scheme is openable (`http`, `https`, `tel`, `mailto`,
    /// `sms`, `app-settings`, or any scheme registered via `register_app`).
    pub fn can_open_url(&self, url_or_scheme: &str) -> bool {
        let Some(scheme) = Self::extract_url_scheme(url_or_scheme) else {
            return false;
        };
        self.state
            .read()
            .unwrap_or_else(|e| e.into_inner())
            .can_open_scheme(scheme)
    }

    /// Return `(advertising_identifier_uuid, is_advertising_tracking_enabled)`.
    pub fn advertising_identifier(&self) -> (String, bool) {
        let guard = self.state.read().unwrap_or_else(|e| e.into_inner());
        if !guard.advertising_tracking_enabled {
            return (ZERO_ADVERTISING_IDENTIFIER.to_string(), false);
        }
        (guard.advertising_identifier.clone(), true)
    }

    /// Generate a deterministic RFC-4122 v4 UUID string from a seed.
    pub fn deterministic_uuid_string(seed: &[u8]) -> String {
        let mut lo: u64 = 0xcbf2_9ce4_8422_2325;
        let mut hi: u64 = 0x8422_2325_cbf2_9ce4;
        for &b in seed {
            lo ^= b as u64;
            lo = lo.wrapping_mul(0x0000_0100_0000_01b3);
            hi ^= (b as u64).wrapping_mul(31);
            hi = hi.wrapping_mul(0x0000_0100_0000_01b3);
        }
        let mut uuid = [0u8; 16];
        uuid[..8].copy_from_slice(&lo.to_le_bytes());
        uuid[8..].copy_from_slice(&hi.to_le_bytes());
        uuid[6] = (uuid[6] & 0x0f) | 0x40; // version 4
        uuid[8] = (uuid[8] & 0x3f) | 0x80; // variant 1
        format!(
            "{:02X}{:02X}{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}-{:02X}{:02X}{:02X}{:02X}{:02X}{:02X}",
            uuid[0], uuid[1], uuid[2], uuid[3],
            uuid[4], uuid[5],
            uuid[6], uuid[7],
            uuid[8], uuid[9],
            uuid[10], uuid[11], uuid[12], uuid[13], uuid[14], uuid[15],
        )
    }

    fn extract_url_scheme(input: &str) -> Option<&str> {
        let trimmed = input.trim();
        if trimmed.is_empty() {
            return None;
        }
        let scheme = match trimmed.split_once(':') {
            Some((prefix, _)) => prefix,
            None => trimmed,
        };
        let valid = !scheme.is_empty()
            && scheme
                .bytes()
                .all(|b| matches!(b, b'a'..=b'z' | b'A'..=b'Z' | b'0'..=b'9' | b'+' | b'-' | b'.'));
        valid.then_some(scheme)
    }

    fn xpc_payload(request: &[u8]) -> Option<&[u8]> {
        let bits = word(request, 0)?;
        let is_complex = (bits & 0x8000_0000) != 0;
        if !is_complex {
            return request.get(24..);
        }
        let desc_count = word(request, 24)? as usize;
        if desc_count > 16 {
            return None;
        }
        let mut off = 28;
        let limit = request.len().min(28 + desc_count * 16 + 16);
        while off + 4 <= limit {
            if word(request, off) == Some(XPC_MAGIC) {
                return request.get(off..);
            }
            off += 4;
        }
        None
    }

    fn looks_like_lsd_request(payload: &[u8]) -> bool {
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return false;
        };
        for key in [
            b"action".as_slice(),
            b"operation".as_slice(),
            b"command".as_slice(),
            b"advertisingIdentifier".as_slice(),
            b"getAdvertisingIdentifier".as_slice(),
            b"canOpenURL".as_slice(),
            b"openURL".as_slice(),
            b"lookupURLScheme".as_slice(),
            b"urlScheme".as_slice(),
            b"scheme".as_slice(),
            b"getBundleRecord".as_slice(),
            b"lookupBundle".as_slice(),
            b"bundleIdentifier".as_slice(),
            b"bundleID".as_slice(),
            b"bundlePath".as_slice(),
            b"mapdb".as_slice(),
        ] {
            if XpcDecoder::dictionary_get(root, key).is_some() {
                return true;
            }
        }
        false
    }

    fn first_string<'a>(root: crate::xpc::Value<'a>, keys: &[&[u8]]) -> Option<&'a str> {
        for key in keys {
            if let Some(val) = XpcDecoder::dictionary_get(root, key) {
                if let Some(s) = XpcDecoder::string(val) {
                    return Some(s);
                }
            }
        }
        None
    }

    fn classify_operation<'a>(root: crate::xpc::Value<'a>) -> LsdOperation<'a> {
        let op_name = Self::first_string(
            root,
            &[
                b"operation",
                b"action",
                b"command",
                b"msg",
                b"message",
                b"selector",
            ],
        );

        if let Some(name) = op_name {
            return match name {
                "advertisingidentifiers"
                | "getAdvertisingIdentifier"
                | "getAdvertisingIdentifier:"
                | "advertisingIdentifier" => LsdOperation::AdvertisingIdentifier,
                "canOpenURL" | "canOpenURL:" | "canOpenURLScheme" | "isURLSchemeSupported" => {
                    LsdOperation::CanOpenUrl
                }
                "openURL" | "openURL:" | "openSensitiveURL:withOptions:" => LsdOperation::OpenUrl,
                "lookupURLScheme"
                | "queryURLScheme"
                | "applicationForURLScheme"
                | "applicationForURLScheme:"
                | "urlSchemes" => LsdOperation::UrlSchemeQuery,
                "getBundleRecord"
                | "getBundleRecordForCurrentProcess"
                | "bundleRecordForCurrentProcess"
                | "bundleRecordForBundleIdentifier:"
                | "applicationRecordForBundleIdentifier:"
                | "currentApplicationRecord"
                | "getApplicationRecord"
                | "lookupBundle"
                | "mapdb" => LsdOperation::BundleQuery,
                "modifydb" | "icons" | "getIcon" => LsdOperation::Ack,
                other => LsdOperation::Unknown(other),
            };
        }

        if XpcDecoder::dictionary_get(root, b"getAdvertisingIdentifier").is_some()
            || XpcDecoder::dictionary_get(root, b"advertisingIdentifier").is_some()
        {
            return LsdOperation::AdvertisingIdentifier;
        }
        if XpcDecoder::dictionary_get(root, b"canOpenURL").is_some() {
            return LsdOperation::CanOpenUrl;
        }
        if XpcDecoder::dictionary_get(root, b"openURL").is_some() {
            return LsdOperation::OpenUrl;
        }
        if XpcDecoder::dictionary_get(root, b"lookupURLScheme").is_some()
            || XpcDecoder::dictionary_get(root, b"urlScheme").is_some()
            || XpcDecoder::dictionary_get(root, b"scheme").is_some()
        {
            return LsdOperation::UrlSchemeQuery;
        }
        if XpcDecoder::dictionary_get(root, b"getBundleRecord").is_some()
            || XpcDecoder::dictionary_get(root, b"lookupBundle").is_some()
            || XpcDecoder::dictionary_get(root, b"mapdb").is_some()
            || XpcDecoder::dictionary_get(root, b"bundleIdentifier").is_some()
            || XpcDecoder::dictionary_get(root, b"bundleID").is_some()
            || XpcDecoder::dictionary_get(root, b"bundlePath").is_some()
        {
            return LsdOperation::BundleQuery;
        }
        LsdOperation::Unknown("")
    }

    /// Decode an XPC request payload and serialize the reply Mach message into `reply_buf`.
    pub fn dispatch_xpc_payload(
        &self,
        payload: &[u8],
        reply_port: u32,
        is_pipe: bool,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let root = XpcDecoder::parse_root(payload)?;
        let op = Self::classify_operation(root);
        let msg_id = if is_pipe {
            XPC_PIPE_REPLY
        } else {
            XPC_CONN_REPLY
        };

        match op {
            LsdOperation::AdvertisingIdentifier => {
                let (idfa, enabled) = self.advertising_identifier();
                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                builder.put_string(b"advertisingIdentifier", idfa.as_bytes())?;
                builder.put_bool(b"isAdvertisingTrackingEnabled", enabled)?;
                builder.put_int64(b"error", 0)?;
                builder.finish()
            }
            LsdOperation::CanOpenUrl | LsdOperation::OpenUrl => {
                let url = Self::first_string(
                    root,
                    &[
                        b"url",
                        b"URL",
                        b"canOpenURL",
                        b"openURL",
                        b"urlScheme",
                        b"scheme",
                    ],
                )
                .unwrap_or("");
                let allowed = self.can_open_url(url);
                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                if matches!(op, LsdOperation::CanOpenUrl) {
                    builder.put_bool(b"canOpen", allowed)?;
                } else {
                    builder.put_bool(b"success", allowed)?;
                }
                builder.put_int64(b"error", 0)?;
                builder.finish()
            }
            LsdOperation::UrlSchemeQuery => {
                let raw = Self::first_string(
                    root,
                    &[b"urlScheme", b"scheme", b"lookupURLScheme", b"url", b"URL"],
                )
                .unwrap_or("");
                let scheme = Self::extract_url_scheme(raw).unwrap_or("");
                let allowed = self.can_open_url(raw);
                let record = if !scheme.is_empty() {
                    self.lookup_url_scheme(scheme)
                } else {
                    None
                };
                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                builder.put_bool(b"canOpen", allowed)?;
                if let Some(rec) = record {
                    builder.put_string(b"bundleIdentifier", rec.bundle_id.as_bytes())?;
                    builder.put_string(b"bundlePath", rec.bundle_path.as_bytes())?;
                    builder.put_string(b"containerPath", rec.container_path.as_bytes())?;
                    builder.put_string(b"version", rec.version.as_bytes())?;
                    builder.put_bool(b"found", true)?;
                } else {
                    builder.put_bool(b"found", allowed)?;
                }
                builder.put_int64(b"error", 0)?;
                builder.finish()
            }
            LsdOperation::BundleQuery => {
                let bundle_id = Self::first_string(
                    root,
                    &[
                        b"bundleIdentifier",
                        b"bundleID",
                        b"bundle_id",
                        b"identifier",
                        b"getBundleRecord",
                        b"lookupBundle",
                    ],
                )
                .unwrap_or("");
                let bundle_path =
                    Self::first_string(root, &[b"bundlePath", b"path"]).unwrap_or("");

                let record = if !bundle_id.is_empty() {
                    self.lookup_bundle(bundle_id)
                } else if !bundle_path.is_empty() {
                    self.lookup_by_path(bundle_path)
                } else {
                    self.first_registered_app()
                };

                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                if let Some(rec) = record {
                    builder.put_string(b"bundleIdentifier", rec.bundle_id.as_bytes())?;
                    builder.put_string(b"bundlePath", rec.bundle_path.as_bytes())?;
                    builder.put_string(b"containerPath", rec.container_path.as_bytes())?;
                    builder.put_string(b"version", rec.version.as_bytes())?;
                    builder.put_bool(b"found", true)?;
                } else {
                    builder.put_string(b"bundleIdentifier", bundle_id.as_bytes())?;
                    builder.put_string(b"bundlePath", b"")?;
                    builder.put_string(b"containerPath", b"")?;
                    builder.put_string(b"version", b"")?;
                    builder.put_bool(b"found", false)?;
                }
                builder.put_int64(b"error", 0)?;
                builder.finish()
            }
            LsdOperation::Ack => {
                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                builder.put_int64(b"error", 0)?;
                builder.finish()
            }
            LsdOperation::Unknown(_) => {
                let mut builder = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
                builder.set_message_id(msg_id);
                builder.put_int64(b"error", -1)?;
                builder.put_string(b"XPCErrorDescription", b"Service unavailable")?;
                builder.finish()
            }
        }
    }
}

impl SystemService for LaunchServicesDaemonService {
    fn name(&self) -> &'static str {
        "com.apple.lsd.mapdb"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            if process.ports.has_send(existing) || process.ports.acquire_send(existing) {
                return Some(existing);
            }
            return None;
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self.port.compare_exchange(
            existing,
            candidate,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => Some(candidate),
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                (existing != 0 && process.ports.has_receive(existing)).then_some(existing)
            }
        }
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let my_port = self.port.load(Ordering::Acquire);
        if remote_dest == 0 || my_port == 0 || remote_dest != my_port {
            return None;
        }
        let reply_port = word(request, 12)?;
        if reply_port == 0 {
            return Some(MachServiceResult::Accepted);
        }
        let id = word(request, 20)?;
        let payload = Self::xpc_payload(request)?;
        let is_pipe = id == XPC_PIPE_REQUEST;
        let len = self.dispatch_xpc_payload(payload, reply_port, is_pipe, reply_buf)?;
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        if call < 8 {
            console_line(
                process,
                format_args!(
                    "[lsd] handle_mach id=0x{:x} reply=0x{:x} len={}",
                    id, reply_port, len
                ),
            );
        }
        Some(MachServiceResult::Reply(len))
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        let my_port = self.port.load(Ordering::Acquire);
        if my_port != 0 && remote_dest == my_port {
            return true;
        }
        connections.contains(&remote_dest) && Self::looks_like_lsd_request(payload)
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        self.dispatch_xpc_payload(payload, reply_port, false, reply_buf)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn build_xpc_request(build_fn: impl FnOnce(&mut XpcReplyBuilder<'_>) -> Option<()>) -> Vec<u8> {
        let mut buf = vec![0u8; 512];
        let mut builder = XpcReplyBuilder::new_simple(&mut buf, 0x1003).expect("new_simple");
        build_fn(&mut builder).expect("populate");
        let len = builder.finish().expect("finish");
        buf[24..len].to_vec()
    }

    #[test]
    fn app_registration_and_lookup_by_id_path_and_scheme() {
        let svc = LaunchServicesDaemonService::new();
        let record = AppRecord::new(
            "com.example.Notes",
            "/private/var/containers/Bundle/Application/1111/Notes.app",
            "/HarmoniosData/Containers/com.example.Notes",
            "2.4.1",
            vec!["notes".to_string(), "x-notes".to_string()],
        );
        svc.register_app(record.clone());

        assert_eq!(svc.lookup_bundle("com.example.Notes"), Some(record.clone()));
        assert_eq!(
            svc.lookup_by_path("/private/var/containers/Bundle/Application/1111/Notes.app"),
            Some(record.clone())
        );
        assert_eq!(svc.lookup_url_scheme("NOTES"), Some(record));
        assert!(svc.can_open_url("notes://open/123"));
        assert!(!svc.can_open_url("unknownscheme://open"));

        assert!(svc.unregister_app("com.example.Notes"));
        assert_eq!(svc.lookup_bundle("com.example.Notes"), None);
        assert!(!svc.can_open_url("notes://open/123"));
    }

    #[test]
    fn can_open_url_xpc_handles_builtin_and_registered_schemes() {
        let svc = LaunchServicesDaemonService::new();
        svc.register_app(AppRecord::new(
            "com.example.Pay",
            "/Applications/Pay.app",
            "/HarmoniosData/Containers/com.example.Pay",
            "1.0",
            vec!["payapp".to_string()],
        ));

        for (url, expected) in [
            ("https://example.com", true),
            ("http://example.com", true),
            ("tel:+15551234", true),
            ("mailto:test@example.com", true),
            ("payapp://checkout", true),
            ("missingapp://checkout", false),
        ] {
            let payload = build_xpc_request(|b| {
                b.put_string(b"operation", b"canOpenURL")?;
                b.put_string(b"url", url.as_bytes())
            });
            let mut reply = [0u8; 512];
            let len = svc
                .dispatch_xpc_payload(&payload, 0x2003, false, &mut reply)
                .expect("dispatch canOpenURL");
            let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
            assert_eq!(
                XpcDecoder::dictionary_get(root, b"canOpen").and_then(XpcDecoder::bool_val),
                Some(expected),
                "url={url}"
            );
            assert_eq!(
                XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
                Some(0)
            );
        }
    }

    #[test]
    fn open_url_xpc_returns_success_bool() {
        let svc = LaunchServicesDaemonService::new();
        let payload = build_xpc_request(|b| {
            b.put_string(b"operation", b"openURL")?;
            b.put_string(b"URL", b"https://harmonios.local")
        });
        let mut reply = [0u8; 512];
        let len = svc
            .dispatch_xpc_payload(&payload, 0x2003, true, &mut reply)
            .expect("dispatch openURL");
        assert_eq!(word(&reply, 20), Some(XPC_PIPE_REPLY));
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"success").and_then(XpcDecoder::bool_val),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
    }

    #[test]
    fn advertising_identifier_xpc_returns_zero_uuid_when_tracking_disabled() {
        let svc = LaunchServicesDaemonService::new();
        let payload = build_xpc_request(|b| {
            b.put_string(b"operation", b"getAdvertisingIdentifier")
        });
        let mut reply = [0u8; 512];
        let len = svc
            .dispatch_xpc_payload(&payload, 0x2003, false, &mut reply)
            .expect("dispatch advertising identifier");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"advertisingIdentifier")
                .and_then(XpcDecoder::string),
            Some(ZERO_ADVERTISING_IDENTIFIER)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"isAdvertisingTrackingEnabled")
                .and_then(XpcDecoder::bool_val),
            Some(false)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
    }

    #[test]
    fn bundle_lookup_xpc_returns_registered_and_default_metadata() {
        let svc = LaunchServicesDaemonService::new();
        svc.register_app(AppRecord::new(
            "com.example.Maps",
            "/Applications/Maps.app",
            "/HarmoniosData/Containers/com.example.Maps",
            "3.2.0",
            vec!["maps".to_string()],
        ));

        let hit_payload = build_xpc_request(|b| {
            b.put_string(b"operation", b"getBundleRecord")?;
            b.put_string(b"bundleIdentifier", b"com.example.Maps")
        });
        let mut reply = [0u8; 512];
        let len = svc
            .dispatch_xpc_payload(&hit_payload, 0x2003, false, &mut reply)
            .expect("dispatch hit");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse hit");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"bundleIdentifier").and_then(XpcDecoder::string),
            Some("com.example.Maps")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"bundlePath").and_then(XpcDecoder::string),
            Some("/Applications/Maps.app")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"containerPath").and_then(XpcDecoder::string),
            Some("/HarmoniosData/Containers/com.example.Maps")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"version").and_then(XpcDecoder::string),
            Some("3.2.0")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"found").and_then(XpcDecoder::bool_val),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );

        let miss_payload = build_xpc_request(|b| {
            b.put_string(b"operation", b"lookupBundle")?;
            b.put_string(b"bundleIdentifier", b"com.example.Missing")
        });
        let len = svc
            .dispatch_xpc_payload(&miss_payload, 0x2003, false, &mut reply)
            .expect("dispatch miss");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse miss");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"bundlePath").and_then(XpcDecoder::string),
            Some("")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"found").and_then(XpcDecoder::bool_val),
            Some(false)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );
    }

    #[test]
    fn unknown_operation_returns_bounded_error_reply() {
        let svc = LaunchServicesDaemonService::new();
        let payload = build_xpc_request(|b| b.put_string(b"operation", b"unsupportedOp"));
        let mut reply = [0u8; 512];
        let len = svc
            .dispatch_xpc_payload(&payload, 0x2003, false, &mut reply)
            .expect("dispatch unknown");
        assert!(len < reply.len());
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse unknown reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(-1)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"XPCErrorDescription")
                .and_then(XpcDecoder::string),
            Some("Service unavailable")
        );
    }

    #[test]
    fn url_scheme_query_and_current_process_bundle_lookup() {
        let svc = LaunchServicesDaemonService::new();
        svc.register_app(AppRecord::new(
            "com.example.Current",
            "/Applications/Current.app",
            "/HarmoniosData/Containers/com.example.Current",
            "4.0",
            vec!["currapp".to_string()],
        ));

        let scheme_payload = build_xpc_request(|b| {
            b.put_string(b"operation", b"lookupURLScheme")?;
            b.put_string(b"urlScheme", b"currapp")
        });
        let mut reply = [0u8; 512];
        let len = svc
            .dispatch_xpc_payload(&scheme_payload, 0x2003, false, &mut reply)
            .expect("scheme reply");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse scheme reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"canOpen").and_then(XpcDecoder::bool_val),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"bundleIdentifier").and_then(XpcDecoder::string),
            Some("com.example.Current")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"error").and_then(XpcDecoder::int64),
            Some(0)
        );

        let curr_payload = build_xpc_request(|b| {
            b.put_string(b"selector", b"bundleRecordForCurrentProcess")
        });
        let len = svc
            .dispatch_xpc_payload(&curr_payload, 0x2003, false, &mut reply)
            .expect("current bundle reply");
        let root = XpcDecoder::parse_root(&reply[24..len]).expect("parse current bundle reply");
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"bundleIdentifier").and_then(XpcDecoder::string),
            Some("com.example.Current")
        );
        assert_eq!(
            XpcDecoder::dictionary_get(root, b"found").and_then(XpcDecoder::bool_val),
            Some(true)
        );
    }
}

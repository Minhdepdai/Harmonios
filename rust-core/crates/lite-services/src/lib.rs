//! Pure-Rust standalone Apple system services for HarmoniosLite.
//!
//! Provides zero-simulator-bloat implementations of core Darwin daemons
//! (`cfprefsd`, `securityd`, `containermanagerd`, `lsd`, and lightweight
//! system stubs) wired into a [`lite_ipc::BootstrapNamespace`].

pub mod cfprefsd;
pub mod containermanager;
pub mod lsd;
pub mod securityd;
pub mod system_stubs;

pub use cfprefsd::{CfprefsdService, PrefValue};
pub use containermanager::{ContainerInfo, ContainerManagerService};
pub use lsd::{BundleRecord, LaunchServicesService};
pub use securityd::{
    KeychainError, KeychainItem, SecuritydService, ERR_SEC_DUPLICATE_ITEM, ERR_SEC_ITEM_NOT_FOUND,
    ERR_SEC_SUCCESS,
};
pub use system_stubs::{
    BackBoardHidService, CARenderServerService, KeepAliveStub, LogdService, MobileGestaltService,
    NotificationCenterService, RunningBoardService, TimedService,
};

use lite_ipc::BootstrapNamespace;
use std::collections::BTreeMap;
use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

/// Telemetry log marker emitted once all standalone Rust services are registered.
pub const SERVICES_READY_MARKER: &str = "[TUNE] lite_rust_services_ready=1";

/// Resolved per-bundle sandbox directory layout under `guest-data/<bundleId>`.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SandboxPaths {
    pub bundle_id: String,
    pub root: PathBuf,
    pub documents: PathBuf,
    pub library: PathBuf,
    pub preferences: PathBuf,
    pub keychain: PathBuf,
    pub caches: PathBuf,
    pub application_support: PathBuf,
    pub tmp: PathBuf,
}

impl SandboxPaths {
    /// Resolves `base_dir/guest-data/<bundleId>` and all standard Apple sandbox subdirectories.
    pub fn new(base_dir: impl AsRef<Path>, bundle_id: impl Into<String>) -> Self {
        let bundle_id = bundle_id.into();
        let safe_bundle = storage::sanitize_component(&bundle_id);
        let root = base_dir.as_ref().join("guest-data").join(safe_bundle);
        let documents = root.join("Documents");
        let library = root.join("Library");
        let preferences = library.join("Preferences");
        let keychain = library.join("Keychain");
        let caches = library.join("Caches");
        let application_support = library.join("Application Support");
        let tmp = root.join("tmp");

        Self {
            bundle_id,
            root,
            documents,
            library,
            preferences,
            keychain,
            caches,
            application_support,
            tmp,
        }
    }

    /// Creates all sandbox directories on disk if they do not already exist.
    pub fn ensure_dirs(&self) -> io::Result<()> {
        for dir in [
            &self.root,
            &self.documents,
            &self.library,
            &self.preferences,
            &self.keychain,
            &self.caches,
            &self.application_support,
            &self.tmp,
        ] {
            fs::create_dir_all(dir)?;
        }
        Ok(())
    }

    /// Builds the standard guest environment variables for this sandbox.
    pub fn env_vars(&self) -> BTreeMap<String, String> {
        let home = self.root.to_string_lossy().into_owned();
        let tmpdir = self.tmp.to_string_lossy().into_owned();

        let mut env = BTreeMap::new();
        env.insert("HOME".into(), home.clone());
        env.insert("CFFIXED_USER_HOME".into(), home);
        env.insert("TMPDIR".into(), tmpdir);
        env.insert("USER".into(), "mobile".into());
        env.insert("LOGNAME".into(), "mobile".into());
        env.insert("GIGACAGE_ENABLED".into(), "0".into());
        env.insert("JSC_useJIT".into(), "0".into());
        env
    }
}

/// Constructs a standalone [`BootstrapNamespace`] with all pure-Rust system services
/// registered and logs `[TUNE] lite_rust_services_ready=1`.
pub fn default_standalone_bootstrap(sandbox: SandboxPaths) -> BootstrapNamespace {
    let _ = sandbox.ensure_dirs();
    let ns = BootstrapNamespace::new();

    ns.register_service(Arc::new(CfprefsdService::new(sandbox.clone())));
    ns.register_service(Arc::new(SecuritydService::new(sandbox.clone())));
    ns.register_service(Arc::new(ContainerManagerService::new(sandbox.clone())));
    ns.register_service(Arc::new(LaunchServicesService::new(sandbox)));

    ns.register_service(Arc::new(RunningBoardService::new()));
    ns.register_service(Arc::new(BackBoardHidService::new()));
    ns.register_service(Arc::new(CARenderServerService::new()));
    ns.register_service(Arc::new(MobileGestaltService::new()));
    ns.register_service(Arc::new(NotificationCenterService::new()));
    ns.register_service(Arc::new(LogdService::new()));
    ns.register_service(Arc::new(TimedService::new()));

    // Wildcard prefix keep-alive stubs for FrontBoard, UIKit, and CoreServices.
    ns.register_service(Arc::new(KeepAliveStub::for_frontboard()));
    ns.register_service(Arc::new(KeepAliveStub::for_uikit()));
    ns.register_service(Arc::new(KeepAliveStub::for_coreservices()));

    eprintln!("{SERVICES_READY_MARKER}");
    ns
}

/// Internal zero-dependency JSON codec and atomic file persistence helpers.
pub(crate) mod storage {
    use std::collections::BTreeMap;
    use std::fs;
    use std::io::{self, Write};
    use std::path::Path;
    use std::sync::atomic::{AtomicU64, Ordering};

    static ATOMIC_SEQ: AtomicU64 = AtomicU64::new(1);

    /// Sanitizes a bundle ID or domain name so it is safe as a single path component.
    pub fn sanitize_component(raw: &str) -> String {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            return "default".to_string();
        }
        let mut out = String::with_capacity(trimmed.len());
        for ch in trimmed.chars() {
            if ch.is_ascii_alphanumeric() || ch == '.' || ch == '-' || ch == '_' {
                out.push(ch);
            } else {
                out.push('_');
            }
        }
        // Prevent directory traversal via ".." or leading/trailing dots.
        let cleaned = out.replace("..", "_");
        if cleaned.is_empty() || cleaned == "." {
            "default".to_string()
        } else {
            cleaned
        }
    }

    /// Writes `bytes` to a sibling temp file and atomically renames it into `path`.
    pub fn write_atomic(path: &Path, bytes: &[u8]) -> io::Result<()> {
        if let Some(parent) = path.parent() {
            fs::create_dir_all(parent)?;
        }
        let seq = ATOMIC_SEQ.fetch_add(1, Ordering::Relaxed);
        let pid = std::process::id();
        let file_name = path
            .file_name()
            .and_then(|n| n.to_str())
            .unwrap_or("data");
        let tmp_path = path.with_file_name(format!(".{file_name}.tmp.{pid}.{seq}"));

        {
            let mut file = fs::File::create(&tmp_path)?;
            file.write_all(bytes)?;
            file.sync_all()?;
        }

        match fs::rename(&tmp_path, path) {
            Ok(()) => Ok(()),
            Err(err) => {
                let _ = fs::remove_file(&tmp_path);
                Err(err)
            }
        }
    }

    /// Encodes arbitrary bytes as lowercase hexadecimal.
    pub fn hex_encode(bytes: &[u8]) -> String {
        const HEX: &[u8; 16] = b"0123456789abcdef";
        let mut out = String::with_capacity(bytes.len() * 2);
        for &b in bytes {
            out.push(HEX[(b >> 4) as usize] as char);
            out.push(HEX[(b & 0x0f) as usize] as char);
        }
        out
    }

    /// Decodes a hexadecimal string into raw bytes.
    pub fn hex_decode(s: &str) -> Result<Vec<u8>, String> {
        if s.len() % 2 != 0 {
            return Err("odd hex string length".into());
        }
        let bytes = s.as_bytes();
        let mut out = Vec::with_capacity(bytes.len() / 2);
        for pair in bytes.chunks_exact(2) {
            let hi = hex_nibble(pair[0])?;
            let lo = hex_nibble(pair[1])?;
            out.push((hi << 4) | lo);
        }
        Ok(out)
    }

    fn hex_nibble(b: u8) -> Result<u8, String> {
        match b {
            b'0'..=b'9' => Ok(b - b'0'),
            b'a'..=b'f' => Ok(b - b'a' + 10),
            b'A'..=b'F' => Ok(b - b'A' + 10),
            _ => Err(format!("invalid hex byte: 0x{b:02x}")),
        }
    }

    #[derive(Debug, Clone, PartialEq)]
    pub enum JsonValue {
        Null,
        Bool(bool),
        Int(i64),
        Float(f64),
        String(String),
        Array(Vec<JsonValue>),
        Object(BTreeMap<String, JsonValue>),
    }

    impl JsonValue {
        pub fn as_str(&self) -> Option<&str> {
            match self {
                JsonValue::String(s) => Some(s.as_str()),
                _ => None,
            }
        }

        pub fn as_object(&self) -> Option<&BTreeMap<String, JsonValue>> {
            match self {
                JsonValue::Object(m) => Some(m),
                _ => None,
            }
        }
    }

    pub fn to_json_pretty(value: &JsonValue) -> String {
        let mut out = String::new();
        write_json(value, 0, &mut out);
        out.push('\n');
        out
    }

    fn write_indent(depth: usize, out: &mut String) {
        for _ in 0..depth {
            out.push_str("  ");
        }
    }

    fn write_escaped_str(s: &str, out: &mut String) {
        out.push('"');
        for ch in s.chars() {
            match ch {
                '"' => out.push_str("\\\""),
                '\\' => out.push_str("\\\\"),
                '\n' => out.push_str("\\n"),
                '\r' => out.push_str("\\r"),
                '\t' => out.push_str("\\t"),
                '\x08' => out.push_str("\\b"),
                '\x0c' => out.push_str("\\f"),
                c if (c as u32) < 0x20 => {
                    out.push_str(&format!("\\u{:04x}", c as u32));
                }
                c => out.push(c),
            }
        }
        out.push('"');
    }

    fn write_json(value: &JsonValue, depth: usize, out: &mut String) {
        match value {
            JsonValue::Null => out.push_str("null"),
            JsonValue::Bool(b) => out.push_str(if *b { "true" } else { "false" }),
            JsonValue::Int(i) => out.push_str(&i.to_string()),
            JsonValue::Float(f) => {
                if f.is_finite() {
                    let s = f.to_string();
                    out.push_str(&s);
                    if !s.contains('.') && !s.contains('e') && !s.contains('E') {
                        out.push_str(".0");
                    }
                } else {
                    out.push_str("null");
                }
            }
            JsonValue::String(s) => write_escaped_str(s, out),
            JsonValue::Array(items) => {
                if items.is_empty() {
                    out.push_str("[]");
                    return;
                }
                out.push_str("[\n");
                for (i, item) in items.iter().enumerate() {
                    write_indent(depth + 1, out);
                    write_json(item, depth + 1, out);
                    if i + 1 < items.len() {
                        out.push(',');
                    }
                    out.push('\n');
                }
                write_indent(depth, out);
                out.push(']');
            }
            JsonValue::Object(map) => {
                if map.is_empty() {
                    out.push_str("{}");
                    return;
                }
                out.push_str("{\n");
                let len = map.len();
                for (i, (k, v)) in map.iter().enumerate() {
                    write_indent(depth + 1, out);
                    write_escaped_str(k, out);
                    out.push_str(": ");
                    write_json(v, depth + 1, out);
                    if i + 1 < len {
                        out.push(',');
                    }
                    out.push('\n');
                }
                write_indent(depth, out);
                out.push('}');
            }
        }
    }

    pub fn parse_json(input: &str) -> Result<JsonValue, String> {
        let mut p = Parser {
            bytes: input.as_bytes(),
            pos: 0,
        };
        let val = p.parse_value()?;
        p.skip_ws();
        if p.pos != p.bytes.len() {
            return Err(format!("trailing characters at byte {}", p.pos));
        }
        Ok(val)
    }

    struct Parser<'a> {
        bytes: &'a [u8],
        pos: usize,
    }

    impl<'a> Parser<'a> {
        fn peek(&self) -> Option<u8> {
            self.bytes.get(self.pos).copied()
        }

        fn next(&mut self) -> Option<u8> {
            let b = self.peek()?;
            self.pos += 1;
            Some(b)
        }

        fn skip_ws(&mut self) {
            while let Some(b) = self.peek() {
                if matches!(b, b' ' | b'\t' | b'\n' | b'\r') {
                    self.pos += 1;
                } else {
                    break;
                }
            }
        }

        fn parse_value(&mut self) -> Result<JsonValue, String> {
            self.skip_ws();
            match self.peek() {
                Some(b'n') => self.parse_literal(b"null", JsonValue::Null),
                Some(b't') => self.parse_literal(b"true", JsonValue::Bool(true)),
                Some(b'f') => self.parse_literal(b"false", JsonValue::Bool(false)),
                Some(b'"') => self.parse_string().map(JsonValue::String),
                Some(b'[') => self.parse_array(),
                Some(b'{') => self.parse_object(),
                Some(b'-' | b'0'..=b'9') => self.parse_number(),
                Some(other) => Err(format!(
                    "unexpected byte 0x{other:02x} at position {}",
                    self.pos
                )),
                None => Err("unexpected end of JSON input".into()),
            }
        }

        fn parse_literal(&mut self, expected: &[u8], val: JsonValue) -> Result<JsonValue, String> {
            if self.bytes[self.pos..].starts_with(expected) {
                self.pos += expected.len();
                Ok(val)
            } else {
                Err(format!("invalid literal at position {}", self.pos))
            }
        }

        fn parse_string(&mut self) -> Result<String, String> {
            if self.next() != Some(b'"') {
                return Err("expected '\"'".into());
            }
            let mut out = String::new();
            while let Some(b) = self.next() {
                match b {
                    b'"' => return Ok(out),
                    b'\\' => match self.next() {
                        Some(b'"') => out.push('"'),
                        Some(b'\\') => out.push('\\'),
                        Some(b'/') => out.push('/'),
                        Some(b'b') => out.push('\x08'),
                        Some(b'f') => out.push('\x0c'),
                        Some(b'n') => out.push('\n'),
                        Some(b'r') => out.push('\r'),
                        Some(b't') => out.push('\t'),
                        Some(b'u') => {
                            let hex = self
                                .bytes
                                .get(self.pos..self.pos + 4)
                                .ok_or_else(|| "truncated \\u escape".to_string())?;
                            self.pos += 4;
                            let s = std::str::from_utf8(hex).map_err(|_| "invalid \\u escape")?;
                            let code = u32::from_str_radix(s, 16)
                                .map_err(|_| "invalid hex in \\u escape")?;
                            let ch = char::from_u32(code).unwrap_or('\u{FFFD}');
                            out.push(ch);
                        }
                        _ => return Err("invalid escape sequence".into()),
                    },
                    _ => {
                        // Collect UTF-8 slice up to next quote or backslash.
                        let start = self.pos - 1;
                        while let Some(nb) = self.peek() {
                            if nb == b'"' || nb == b'\\' {
                                break;
                            }
                            self.pos += 1;
                        }
                        let chunk = std::str::from_utf8(&self.bytes[start..self.pos])
                            .map_err(|_| "invalid UTF-8 in JSON string")?;
                        out.push_str(chunk);
                    }
                }
            }
            Err("unterminated JSON string".into())
        }

        fn parse_number(&mut self) -> Result<JsonValue, String> {
            let start = self.pos;
            if self.peek() == Some(b'-') {
                self.pos += 1;
            }
            let mut is_float = false;
            while let Some(b) = self.peek() {
                match b {
                    b'0'..=b'9' => self.pos += 1,
                    b'.' | b'e' | b'E' | b'+' | b'-' => {
                        is_float = true;
                        self.pos += 1;
                    }
                    _ => break,
                }
            }
            let s = std::str::from_utf8(&self.bytes[start..self.pos])
                .map_err(|_| "invalid UTF-8 in number")?;
            if is_float {
                let f = s.parse::<f64>().map_err(|e| format!("invalid float: {e}"))?;
                Ok(JsonValue::Float(f))
            } else {
                let i = s.parse::<i64>().map_err(|e| format!("invalid int: {e}"))?;
                Ok(JsonValue::Int(i))
            }
        }

        fn parse_array(&mut self) -> Result<JsonValue, String> {
            self.pos += 1; // '['
            let mut items = Vec::new();
            self.skip_ws();
            if self.peek() == Some(b']') {
                self.pos += 1;
                return Ok(JsonValue::Array(items));
            }
            loop {
                items.push(self.parse_value()?);
                self.skip_ws();
                match self.next() {
                    Some(b',') => continue,
                    Some(b']') => return Ok(JsonValue::Array(items)),
                    _ => return Err("expected ',' or ']' in array".into()),
                }
            }
        }

        fn parse_object(&mut self) -> Result<JsonValue, String> {
            self.pos += 1; // '{'
            let mut map = BTreeMap::new();
            self.skip_ws();
            if self.peek() == Some(b'}') {
                self.pos += 1;
                return Ok(JsonValue::Object(map));
            }
            loop {
                self.skip_ws();
                let key = self.parse_string()?;
                self.skip_ws();
                if self.next() != Some(b':') {
                    return Err("expected ':' after object key".into());
                }
                let val = self.parse_value()?;
                map.insert(key, val);
                self.skip_ws();
                match self.next() {
                    Some(b',') => continue,
                    Some(b'}') => return Ok(JsonValue::Object(map)),
                    _ => return Err("expected ',' or '}' in object".into()),
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lite_ipc::{
        XpcMessage, BOOTSTRAP_UNKNOWN_SERVICE, MACH_PORT_NULL, XPC_ROUTINE_BOOTSTRAP_LOOKUP_207,
    };
    use std::time::{SystemTime, UNIX_EPOCH};

    pub(crate) fn temp_sandbox(tag: &str) -> SandboxPaths {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "harmonios_lite_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        SandboxPaths::new(base, "com.example.TestApp")
    }

    #[test]
    fn sandbox_paths_and_env_vars() {
        let sandbox = temp_sandbox("sandbox_env");
        sandbox.ensure_dirs().unwrap();

        assert!(sandbox.documents.is_dir());
        assert!(sandbox.preferences.is_dir());
        assert!(sandbox.keychain.is_dir());
        assert!(sandbox.caches.is_dir());
        assert!(sandbox.application_support.is_dir());
        assert!(sandbox.tmp.is_dir());

        let env = sandbox.env_vars();
        assert_eq!(env.get("HOME").unwrap(), &sandbox.root.to_string_lossy());
        assert_eq!(
            env.get("CFFIXED_USER_HOME").unwrap(),
            &sandbox.root.to_string_lossy()
        );
        assert_eq!(env.get("TMPDIR").unwrap(), &sandbox.tmp.to_string_lossy());
        assert_eq!(env.get("USER").map(String::as_str), Some("mobile"));
        assert_eq!(env.get("LOGNAME").map(String::as_str), Some("mobile"));
        assert_eq!(env.get("GIGACAGE_ENABLED").map(String::as_str), Some("0"));
        assert_eq!(env.get("JSC_useJIT").map(String::as_str), Some("0"));

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }

    #[test]
    fn default_standalone_bootstrap_wires_all_services_and_wildcard_prefixes() {
        let sandbox = temp_sandbox("bootstrap_wiring");
        let ns = default_standalone_bootstrap(sandbox.clone());

        // Exact & alias lookups
        for svc in [
            "com.apple.cfprefsd.daemon",
            "com.apple.cfprefsd.agent",
            "com.apple.securityd",
            "com.apple.SecurityServer",
            "com.apple.containermanagerd",
            "com.apple.lsd.mapdb",
            "com.apple.lsd.open",
            "com.apple.runningboard",
            "com.apple.backboard.hid.services",
            "com.apple.CARenderServer",
            "com.apple.mobilegestalt.xpc",
            "com.apple.system.notification_center",
            "com.apple.logd",
            "com.apple.timed",
        ] {
            let port = ns
                .lookup_or_create_port(svc)
                .unwrap_or_else(|| panic!("expected port for {svc}"));
            assert!(ns.has_port(port), "port for {svc} must be registered");
        }

        // Wildcard prefix lookups
        for wildcard_child in [
            "com.apple.lsd.custom_query",
            "com.apple.backboard.touch.delivery",
            "com.apple.frontboard.workspace",
            "com.apple.uikit.KeyboardArbiter",
            "com.apple.coreservices.quarantine",
        ] {
            let port = ns
                .lookup_or_create_port(wildcard_child)
                .unwrap_or_else(|| panic!("expected wildcard port for {wildcard_child}"));
            assert!(ns.has_port(port));
            let reply = ns.dispatch_xpc(port, &XpcMessage::new(1));
            assert_eq!(reply.get_bool("ok"), Some(true));
        }

        // Unregistered service returns non-hanging XPC fallback
        let lookup_req = XpcMessage::new(XPC_ROUTINE_BOOTSTRAP_LOOKUP_207)
            .with_reply_port(0x1111)
            .with_field("name", "com.apple.unknown.private.daemon");
        let fallback = ns.dispatch_xpc(ns.bootstrap_port(), &lookup_req);
        assert_eq!(fallback.get_bool("ok"), Some(false));
        assert_eq!(
            fallback.get_i64("error"),
            Some(i64::from(BOOTSTRAP_UNKNOWN_SERVICE))
        );
        assert_eq!(fallback.get_port("port"), Some(MACH_PORT_NULL));

        let _ = fs::remove_dir_all(sandbox.root.parent().unwrap().parent().unwrap());
    }
}

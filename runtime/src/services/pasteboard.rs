//! Native Rust standalone daemon for iOS pasteboard XPC services:
//! - `com.apple.pasteboard.pasted`
//! - `com.apple.UIKit.pasteboardd`
//!
//! Keeps an in-process shared `NativePasteboardStore` (strings, URLs, change count)
//! and answers Mach/XPC requests cleanly so 1-process standalone iOS apps never
//! hang waiting on a missing `pasted` daemon.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcArrayValueBuilder, XpcDecoder, XpcEncoder, XpcReplyBuilder, XPC_TYPE_STRING};
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub const PASTEBOARD_SERVICE_NAMES: [&str; 2] = [
    "com.apple.pasteboard.pasted",
    "com.apple.UIKit.pasteboardd",
];

#[derive(Debug, Default)]
struct PasteboardState {
    strings: Vec<String>,
    urls: Vec<String>,
    change_count: i64,
}

/// Thread-safe in-process pasteboard store shared across pasteboard Mach service
/// aliases (`com.apple.pasteboard.pasted`, `com.apple.UIKit.pasteboardd`).
#[derive(Debug, Default)]
pub struct NativePasteboardStore {
    state: Mutex<PasteboardState>,
}

impl NativePasteboardStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn set_string(&self, value: Option<String>) -> i64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.strings.clear();
        guard.urls.clear();
        if let Some(s) = value {
            if Self::looks_like_url(&s) {
                guard.urls.push(s.clone());
            }
            guard.strings.push(s);
        }
        guard.change_count += 1;
        guard.change_count
    }

    pub fn get_string(&self) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard
            .strings
            .first()
            .cloned()
            .or_else(|| guard.urls.first().cloned())
    }

    pub fn set_strings(&self, values: Vec<String>) -> i64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.strings = values;
        guard.urls = guard
            .strings
            .iter()
            .filter(|s| Self::looks_like_url(s))
            .cloned()
            .collect();
        guard.change_count += 1;
        guard.change_count
    }

    pub fn get_strings(&self) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.strings.is_empty() {
            guard.strings.clone()
        } else {
            guard.urls.clone()
        }
    }

    pub fn set_url(&self, value: Option<String>) -> i64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.urls.clear();
        guard.strings.clear();
        if let Some(u) = value {
            guard.strings.push(u.clone());
            guard.urls.push(u);
        }
        guard.change_count += 1;
        guard.change_count
    }

    pub fn get_url(&self) -> Option<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.urls.first().cloned().or_else(|| {
            guard
                .strings
                .iter()
                .find(|s| Self::looks_like_url(s))
                .cloned()
        })
    }

    pub fn set_urls(&self, values: Vec<String>) -> i64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.urls = values.clone();
        guard.strings = values;
        guard.change_count += 1;
        guard.change_count
    }

    pub fn get_urls(&self) -> Vec<String> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if !guard.urls.is_empty() {
            guard.urls.clone()
        } else {
            guard
                .strings
                .iter()
                .filter(|s| Self::looks_like_url(s))
                .cloned()
                .collect()
        }
    }

    pub fn has_strings(&self) -> bool {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !guard.strings.is_empty() || !guard.urls.is_empty()
    }

    pub fn has_urls(&self) -> bool {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        !guard.urls.is_empty() || guard.strings.iter().any(|s| Self::looks_like_url(s))
    }

    pub fn change_count(&self) -> i64 {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.change_count
    }

    pub fn clear(&self) -> i64 {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.strings.clear();
        guard.urls.clear();
        guard.change_count += 1;
        guard.change_count
    }

    fn looks_like_url(s: &str) -> bool {
        let trimmed = s.trim();
        trimmed.contains("://")
            || trimmed.starts_with("mailto:")
            || trimmed.starts_with("tel:")
    }
}

#[derive(Debug)]
pub struct PasteboardDaemonService {
    service_name: &'static str,
    port: AtomicU32,
    store: Arc<NativePasteboardStore>,
}

impl PasteboardDaemonService {
    pub fn with_store(service_name: &'static str, store: Arc<NativePasteboardStore>) -> Self {
        Self {
            service_name,
            port: AtomicU32::new(0),
            store,
        }
    }

    pub fn store(&self) -> &Arc<NativePasteboardStore> {
        &self.store
    }

    fn parse_string_array(val: crate::xpc::Value<'_>) -> Vec<String> {
        let mut out = Vec::new();
        let mut cursor = 0usize;
        let mut budget = 1024u32;
        for _ in 0..val.count.min(64) {
            let Some(elem) = XpcDecoder::parse_value(val.body, &mut cursor, 0, &mut budget) else {
                break;
            };
            if elem.kind == XPC_TYPE_STRING {
                if let Some(s) = XpcDecoder::string(elem) {
                    out.push(s.to_string());
                }
            }
        }
        out
    }

    fn dispatch_structured_op(
        &self,
        payload: &[u8],
        reply_port: u32,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let root = XpcDecoder::parse_root(payload)?;
        let op_val = XpcDecoder::dictionary_get(root, b"op")?;
        let op = XpcDecoder::string(op_val)?;
        let mut b = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        match op {
            "set_string" => {
                let s = XpcDecoder::dictionary_get(root, b"string")
                    .and_then(XpcDecoder::string)
                    .map(|s| s.to_string());
                let count = self.store.set_string(s);
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", count);
                b.finish()
            }
            "get_string" => {
                let _ = b.put_int64(b"status", 0);
                if let Some(s) = self.store.get_string() {
                    let _ = b.put_string(b"string", s.as_bytes());
                }
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "set_strings" => {
                let list = XpcDecoder::dictionary_get(root, b"strings")
                    .map(Self::parse_string_array)
                    .unwrap_or_default();
                let count = self.store.set_strings(list);
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", count);
                b.finish()
            }
            "get_strings" => {
                let _ = b.put_int64(b"status", 0);
                let mut arr_buf = [0u8; 2048];
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
                    for s in self.store.get_strings() {
                        if arr.push_string(s.as_bytes()).is_none() {
                            break;
                        }
                    }
                    let arr_len = arr.finish();
                    let _ = b.put_raw_value(b"strings", &arr_buf[..arr_len]);
                }
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "set_url" => {
                let u = XpcDecoder::dictionary_get(root, b"url")
                    .and_then(XpcDecoder::string)
                    .map(|s| s.to_string());
                let count = self.store.set_url(u);
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", count);
                b.finish()
            }
            "get_url" => {
                let _ = b.put_int64(b"status", 0);
                if let Some(u) = self.store.get_url() {
                    let _ = b.put_string(b"url", u.as_bytes());
                }
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "set_urls" => {
                let list = XpcDecoder::dictionary_get(root, b"urls")
                    .map(Self::parse_string_array)
                    .unwrap_or_default();
                let count = self.store.set_urls(list);
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", count);
                b.finish()
            }
            "get_urls" => {
                let _ = b.put_int64(b"status", 0);
                let mut arr_buf = [0u8; 2048];
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
                    for u in self.store.get_urls() {
                        if arr.push_string(u.as_bytes()).is_none() {
                            break;
                        }
                    }
                    let arr_len = arr.finish();
                    let _ = b.put_raw_value(b"urls", &arr_buf[..arr_len]);
                }
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "has_strings" => {
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_bool(b"has_strings", self.store.has_strings());
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "has_urls" => {
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_bool(b"has_urls", self.store.has_urls());
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "change_count" => {
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", self.store.change_count());
                b.finish()
            }
            "clear" => {
                let count = self.store.clear();
                let _ = b.put_int64(b"status", 0);
                let _ = b.put_int64(b"change_count", count);
                b.finish()
            }
            _ => None,
        }
    }
}

impl SystemService for PasteboardDaemonService {
    fn name(&self) -> &'static str {
        self.service_name
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self
            .port
            .compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire)
        {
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
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        let msg_id = u32::from_le_bytes(request[20..24].try_into().ok()?);
        if reply_port == 0 {
            return Some(MachServiceResult::Accepted);
        }
        let is_xpc = msg_id == 0x1000_0000
            || (msg_id & 0xffff_0000) == 0x4000_0000
            || msg_id == 0x7730_3074
            || msg_id == 0x7749_4e74
            || (request.len() >= 28 && request[24..28] == 0x4213_3742u32.to_le_bytes());
        if !is_xpc && reply_buf.len() >= 36 {
            let reply_id = msg_id.wrapping_add(100);
            reply_buf[0..4].copy_from_slice(&0x0000_1200u32.to_le_bytes());
            reply_buf[4..8].copy_from_slice(&36u32.to_le_bytes());
            reply_buf[8..12].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            reply_buf[16..20].copy_from_slice(&0u32.to_le_bytes());
            reply_buf[20..24].copy_from_slice(&reply_id.to_le_bytes());
            reply_buf[24..32].copy_from_slice(&[0u8; 8]);
            reply_buf[32..36].copy_from_slice(&(-303i32).to_le_bytes());
            return Some(MachServiceResult::Reply(36));
        }
        None
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        _connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        port != 0 && port == remote_dest
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        if reply_port == 0 {
            return None;
        }
        if let Some(len) = self.dispatch_structured_op(payload, reply_port, reply_buf) {
            return Some(len);
        }
        let len = if crate::darwin::xpc::is_standalone_bootstrap() {
            XpcEncoder::build_connection_invalid_reply(reply_buf, reply_port)
        } else {
            XpcEncoder::build_service_unavailable_reply(reply_buf, reply_port)
        };
        Some(len)
    }

    fn handle(&self, request: &XpcMessage) -> Option<XpcMessage> {
        let mut reply_buf = [0u8; 4096];
        let len = self.dispatch_structured_op(&request.raw, 0x103, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn pasteboard_store_shares_state_across_pasted_and_uikit_aliases() {
        let store = Arc::new(NativePasteboardStore::new());
        let pasted = PasteboardDaemonService::with_store("com.apple.pasteboard.pasted", store.clone());
        let uikit = PasteboardDaemonService::with_store("com.apple.UIKit.pasteboardd", store);

        let mut set_req = [0u8; 512];
        let mut b = XpcReplyBuilder::new_simple(&mut set_req, 0x103).unwrap();
        b.put_string(b"op", b"set_string").unwrap();
        b.put_string(b"string", b"https://harmonios.dev/docs").unwrap();
        let set_len = b.finish().unwrap();
        let set_reply = pasted
            .handle(&XpcMessage::from_slice(&set_req[24..set_len]))
            .expect("set_string reply");
        let set_root = XpcDecoder::parse_root(&set_reply.raw[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(set_root, b"change_count").unwrap()),
            Some(1)
        );

        let mut get_req = [0u8; 512];
        let mut gb = XpcReplyBuilder::new_simple(&mut get_req, 0x103).unwrap();
        gb.put_string(b"op", b"get_url").unwrap();
        let get_len = gb.finish().unwrap();
        let get_reply = uikit
            .handle(&XpcMessage::from_slice(&get_req[24..get_len]))
            .expect("get_url reply");
        let get_root = XpcDecoder::parse_root(&get_reply.raw[24..]).unwrap();
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(get_root, b"url").unwrap()),
            Some("https://harmonios.dev/docs")
        );
    }
}

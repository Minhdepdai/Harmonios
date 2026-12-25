//! Minimal structured in-process XPC responder for `com.apple.fontservicesd`
//! in HarmoniOS standalone mode.
//!
//! Exposes a lightweight in-process font registration table and standard iOS
//! system font families so `CoreText` / `GSFont` / `UIKit` font service queries
//! succeed cleanly instead of receiving `CONNECTION_INVALID`.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcArrayValueBuilder, XpcDecoder, XpcReplyBuilder};
use std::collections::BTreeSet;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

pub const FONTSERVICESD_SERVICE_NAME: &str = "com.apple.fontservicesd";

const SYSTEM_FONT_FAMILIES: [&str; 10] = [
    "SF Pro",
    "SF Pro Text",
    "SF Pro Display",
    "Helvetica Neue",
    "PingFang SC",
    "Menlo",
    "Courier New",
    "Times New Roman",
    "Arial",
    "Georgia",
];

/// Lightweight in-process `com.apple.fontservicesd` Mach/XPC service.
#[derive(Debug)]
pub struct FontServicesDaemonService {
    port: AtomicU32,
    registered_fonts: Arc<Mutex<BTreeSet<String>>>,
}

impl Default for FontServicesDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl FontServicesDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            registered_fonts: Arc::new(Mutex::new(BTreeSet::new())),
        }
    }

    pub fn registered_count(&self) -> usize {
        self.registered_fonts
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    fn dispatch_xpc(&self, payload: &[u8], reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        let Some(root) = XpcDecoder::parse_root(payload) else {
            rb.put_int64(b"status", 0)?;
            rb.put_bool(b"ok", true)?;
            return rb.finish();
        };

        let op = XpcDecoder::dictionary_get(root, b"op")
            .or_else(|| XpcDecoder::dictionary_get(root, b"command"))
            .and_then(XpcDecoder::string)
            .unwrap_or("");

        match op {
            "register_font" | "register_fonts" => {
                let font = XpcDecoder::dictionary_get(root, b"family")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"name"))
                    .or_else(|| XpcDecoder::dictionary_get(root, b"url"))
                    .or_else(|| XpcDecoder::dictionary_get(root, b"path"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or("");
                let mut guard = self
                    .registered_fonts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                if !font.is_empty() {
                    guard.insert(font.to_string());
                }
                let count = guard.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"registered", !font.is_empty())?;
                rb.put_int64(b"registered_count", count)?;
            }
            "unregister_font" => {
                let font = XpcDecoder::dictionary_get(root, b"family")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"name"))
                    .or_else(|| XpcDecoder::dictionary_get(root, b"url"))
                    .or_else(|| XpcDecoder::dictionary_get(root, b"path"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or("");
                let mut guard = self
                    .registered_fonts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let removed = guard.remove(font);
                let count = guard.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"unregistered", removed)?;
                rb.put_int64(b"registered_count", count)?;
            }
            "list_fonts" | "copy_fonts" | "available_fonts" => {
                let reg: Vec<String> = self
                    .registered_fonts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .iter()
                    .cloned()
                    .collect();
                let mut arr_buf = [0u8; 2048];
                let mut total = 0i64;
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
                    for f in SYSTEM_FONT_FAMILIES {
                        if arr.push_string(f.as_bytes()).is_some() {
                            total += 1;
                        }
                    }
                    for f in &reg {
                        if arr.push_string(f.as_bytes()).is_some() {
                            total += 1;
                        }
                    }
                    let len = arr.finish();
                    rb.put_int64(b"status", 0)?;
                    rb.put_int64(b"count", total)?;
                    let _ = rb.put_raw_value(b"fonts", &arr_buf[..len]);
                } else {
                    rb.put_int64(b"status", 0)?;
                    rb.put_int64(b"count", 0)?;
                }
            }
            "match_font" | "find_font" => {
                let query = XpcDecoder::dictionary_get(root, b"family")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"name"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or("SF Pro");
                let guard = self
                    .registered_fonts
                    .lock()
                    .unwrap_or_else(|e| e.into_inner());
                let matched = SYSTEM_FONT_FAMILIES
                    .iter()
                    .any(|f| f.eq_ignore_ascii_case(query))
                    || guard.iter().any(|f| f.eq_ignore_ascii_case(query));
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"matched", matched)?;
                rb.put_string(b"family", if matched { query.as_bytes() } else { b"SF Pro" })?;
            }
            "status" => {
                rb.put_int64(b"status", 0)?;
                rb.put_int64(b"system_font_count", SYSTEM_FONT_FAMILIES.len() as i64)?;
                rb.put_int64(b"registered_count", self.registered_count() as i64)?;
            }
            _ => {
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"ok", true)?;
            }
        }
        rb.finish()
    }
}

impl SystemService for FontServicesDaemonService {
    fn name(&self) -> &'static str {
        FONTSERVICESD_SERVICE_NAME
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
        self.dispatch_xpc(payload, reply_port, reply_buf)
    }

    fn handle(&self, request: &XpcMessage) -> Option<XpcMessage> {
        let mut reply_buf = [0u8; 4096];
        let len = self.dispatch_xpc(&request.raw, 0x103, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(
        svc: &FontServicesDaemonService,
        build: impl FnOnce(&mut XpcReplyBuilder<'_>),
    ) -> Vec<u8> {
        let mut req_buf = [0u8; 512];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let len = rb.finish().unwrap();
        svc.handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("fontservicesd reply")
            .raw
    }

    #[test]
    fn registers_lists_and_matches_fonts() {
        let svc = FontServicesDaemonService::new();
        let reg = send(&svc, |b| {
            b.put_string(b"op", b"register_font").unwrap();
            b.put_string(b"family", b"CustomAppFont").unwrap();
        });
        let root = XpcDecoder::parse_root(&reg[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"registered").unwrap()),
            Some(true)
        );
        assert_eq!(svc.registered_count(), 1);

        let m = send(&svc, |b| {
            b.put_string(b"op", b"match_font").unwrap();
            b.put_string(b"family", b"CustomAppFont").unwrap();
        });
        let mroot = XpcDecoder::parse_root(&m[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(mroot, b"matched").unwrap()),
            Some(true)
        );

        let list = send(&svc, |b| {
            b.put_string(b"op", b"list_fonts").unwrap();
        });
        let lroot = XpcDecoder::parse_root(&list[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(lroot, b"count").unwrap()),
            Some((SYSTEM_FONT_FAMILIES.len() + 1) as i64)
        );
    }
}

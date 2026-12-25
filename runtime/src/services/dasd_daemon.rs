//! Minimal structured in-process XPC responder for
//! `com.apple.duetactivityscheduler` (`dasd`) in HarmoniOS standalone mode.
//!
//! Tracks submitted `_DASActivity` entries in-process and answers scoring /
//! scheduling queries cleanly so `BackgroundTasks` and system frameworks never
//! receive `CONNECTION_INVALID`.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcArrayValueBuilder, XpcDecoder, XpcReplyBuilder};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const DASD_SERVICE_NAME: &str = "com.apple.duetactivityscheduler";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ScheduledActivity {
    pub activity_id: u64,
    pub name: String,
    pub priority: i64,
}

/// Lightweight in-process `com.apple.duetactivityscheduler` Mach/XPC service.
#[derive(Debug)]
pub struct DasdDaemonService {
    port: AtomicU32,
    next_id: AtomicU64,
    activities: Arc<Mutex<HashMap<String, ScheduledActivity>>>,
}

impl Default for DasdDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl DasdDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            next_id: AtomicU64::new(0),
            activities: Arc::new(Mutex::new(HashMap::new())),
        }
    }

    pub fn active_count(&self) -> usize {
        self.activities
            .lock()
            .unwrap_or_else(|e| e.into_inner())
            .len()
    }

    fn dispatch_xpc(&self, payload: &[u8], reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        let Some(root) = XpcDecoder::parse_root(payload) else {
            rb.put_int64(b"status", 0)?;
            rb.put_bool(b"should_run", true)?;
            return rb.finish();
        };

        let op = XpcDecoder::dictionary_get(root, b"op")
            .or_else(|| XpcDecoder::dictionary_get(root, b"command"))
            .and_then(XpcDecoder::string)
            .unwrap_or("");
        let name = XpcDecoder::dictionary_get(root, b"name")
            .or_else(|| XpcDecoder::dictionary_get(root, b"activity"))
            .and_then(XpcDecoder::string)
            .unwrap_or("default.activity")
            .to_string();

        match op {
            "submit" | "submit_activity" | "schedule" => {
                let priority = XpcDecoder::dictionary_get(root, b"priority")
                    .and_then(XpcDecoder::int64)
                    .unwrap_or(50);
                let activity_id = self.next_id.fetch_add(1, Ordering::Relaxed) + 1;
                let mut guard = self.activities.lock().unwrap_or_else(|e| e.into_inner());
                guard.insert(
                    name.clone(),
                    ScheduledActivity {
                        activity_id,
                        name: name.clone(),
                        priority,
                    },
                );
                let count = guard.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"activity_id", activity_id)?;
                rb.put_bool(b"submitted", true)?;
                rb.put_bool(b"should_run", true)?;
                rb.put_double(b"score", 1.0)?;
                rb.put_int64(b"active_count", count)?;
            }
            "cancel" | "cancel_activity" => {
                let mut guard = self.activities.lock().unwrap_or_else(|e| e.into_inner());
                let removed = guard.remove(&name).is_some();
                let count = guard.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"cancelled", removed)?;
                rb.put_int64(b"active_count", count)?;
            }
            "complete" | "activity_completed" => {
                let mut guard = self.activities.lock().unwrap_or_else(|e| e.into_inner());
                let removed = guard.remove(&name).is_some();
                let count = guard.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"completed", removed)?;
                rb.put_int64(b"active_count", count)?;
            }
            "scores" | "should_run" | "evaluate" => {
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"should_run", true)?;
                rb.put_double(b"score", 1.0)?;
                rb.put_bool(b"delayed", false)?;
            }
            "list" | "status" => {
                let mut names: Vec<String> = self
                    .activities
                    .lock()
                    .unwrap_or_else(|e| e.into_inner())
                    .keys()
                    .cloned()
                    .collect();
                names.sort();
                rb.put_int64(b"status", 0)?;
                rb.put_int64(b"active_count", names.len() as i64)?;
                let mut arr_buf = [0u8; 1024];
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
                    for n in &names {
                        if arr.push_string(n.as_bytes()).is_none() {
                            break;
                        }
                    }
                    let len = arr.finish();
                    let _ = rb.put_raw_value(b"activities", &arr_buf[..len]);
                }
            }
            _ => {
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"should_run", true)?;
                rb.put_bool(b"ok", true)?;
            }
        }
        rb.finish()
    }
}

impl SystemService for DasdDaemonService {
    fn name(&self) -> &'static str {
        DASD_SERVICE_NAME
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
        let mut reply_buf = [0u8; 2048];
        let len = self.dispatch_xpc(&request.raw, 0x103, &mut reply_buf)?;
        Some(XpcMessage::from_slice(&reply_buf[..len]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn send(svc: &DasdDaemonService, build: impl FnOnce(&mut XpcReplyBuilder<'_>)) -> Vec<u8> {
        let mut req_buf = [0u8; 512];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let len = rb.finish().unwrap();
        svc.handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("dasd reply")
            .raw
    }

    #[test]
    fn submits_lists_and_cancels_activities() {
        let svc = DasdDaemonService::new();
        let sub = send(&svc, |b| {
            b.put_string(b"op", b"submit").unwrap();
            b.put_string(b"name", b"com.example.sync").unwrap();
        });
        let root = XpcDecoder::parse_root(&sub[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(root, b"should_run").unwrap()),
            Some(true)
        );
        assert_eq!(svc.active_count(), 1);

        let cancel = send(&svc, |b| {
            b.put_string(b"op", b"cancel").unwrap();
            b.put_string(b"name", b"com.example.sync").unwrap();
        });
        let croot = XpcDecoder::parse_root(&cancel[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(croot, b"cancelled").unwrap()),
            Some(true)
        );
        assert_eq!(svc.active_count(), 0);
    }
}

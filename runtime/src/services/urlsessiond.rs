//! Minimal structured in-process XPC responder for `com.apple.nsurlsessiond`
//! in HarmoniOS standalone mode.
//!
//! Tracks background `NSURLSession` registrations and task metadata in-process
//! so `CFNetwork` / `NSURLSession` background-session handshakes succeed cleanly
//! instead of receiving `CONNECTION_INVALID`.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcDecoder, XpcReplyBuilder};
use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const URLSESSIOND_SERVICE_NAME: &str = "com.apple.nsurlsessiond";

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BackgroundTaskRecord {
    pub task_id: u64,
    pub session_id: String,
    pub url: String,
    pub state: &'static str,
}

#[derive(Debug, Default)]
struct UrlSessionState {
    sessions: HashSet<String>,
    tasks: HashMap<u64, BackgroundTaskRecord>,
}

/// Lightweight in-process `com.apple.nsurlsessiond` Mach/XPC service.
#[derive(Debug)]
pub struct UrlSessionDaemonService {
    port: AtomicU32,
    next_task_id: AtomicU64,
    state: Arc<Mutex<UrlSessionState>>,
}

impl Default for UrlSessionDaemonService {
    fn default() -> Self {
        Self::new()
    }
}

impl UrlSessionDaemonService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            next_task_id: AtomicU64::new(0),
            state: Arc::new(Mutex::new(UrlSessionState::default())),
        }
    }

    pub fn counts(&self) -> (usize, usize) {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (guard.sessions.len(), guard.tasks.len())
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
        let session_id = XpcDecoder::dictionary_get(root, b"session_id")
            .or_else(|| XpcDecoder::dictionary_get(root, b"identifier"))
            .and_then(XpcDecoder::string)
            .unwrap_or("default")
            .to_string();

        match op {
            "create_session" | "register_session" => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.insert(session_id.clone());
                let active_sessions = guard.sessions.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_string(b"session_id", session_id.as_bytes())?;
                rb.put_int64(b"active_sessions", active_sessions)?;
            }
            "invalidate_session" | "finish_session" => {
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let removed = guard.sessions.remove(&session_id);
                guard.tasks.retain(|_, t| t.session_id != session_id);
                let active_sessions = guard.sessions.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"invalidated", removed)?;
                rb.put_int64(b"active_sessions", active_sessions)?;
            }
            "create_task" | "resume_task" | "schedule_task" => {
                let url = XpcDecoder::dictionary_get(root, b"url")
                    .and_then(XpcDecoder::string)
                    .unwrap_or("")
                    .to_string();
                let task_id = self.next_task_id.fetch_add(1, Ordering::Relaxed) + 1;
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                guard.sessions.insert(session_id.clone());
                guard.tasks.insert(
                    task_id,
                    BackgroundTaskRecord {
                        task_id,
                        session_id: session_id.clone(),
                        url,
                        state: "running",
                    },
                );
                let active_tasks = guard.tasks.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"task_id", task_id)?;
                rb.put_string(b"state", b"running")?;
                rb.put_int64(b"active_tasks", active_tasks)?;
            }
            "cancel_task" | "suspend_task" => {
                let task_id = XpcDecoder::dictionary_get(root, b"task_id")
                    .and_then(XpcDecoder::integer)
                    .unwrap_or(0);
                let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
                let state_str = if op == "cancel_task" {
                    guard.tasks.remove(&task_id);
                    "cancelled"
                } else {
                    if let Some(t) = guard.tasks.get_mut(&task_id) {
                        t.state = "suspended";
                    }
                    "suspended"
                };
                let active_tasks = guard.tasks.len() as i64;
                drop(guard);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"task_id", task_id)?;
                rb.put_string(b"state", state_str.as_bytes())?;
                rb.put_int64(b"active_tasks", active_tasks)?;
            }
            "list_tasks" | "get_tasks" | "status" => {
                let (sessions, tasks) = self.counts();
                rb.put_int64(b"status", 0)?;
                rb.put_int64(b"active_sessions", sessions as i64)?;
                rb.put_int64(b"active_tasks", tasks as i64)?;
            }
            _ => {
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"ok", true)?;
            }
        }
        rb.finish()
    }
}

impl SystemService for UrlSessionDaemonService {
    fn name(&self) -> &'static str {
        URLSESSIOND_SERVICE_NAME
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

    fn send(svc: &UrlSessionDaemonService, build: impl FnOnce(&mut XpcReplyBuilder<'_>)) -> Vec<u8> {
        let mut req_buf = [0u8; 512];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let len = rb.finish().unwrap();
        svc.handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("urlsessiond reply")
            .raw
    }

    #[test]
    fn tracks_background_sessions_and_tasks() {
        let svc = UrlSessionDaemonService::new();
        let create = send(&svc, |b| {
            b.put_string(b"op", b"create_task").unwrap();
            b.put_string(b"session_id", b"bg.dl").unwrap();
            b.put_string(b"url", b"https://example.com/file.bin").unwrap();
        });
        let root = XpcDecoder::parse_root(&create[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(0)
        );
        let tid = XpcDecoder::uint64(XpcDecoder::dictionary_get(root, b"task_id").unwrap()).unwrap();
        assert_eq!(svc.counts(), (1, 1));

        let cancel = send(&svc, |b| {
            b.put_string(b"op", b"cancel_task").unwrap();
            b.put_uint64(b"task_id", tid).unwrap();
        });
        let croot = XpcDecoder::parse_root(&cancel[24..]).unwrap();
        assert_eq!(
            XpcDecoder::string(XpcDecoder::dictionary_get(croot, b"state").unwrap()),
            Some("cancelled")
        );
        assert_eq!(svc.counts(), (1, 0));
    }
}

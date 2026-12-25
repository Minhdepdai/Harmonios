//! Lightweight in-process `com.apple.FileCoordination` XPC service for
//! HarmoniOS standalone mode.
//!
//! Maintains an in-process presenter and access-claim table so
//! `NSFileCoordinator` / `UIDocument` file access requests are immediately
//! tracked and granted without stalling on a missing `filecoordinationd`.

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::{XpcArrayValueBuilder, XpcDecoder, XpcReplyBuilder};
use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};

pub const FILE_COORDINATION_SERVICE_NAME: &str = "com.apple.FileCoordination";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum FileClaimKind {
    Read,
    Write,
    ReadWrite,
    Move,
}

impl FileClaimKind {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::Read => "read",
            Self::Write => "write",
            Self::ReadWrite => "read_write",
            Self::Move => "move",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePresenterRecord {
    pub presenter_id: String,
    pub url: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileClaimRecord {
    pub claim_id: u64,
    pub kind: FileClaimKind,
    pub url: String,
    pub purpose_id: String,
}

#[derive(Debug, Default)]
struct CoordinationState {
    presenters: HashMap<String, FilePresenterRecord>,
    claims: HashMap<u64, FileClaimRecord>,
}

/// Thread-safe in-process file presenter & claim registry.
#[derive(Debug, Default)]
pub struct FileCoordinationTable {
    next_claim_id: AtomicU64,
    state: Mutex<CoordinationState>,
}

impl FileCoordinationTable {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn add_presenter(&self, presenter_id: String, url: String) -> usize {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.presenters.insert(
            presenter_id.clone(),
            FilePresenterRecord { presenter_id, url },
        );
        guard.presenters.len()
    }

    pub fn remove_presenter(&self, presenter_id: &str) -> (bool, usize) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let removed = guard.presenters.remove(presenter_id).is_some();
        (removed, guard.presenters.len())
    }

    pub fn list_presenters(&self) -> Vec<FilePresenterRecord> {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let mut out: Vec<_> = guard.presenters.values().cloned().collect();
        out.sort_by(|a, b| a.presenter_id.cmp(&b.presenter_id));
        out
    }

    pub fn acquire_claim(
        &self,
        kind: FileClaimKind,
        url: String,
        purpose_id: String,
    ) -> FileClaimRecord {
        let claim_id = self.next_claim_id.fetch_add(1, Ordering::Relaxed) + 1;
        let record = FileClaimRecord {
            claim_id,
            kind,
            url,
            purpose_id,
        };
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        guard.claims.insert(claim_id, record.clone());
        record
    }

    pub fn move_url(&self, old_url: &str, new_url: &str, purpose_id: String) -> FileClaimRecord {
        let claim_id = self.next_claim_id.fetch_add(1, Ordering::Relaxed) + 1;
        let record = FileClaimRecord {
            claim_id,
            kind: FileClaimKind::Move,
            url: new_url.to_string(),
            purpose_id,
        };
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        for presenter in guard.presenters.values_mut() {
            if presenter.url == old_url {
                presenter.url = new_url.to_string();
            }
        }
        guard.claims.insert(claim_id, record.clone());
        record
    }

    pub fn release_claim(&self, claim_id: u64) -> (bool, usize) {
        let mut guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let released = guard.claims.remove(&claim_id).is_some();
        (released, guard.claims.len())
    }

    pub fn counts(&self) -> (usize, usize) {
        let guard = self.state.lock().unwrap_or_else(|e| e.into_inner());
        (guard.presenters.len(), guard.claims.len())
    }
}

/// Lightweight in-process `com.apple.FileCoordination` Mach/XPC service.
#[derive(Debug)]
pub struct FileCoordinationService {
    port: AtomicU32,
    table: Arc<FileCoordinationTable>,
}

impl Default for FileCoordinationService {
    fn default() -> Self {
        Self::new()
    }
}

impl FileCoordinationService {
    pub fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            table: Arc::new(FileCoordinationTable::new()),
        }
    }

    pub fn table(&self) -> &Arc<FileCoordinationTable> {
        &self.table
    }

    fn dispatch_xpc(&self, payload: &[u8], reply_port: u32, reply_buf: &mut [u8]) -> Option<usize> {
        let mut rb = XpcReplyBuilder::new_simple(reply_buf, reply_port)?;
        let Some(root) = XpcDecoder::parse_root(payload) else {
            rb.put_int64(b"status", 0)?;
            rb.put_bool(b"granted", true)?;
            return rb.finish();
        };

        let op = XpcDecoder::dictionary_get(root, b"op")
            .or_else(|| XpcDecoder::dictionary_get(root, b"action"))
            .or_else(|| XpcDecoder::dictionary_get(root, b"command"))
            .and_then(XpcDecoder::string)
            .unwrap_or("");

        let url = XpcDecoder::dictionary_get(root, b"url")
            .or_else(|| XpcDecoder::dictionary_get(root, b"path"))
            .and_then(XpcDecoder::string)
            .unwrap_or("");
        let purpose_id = XpcDecoder::dictionary_get(root, b"purpose_id")
            .and_then(XpcDecoder::string)
            .unwrap_or("")
            .to_string();

        match op {
            "add_presenter" | "register_presenter" => {
                let presenter_id = XpcDecoder::dictionary_get(root, b"presenter_id")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"id"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or("default-presenter")
                    .to_string();
                let count = self.table.add_presenter(presenter_id.clone(), url.to_string());
                rb.put_int64(b"status", 0)?;
                rb.put_string(b"presenter_id", presenter_id.as_bytes())?;
                rb.put_int64(b"presenter_count", count as i64)?;
            }
            "remove_presenter" | "unregister_presenter" => {
                let presenter_id = XpcDecoder::dictionary_get(root, b"presenter_id")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"id"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or("");
                let (removed, count) = self.table.remove_presenter(presenter_id);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"removed", removed)?;
                rb.put_int64(b"presenter_count", count as i64)?;
            }
            "list_presenters" | "get_presenters" => {
                let list = self.table.list_presenters();
                rb.put_int64(b"status", 0)?;
                rb.put_int64(b"presenter_count", list.len() as i64)?;
                let mut arr_buf = [0u8; 2048];
                if let Some(mut arr) = XpcArrayValueBuilder::new(&mut arr_buf) {
                    for p in &list {
                        if arr.push_string(p.presenter_id.as_bytes()).is_none() {
                            break;
                        }
                    }
                    let len = arr.finish();
                    let _ = rb.put_raw_value(b"presenters", &arr_buf[..len]);
                }
            }
            "acquire_read" | "coordinate_read" | "claim_read" | "read" => {
                let rec = self
                    .table
                    .acquire_claim(FileClaimKind::Read, url.to_string(), purpose_id);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"claim_id", rec.claim_id)?;
                rb.put_bool(b"granted", true)?;
                rb.put_string(b"kind", rec.kind.as_str().as_bytes())?;
                rb.put_string(b"url", rec.url.as_bytes())?;
            }
            "acquire_write" | "coordinate_write" | "claim_write" | "write" => {
                let rec = self
                    .table
                    .acquire_claim(FileClaimKind::Write, url.to_string(), purpose_id);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"claim_id", rec.claim_id)?;
                rb.put_bool(b"granted", true)?;
                rb.put_string(b"kind", rec.kind.as_str().as_bytes())?;
                rb.put_string(b"url", rec.url.as_bytes())?;
            }
            "acquire_read_write" | "coordinate_read_write" => {
                let rec =
                    self.table
                        .acquire_claim(FileClaimKind::ReadWrite, url.to_string(), purpose_id);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"claim_id", rec.claim_id)?;
                rb.put_bool(b"granted", true)?;
                rb.put_string(b"kind", rec.kind.as_str().as_bytes())?;
                rb.put_string(b"url", rec.url.as_bytes())?;
            }
            "acquire_move" | "coordinate_move" | "move" => {
                let new_url = XpcDecoder::dictionary_get(root, b"new_url")
                    .or_else(|| XpcDecoder::dictionary_get(root, b"destination"))
                    .and_then(XpcDecoder::string)
                    .unwrap_or(url);
                let rec = self.table.move_url(url, new_url, purpose_id);
                rb.put_int64(b"status", 0)?;
                rb.put_uint64(b"claim_id", rec.claim_id)?;
                rb.put_bool(b"granted", true)?;
                rb.put_string(b"kind", rec.kind.as_str().as_bytes())?;
                rb.put_string(b"url", rec.url.as_bytes())?;
            }
            "release_claim" | "relinquish" | "end_claim" | "cancel_claim" => {
                let claim_id = XpcDecoder::dictionary_get(root, b"claim_id")
                    .and_then(XpcDecoder::integer)
                    .unwrap_or(0);
                let (released, active) = self.table.release_claim(claim_id);
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"released", released)?;
                rb.put_int64(b"active_claims", active as i64)?;
            }
            "status" | "active_claims" => {
                let (presenters, claims) = self.table.counts();
                rb.put_int64(b"status", 0)?;
                rb.put_int64(b"presenter_count", presenters as i64)?;
                rb.put_int64(b"active_claims", claims as i64)?;
            }
            _ => {
                // Immediately grant any unrecognized Apple NSFileCoordinator
                // message so UIDocument / NSFileCoordinator never deadlocks.
                rb.put_int64(b"status", 0)?;
                rb.put_bool(b"granted", true)?;
                if let Some(cid) = XpcDecoder::dictionary_get(root, b"claim_id")
                    .and_then(XpcDecoder::integer)
                {
                    rb.put_uint64(b"claim_id", cid)?;
                }
            }
        }

        rb.finish()
    }
}

impl SystemService for FileCoordinationService {
    fn name(&self) -> &'static str {
        FILE_COORDINATION_SERVICE_NAME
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

    fn send(svc: &FileCoordinationService, build: impl FnOnce(&mut XpcReplyBuilder<'_>)) -> Vec<u8> {
        let mut req_buf = [0u8; 1024];
        let mut rb = XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
        build(&mut rb);
        let len = rb.finish().unwrap();
        svc.handle(&XpcMessage::from_slice(&req_buf[24..len]))
            .expect("file coordination reply")
            .raw
    }

    #[test]
    fn presenter_and_claim_lifecycle_grants_immediately() {
        let svc = FileCoordinationService::new();

        let add = send(&svc, |b| {
            b.put_string(b"op", b"add_presenter").unwrap();
            b.put_string(b"presenter_id", b"doc-1").unwrap();
            b.put_string(b"url", b"file:///var/mobile/Documents/a.txt")
                .unwrap();
        });
        let add_root = XpcDecoder::parse_root(&add[24..]).unwrap();
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(add_root, b"presenter_count").unwrap()),
            Some(1)
        );

        let claim = send(&svc, |b| {
            b.put_string(b"op", b"acquire_write").unwrap();
            b.put_string(b"url", b"file:///var/mobile/Documents/a.txt")
                .unwrap();
        });
        let claim_root = XpcDecoder::parse_root(&claim[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(claim_root, b"granted").unwrap()),
            Some(true)
        );
        let claim_id =
            XpcDecoder::uint64(XpcDecoder::dictionary_get(claim_root, b"claim_id").unwrap())
                .unwrap();
        assert_eq!(svc.table().counts(), (1, 1));

        let mv = send(&svc, |b| {
            b.put_string(b"op", b"acquire_move").unwrap();
            b.put_string(b"url", b"file:///var/mobile/Documents/a.txt")
                .unwrap();
            b.put_string(b"new_url", b"file:///var/mobile/Documents/b.txt")
                .unwrap();
        });
        let mv_root = XpcDecoder::parse_root(&mv[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(mv_root, b"granted").unwrap()),
            Some(true)
        );
        let presenters = svc.table().list_presenters();
        assert_eq!(presenters[0].url, "file:///var/mobile/Documents/b.txt");

        let rel = send(&svc, |b| {
            b.put_string(b"op", b"release_claim").unwrap();
            b.put_uint64(b"claim_id", claim_id).unwrap();
        });
        let rel_root = XpcDecoder::parse_root(&rel[24..]).unwrap();
        assert_eq!(
            XpcDecoder::bool_val(XpcDecoder::dictionary_get(rel_root, b"released").unwrap()),
            Some(true)
        );
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(rel_root, b"active_claims").unwrap()),
            Some(1)
        );
    }
}

use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use std::sync::atomic::Ordering;

/// Minimal `com.apple.logd` stub. SpringBoard's very early
/// `_SBLogTelemetrySignposts` dispatch_once runs the os_log prefs/mode
/// refresh, which needs a logd endpoint to exist; without one the once block
/// spins in a mach receive and `_SBSystemAppMain` never reaches
/// `_UIApplicationMain`. Accepting the connection and answering queries lets
/// the refresh fall back to default (persistent) logging and release the once.
#[derive(Debug, Default)]
pub struct LogdService;

impl SystemService for LogdService {
    fn name(&self) -> &'static str {
        "com.apple.logd"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = process.logd_port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match process.logd_port.compare_exchange(
            0,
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

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        process: &Process,
        _connections: &[u32],
    ) -> bool {
        process.logd_port.load(Ordering::Acquire) == remote_dest
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        if process.logd_port.load(Ordering::Acquire) != remote_dest || request.len() < 24 {
            return None;
        }
        let id = u32::from_le_bytes(request[20..24].try_into().ok()?);
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        crate::darwin::xpc::console_line(
            process,
            format_args!(
                "[HarmoniosProbe] logd mach request id=0x{:x} reply_port=0x{:x} len={}",
                id, reply_port, request.len()
            ),
        );
        if reply_port == 0 {
            return Some(MachServiceResult::Accepted);
        }
        if reply_buf.len() < 36 {
            return None;
        }
        // Minimal MIG success (NDR + KERN_SUCCESS), reply id = request id + 100,
        // matching the notification_center pattern: enough for the synchronous
        // os_log/logd handshake to stop retrying.
        reply_buf.fill(0);
        reply_buf[0..4].copy_from_slice(&0x1200u32.to_le_bytes());
        reply_buf[4..8].copy_from_slice(&36u32.to_le_bytes());
        reply_buf[8..12].copy_from_slice(&reply_port.to_le_bytes());
        reply_buf[20..24].copy_from_slice(&(id.wrapping_add(100)).to_le_bytes());
        Some(MachServiceResult::Reply(36))
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8; 1024],
    ) -> Option<usize> {
        if process.logd_port.load(Ordering::Acquire) != remote_dest {
            return None;
        }
        // Dump each logd request so the metadata/prefs operations can be told
        // apart and answered individually (the empty-dict reply completes the
        // prefs refresh but crashes __os_trace_metadata_init, which needs a
        // real metadata object or a graceful no-metadata fallback).
        crate::darwin::xpc::console_line(
            process,
            format_args!(
                "[HarmoniosProbe] logd xpc request reply_port=0x{:x} len={} hex:{:02x?}",
                reply_port,
                payload.len(),
                &payload[..payload.len().min(120)]
            ),
        );
        // Answer every logd XPC query with an empty dictionary so the
        // connection handshake completes and the prefs refresh proceeds.
        Some(crate::xpc::XpcEncoder::build_empty_dictionary_reply(
            reply_buf,
            reply_port,
        ))
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

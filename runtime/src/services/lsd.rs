use super::system_service::{MachServiceResult, SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::XpcEncoder;
use std::sync::atomic::{AtomicU32, Ordering};

/// Pure-Rust LaunchServices stub for `com.apple.lsd.mapdb`, `com.apple.lsd.open`,
/// and `com.apple.lsd.*` prefix lookups.
///
/// Accepts one-way Mach messages and answers synchronous XPC requests without
/// hanging, preventing LaunchServices callers from blocking on `SimXpcWait`.
#[derive(Debug, Default)]
pub struct LaunchServicesStub {
    port: AtomicU32,
}

impl LaunchServicesStub {
    pub fn new() -> Self {
        Self::default()
    }
}

impl SystemService for LaunchServicesStub {
    fn name(&self) -> &'static str {
        "com.apple.lsd.mapdb"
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
        _reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        if reply_port == 0 {
            Some(MachServiceResult::Accepted)
        } else {
            None
        }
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
        _payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        Some(XpcEncoder::build_service_unavailable_reply(
            reply_buf, reply_port,
        ))
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

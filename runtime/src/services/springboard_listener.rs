use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::darwin::xpc;

/// A BoardServices listener that SpringBoard checked in with launchd itself
/// (see SPRINGBOARD_LISTENERS). The service is hosted by the guest, so the
/// bootstrap lookup must resolve to the checked-in listener port — otherwise
/// `BSServiceConnectionEndpoint` gets a nil xpcEndpoint and its assertion
/// fires, crashing startup.
#[derive(Debug)]
pub struct SpringBoardListenerService {
    name: &'static [u8],
    index: usize,
}

impl SpringBoardListenerService {
    pub const fn new(name: &'static [u8], index: usize) -> Self {
        Self { name, index }
    }
}

impl SystemService for SpringBoardListenerService {
    fn name(&self) -> &'static str {
        std::str::from_utf8(self.name).unwrap_or("com.apple.springboard.listener")
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        // A lookup resolves the listener even when the guest has not checked in
        // yet: materialise a live listener port so BoardServices can build the
        // xpcEndpoint instead of asserting on nil. The port is stored in the
        // same slot the check-in path uses, so both views stay consistent.
        if let Some(port) = xpc::springboard_listener_port(process, self.index) {
            return Some(port);
        }
        let port = process.ports.construct(0x10).ok()?;
        xpc::set_springboard_listener_port(process, self.index, port);
        Some(port)
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

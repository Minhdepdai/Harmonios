use std::sync::atomic::{AtomicU64, Ordering};

use super::system_service::{SystemService, XpcMessage};
use crate::darwin::Process;
use crate::xpc::XpcReplyBuilder;

/// Native in-process replacement for iOS `logd` (`com.apple.logd`,
/// `com.apple.logd.events`, `com.apple.logd.admin`, `com.apple.logd.watchdog`).
///
/// Consumes high-frequency `os_log` / `os_activity` XPC traffic in-process
/// without spawning a dedicated virtual process, eliminating one full dyld
/// shared-cache view, thousands of VMAs, and cross-process Mach/XPC round-trips.
#[derive(Debug, Default)]
pub struct NativeLogdEngine {
    messages_received: AtomicU64,
    sync_replies: AtomicU64,
}

impl NativeLogdEngine {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn messages_received(&self) -> u64 {
        self.messages_received.load(Ordering::Relaxed)
    }

    pub fn sync_replies(&self) -> u64 {
        self.sync_replies.load(Ordering::Relaxed)
    }

    /// Handle an incoming Mach/XPC message addressed to a `logd` service or
    /// connection port. Returns `Some(reply_bytes)` when `reply_port != 0` and
    /// a synchronous reply is expected, or `None` for fire-and-forget log chunks.
    pub fn handle_message(&self, _payload: Option<&[u8]>, reply_port: u32) -> Option<Vec<u8>> {
        self.messages_received.fetch_add(1, Ordering::Relaxed);
        if reply_port == 0 {
            return None;
        }
        let mut buf = [0u8; 128];
        let mut b = XpcReplyBuilder::new_simple(&mut buf, reply_port)?;
        b.set_message_id(0x2000_0000);
        b.put_int64(b"status", 0)?;
        let len = b.finish()?;
        self.sync_replies.fetch_add(1, Ordering::Relaxed);
        Some(buf[..len].to_vec())
    }
}

/// `SystemService` adapter for single-process mode compatibility.
#[derive(Debug, Default)]
pub struct LogdService {
    engine: NativeLogdEngine,
}

impl SystemService for LogdService {
    fn name(&self) -> &'static str {
        "com.apple.logd"
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &Process,
        connections: &[u32],
    ) -> bool {
        connections.contains(&remote_dest)
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        _remote_dest: u32,
        _process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let reply = self.engine.handle_message(Some(payload), reply_port)?;
        if reply.len() > reply_buf.len() {
            return None;
        }
        reply_buf[..reply.len()].copy_from_slice(&reply);
        Some(reply.len())
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::xpc::XpcDecoder;

    #[test]
    fn fire_and_forget_consumes_without_reply() {
        let engine = NativeLogdEngine::new();
        assert!(engine.handle_message(None, 0).is_none());
        assert_eq!(engine.messages_received(), 1);
        assert_eq!(engine.sync_replies(), 0);
    }

    #[test]
    fn sync_request_returns_ok_xpc_reply() {
        let engine = NativeLogdEngine::new();
        let reply = engine.handle_message(None, 0x103).expect("reply");
        assert_eq!(u32::from_le_bytes(reply[20..24].try_into().unwrap()), 0x2000_0000);
        let root = XpcDecoder::parse_root(&reply[24..]).expect("xpc root");
        assert_eq!(
            XpcDecoder::int64(XpcDecoder::dictionary_get(root, b"status").unwrap()),
            Some(0)
        );
        assert_eq!(engine.messages_received(), 1);
        assert_eq!(engine.sync_replies(), 1);
    }
}

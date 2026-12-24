//! Lightweight non-hanging system service stubs for standalone Darwin execution.
//!
//! Includes [`RunningBoardService`], [`BackBoardHidService`],
//! [`CARenderServerService`], [`MobileGestaltService`],
//! [`NotificationCenterService`], [`LogdService`], [`TimedService`], and
//! [`KeepAliveStub`].

use lite_ipc::{SystemService, XpcCodec, XpcMessage};
use std::collections::{BTreeMap, HashMap};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::RwLock;
use std::time::{SystemTime, UNIX_EPOCH};

/// Stub for `com.apple.runningboard` process assertion and lifecycle queries.
pub struct RunningBoardService {
    next_assertion_id: AtomicU64,
}

impl Default for RunningBoardService {
    fn default() -> Self {
        Self::new()
    }
}

impl RunningBoardService {
    pub fn new() -> Self {
        Self {
            next_assertion_id: AtomicU64::new(1),
        }
    }
}

impl SystemService for RunningBoardService {
    fn name(&self) -> &str {
        "com.apple.runningboard"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.runningboard.assertions",
            "com.apple.runningboard.xpc",
        ]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let op = msg.get_str("op").unwrap_or("state");
        let mut reply = XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
            .with_field("state", "running_foreground");
        match op {
            "handshake" | "handshakeWithRequest:" => {
                let pid = msg.get_u64("pid").unwrap_or_else(|| u64::from(std::process::id()));
                reply.insert("bsx_class", "RBSHandshakeResponse");
                reply.insert("handle_class", "RBSProcessHandle");
                reply.insert("identity_class", "RBSOSServiceProcessIdentity");
                reply.insert("_pid", pid);
                reply.insert("_euid", 501u64);
            }
            "acquire" | "acquireAssertion" => {
                let id = self.next_assertion_id.fetch_add(1, Ordering::Relaxed);
                let pid = msg.get_u64("pid").unwrap_or_else(|| u64::from(std::process::id()));
                reply.insert("bsx_class", "RBSAssertionIdentifier");
                reply.insert("assertion_id", id);
                reply.insert("clientPid", pid);
                reply.insert("count", id);
            }
            _ => {}
        }
        Some(reply)
    }
}

/// Stub for `com.apple.backboard.hid.services` and the `com.apple.backboard.` prefix.
pub struct BackBoardHidService {
    event_count: AtomicU64,
}

impl Default for BackBoardHidService {
    fn default() -> Self {
        Self::new()
    }
}

impl BackBoardHidService {
    pub fn new() -> Self {
        Self {
            event_count: AtomicU64::new(0),
        }
    }

    pub fn handled_events(&self) -> u64 {
        self.event_count.load(Ordering::Relaxed)
    }
}

impl SystemService for BackBoardHidService {
    fn name(&self) -> &str {
        "com.apple.backboard.hid.services"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.backboardd",
            "com.apple.backboard.display.services",
        ]
    }

    fn prefixes(&self) -> &[&str] {
        &["com.apple.backboard."]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let seq = self.event_count.fetch_add(1, Ordering::Relaxed) + 1;
        Some(
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                .with_field("hid_ready", true)
                .with_field("seq", seq),
        )
    }
}

/// Stub for `com.apple.CARenderServer` allocating monotonic CoreAnimation context IDs.
pub struct CARenderServerService {
    next_context_id: AtomicU64,
}

impl Default for CARenderServerService {
    fn default() -> Self {
        Self::new()
    }
}

impl CARenderServerService {
    pub fn new() -> Self {
        Self {
            next_context_id: AtomicU64::new(100),
        }
    }
}

impl SystemService for CARenderServerService {
    fn name(&self) -> &str {
        "com.apple.CARenderServer"
    }

    fn aliases(&self) -> &[&str] {
        &["com.apple.QuartzCore.CARenderServer"]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let ctx_id = self.next_context_id.fetch_add(1, Ordering::Relaxed);
        Some(
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                .with_field("context_id", ctx_id),
        )
    }
}

/// Stub for `com.apple.mobilegestalt.xpc` returning deterministic device properties.
pub struct MobileGestaltService {
    properties: BTreeMap<String, String>,
}

impl Default for MobileGestaltService {
    fn default() -> Self {
        Self::new()
    }
}

impl MobileGestaltService {
    pub fn new() -> Self {
        let mut properties = BTreeMap::new();
        properties.insert("ProductName".into(), "iPhone OS".into());
        properties.insert("ProductVersion".into(), "17.0".into());
        properties.insert("BuildVersion".into(), "21A329".into());
        properties.insert("DeviceClass".into(), "iPhone".into());
        properties.insert("HWModelStr".into(), "D83AP".into());
        properties.insert(
            "UniqueDeviceID".into(),
            "00008130-0000000000000001".into(),
        );
        properties.insert("MainScreenWidth".into(), "1179".into());
        properties.insert("MainScreenHeight".into(), "2556".into());
        properties.insert("MainScreenScale".into(), "3".into());
        Self { properties }
    }

    /// Queries a single MobileGestalt key.
    pub fn get(&self, key: &str) -> Option<&str> {
        self.properties.get(key).map(String::as_str)
    }
}

impl SystemService for MobileGestaltService {
    fn name(&self) -> &str {
        "com.apple.mobilegestalt.xpc"
    }

    fn aliases(&self) -> &[&str] {
        &["com.apple.MobileGestalt"]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let mut reply = XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port);
        if let Some(key) = msg.get_str("key").or_else(|| msg.get_str("question")) {
            if let Some(val) = self.get(key) {
                reply.insert("found", true);
                reply.insert("value", val);
            } else {
                reply.insert("found", false);
            }
        }
        Some(reply)
    }
}

/// In-memory pub/sub state store for `com.apple.system.notification_center` (`notifyd`).
pub struct NotificationCenterService {
    next_token: AtomicU64,
    states: RwLock<HashMap<String, u64>>,
}

impl Default for NotificationCenterService {
    fn default() -> Self {
        Self::new()
    }
}

impl NotificationCenterService {
    pub fn new() -> Self {
        Self {
            next_token: AtomicU64::new(1),
            states: RwLock::new(HashMap::new()),
        }
    }

    pub fn set_state(&self, name: impl Into<String>, state: u64) {
        let mut states = self.states.write().expect("notifyd states lock poisoned");
        states.insert(name.into(), state);
    }

    pub fn get_state(&self, name: &str) -> u64 {
        let states = self.states.read().expect("notifyd states lock poisoned");
        states.get(name).copied().unwrap_or(0)
    }
}

impl SystemService for NotificationCenterService {
    fn name(&self) -> &str {
        "com.apple.system.notification_center"
    }

    fn aliases(&self) -> &[&str] {
        &[
            "com.apple.notifyd",
            "com.apple.distributed_notifications",
        ]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let op = msg.get_str("op").unwrap_or("post");
        let name = msg.get_str("name").unwrap_or("");
        let mut reply = XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port);

        match op {
            "register" => {
                let token = self.next_token.fetch_add(1, Ordering::Relaxed);
                reply.insert("token", token);
            }
            "set_state" => {
                let state = msg.get_u64("state").unwrap_or(0);
                self.set_state(name, state);
                reply.insert("state", state);
            }
            "get_state" => {
                reply.insert("state", self.get_state(name));
            }
            _ => {
                reply.insert("posted", true);
            }
        }
        Some(reply)
    }
}

/// Non-blocking sink for `com.apple.logd` / `com.apple.system.logger`,
/// including upstream `firehose_buffer_t` reclaim reply (`0x2d51`).
pub struct LogdService {
    message_count: AtomicU64,
    firehose_reclaim_seq: AtomicU64,
}

impl Default for LogdService {
    fn default() -> Self {
        Self::new()
    }
}

impl LogdService {
    pub fn new() -> Self {
        Self {
            message_count: AtomicU64::new(0),
            firehose_reclaim_seq: AtomicU64::new(0),
        }
    }

    pub fn message_count(&self) -> u64 {
        self.message_count.load(Ordering::Relaxed)
    }

    /// Builds a 56-byte MIG reply for `firehose_send_push_and_wait_sync` (`req_id == 0x2d51`)
    /// with monotonic non-`u64::MAX` bank cursors so `libdispatch` never traps or spins.
    pub fn handle_firehose_mig(&self, req_id: u32, reply_port: u32) -> Option<Vec<u8>> {
        self.message_count.fetch_add(1, Ordering::Relaxed);
        if reply_port == 0 {
            return None;
        }
        if req_id == 0x2d51 {
            let seq = self.firehose_reclaim_seq.fetch_add(1, Ordering::Relaxed) + 1;
            let mut buf = [0u8; 56];
            buf[0..4].copy_from_slice(&0x1200u32.to_le_bytes());
            buf[4..8].copy_from_slice(&56u32.to_le_bytes());
            buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            buf[20..24].copy_from_slice(&req_id.wrapping_add(100).to_le_bytes());
            buf[24..32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
            buf[36..44].copy_from_slice(&seq.to_le_bytes());
            buf[44..52].copy_from_slice(&seq.to_le_bytes());
            return Some(buf.to_vec());
        }
        let mut buf = [0u8; 36];
        buf[0..4].copy_from_slice(&0x1200u32.to_le_bytes());
        buf[4..8].copy_from_slice(&36u32.to_le_bytes());
        buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
        buf[20..24].copy_from_slice(&req_id.wrapping_add(100).to_le_bytes());
        buf[24..32].copy_from_slice(&[0, 0, 0, 1, 0, 0, 0, 0]);
        Some(buf.to_vec())
    }
}

impl SystemService for LogdService {
    fn name(&self) -> &str {
        "com.apple.logd"
    }

    fn aliases(&self) -> &[&str] {
        &["com.apple.system.logger", "com.apple.diagnosticd"]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let count = self.message_count.fetch_add(1, Ordering::Relaxed) + 1;
        let mut reply =
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port).with_field("logged_count", count);
        if msg.get_str("op") == Some("firehose_reclaim") {
            let seq = self.firehose_reclaim_seq.fetch_add(1, Ordering::Relaxed) + 1;
            reply.insert("bank0_cursor", seq);
            reply.insert("bank1_cursor", seq);
            reply.insert("out_flags", 0u64);
        }
        Some(reply)
    }
}

/// Stub for `com.apple.timed` returning current UNIX epoch timestamp.
pub struct TimedService;

impl Default for TimedService {
    fn default() -> Self {
        Self::new()
    }
}

impl TimedService {
    pub fn new() -> Self {
        Self
    }
}

impl SystemService for TimedService {
    fn name(&self) -> &str {
        "com.apple.timed"
    }

    fn aliases(&self) -> &[&str] {
        &["com.apple.timed.xpc"]
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let now_secs = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_secs())
            .unwrap_or(0);
        Some(
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                .with_field("unix_seconds", now_secs)
                .with_field("time_valid", true),
        )
    }
}

/// Generic non-hanging keep-alive stub configurable with a primary name, aliases,
/// and wildcard prefixes.
pub struct KeepAliveStub {
    primary: &'static str,
    aliases: &'static [&'static str],
    prefixes: &'static [&'static str],
    request_count: AtomicU64,
}

impl KeepAliveStub {
    /// Creates a custom keep-alive stub.
    pub const fn new(
        primary: &'static str,
        aliases: &'static [&'static str],
        prefixes: &'static [&'static str],
    ) -> Self {
        Self {
            primary,
            aliases,
            prefixes,
            request_count: AtomicU64::new(0),
        }
    }

    /// Preconfigured keep-alive stub for `com.apple.frontboard.*`.
    pub const fn for_frontboard() -> Self {
        Self::new(
            "com.apple.frontboard.systemappservices",
            &["com.apple.frontboard.workspace"],
            &["com.apple.frontboard."],
        )
    }

    /// Preconfigured keep-alive stub for `com.apple.uikit.*`.
    pub const fn for_uikit() -> Self {
        Self::new(
            "com.apple.uikit.applicationSupportService",
            &["com.apple.uikit.KeyboardArbiter"],
            &["com.apple.uikit."],
        )
    }

    /// Preconfigured keep-alive stub for `com.apple.coreservices.*`.
    pub const fn for_coreservices() -> Self {
        Self::new(
            "com.apple.coreservices.launchservicesd",
            &["com.apple.coreservices.quarantine-resolver"],
            &["com.apple.coreservices."],
        )
    }

    pub fn request_count(&self) -> u64 {
        self.request_count.load(Ordering::Relaxed)
    }
}

impl SystemService for KeepAliveStub {
    fn name(&self) -> &str {
        self.primary
    }

    fn aliases(&self) -> &[&str] {
        self.aliases
    }

    fn prefixes(&self) -> &[&str] {
        self.prefixes
    }

    fn handle_xpc(&self, msg: &XpcMessage) -> Option<XpcMessage> {
        let count = self.request_count.fetch_add(1, Ordering::Relaxed) + 1;
        Some(
            XpcCodec::build_ok_reply(msg.msg_id, msg.reply_port)
                .with_field("stub", self.primary)
                .with_field("requests", count),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn system_stubs_respond_without_hanging() {
        let rb = RunningBoardService::new();
        let rb_reply = rb
            .handle_xpc(&XpcMessage::new(1).with_field("op", "acquire"))
            .unwrap();
        assert_eq!(rb_reply.get_u64("assertion_id"), Some(1));

        let mg = MobileGestaltService::new();
        let mg_reply = mg
            .handle_xpc(&XpcMessage::new(2).with_field("key", "DeviceClass"))
            .unwrap();
        assert_eq!(mg_reply.get_str("value"), Some("iPhone"));

        let nc = NotificationCenterService::new();
        nc.handle_xpc(
            &XpcMessage::new(3)
                .with_field("op", "set_state")
                .with_field("name", "com.example.ready")
                .with_field("state", 42u64),
        );
        let state_reply = nc
            .handle_xpc(
                &XpcMessage::new(4)
                    .with_field("op", "get_state")
                    .with_field("name", "com.example.ready"),
            )
            .unwrap();
        assert_eq!(state_reply.get_u64("state"), Some(42));

        let timed = TimedService::new();
        let t_reply = timed.handle_xpc(&XpcMessage::new(5)).unwrap();
        assert_eq!(t_reply.get_bool("time_valid"), Some(true));
        assert!(t_reply.get_u64("unix_seconds").unwrap() > 0);
    }

    #[test]
    fn runningboard_handshake_and_logd_firehose_reclaim() {
        let rb = RunningBoardService::new();
        let hs = rb
            .handle_xpc(
                &XpcMessage::new(10)
                    .with_field("op", "handshakeWithRequest:")
                    .with_field("pid", 26u64),
            )
            .unwrap();
        assert_eq!(hs.get_str("bsx_class"), Some("RBSHandshakeResponse"));
        assert_eq!(hs.get_u64("_pid"), Some(26));

        let logd = LogdService::new();
        let mig = logd.handle_firehose_mig(0x2d51, 0x1234).unwrap();
        assert_eq!(mig.len(), 56);
        assert_eq!(u32::from_le_bytes(mig[20..24].try_into().unwrap()), 0x2d51 + 100);
        assert_eq!(u64::from_le_bytes(mig[36..44].try_into().unwrap()), 1);
    }
}

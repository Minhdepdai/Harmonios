pub mod backboard_hid;
pub mod bootstrap;
pub mod cfprefsd;
pub mod containermanager;
pub mod core_animation;
pub mod frontboard_daemon;
pub mod launchservices_daemon;
pub mod locationd;
pub mod logd;
pub mod mobilegestalt;
pub mod notification_center;
pub mod runningboard;
pub mod runningboard_daemon;
pub mod security_daemon;
pub mod system_service;
pub mod timed;

pub use backboard_hid::BackBoardHidService;
pub use bootstrap::{BootstrapNamespace, ServiceName};
pub use cfprefsd::{CfprefsdService, NativeCfprefsdEngine};
pub use containermanager::ContainerManagerService;
pub use core_animation::CoreAnimationRenderService;
pub use logd::{LogdService, NativeLogdEngine};
pub use mobilegestalt::MobileGestaltService;
pub use notification_center::{
    NativeNotifydEngine, NotificationCenterService, NotifyDelivery, NotifydDispatchOutcome,
};
pub use runningboard::RunningBoardService;
pub use system_service::{SystemService, XpcMessage};
pub use timed::{NativeTimedEngine, TimedService};

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

/// Persistent Mach service endpoint fallback that keeps `NSXPCConnection` /
/// `libxpc` clients (such as `druid`'s `DRSystemConnection` to
/// `com.apple.DragUI.druid.system`) connected when no virtual process has
/// checked in that Mach service yet. Whenever a real virtual process checks in
/// the same name via `MachHub`, `MachHub::lookup_service` takes priority.
#[derive(Debug)]
struct KeepAliveMachService {
    service_name: &'static str,
    port: AtomicU32,
}

impl KeepAliveMachService {
    fn new(service_name: &'static str) -> Self {
        Self {
            service_name,
            port: AtomicU32::new(0),
        }
    }
}

impl SystemService for KeepAliveMachService {
    fn name(&self) -> &'static str {
        self.service_name
    }

    fn bootstrap_port(&self, process: &crate::darwin::Process) -> Option<u32> {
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
        _process: &crate::darwin::Process,
        _reply_buf: &mut [u8],
    ) -> Option<crate::services::system_service::MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        if reply_port == 0 {
            Some(crate::services::system_service::MachServiceResult::Accepted)
        } else {
            None
        }
    }

    fn can_handle_xpc(
        &self,
        _payload: &[u8],
        remote_dest: u32,
        _process: &crate::darwin::Process,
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
        _process: &crate::darwin::Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        Some(crate::xpc::XpcEncoder::build_service_unavailable_reply(
            reply_buf, reply_port,
        ))
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

/// Temporary standalone diagnostic & connection-invalid responder for
/// `com.apple.frontboard.*` so `BSServiceConnection` stops retrying and
/// releases its `os_unfair_lock` instead of blocking the main thread.
#[derive(Debug)]
struct FrontBoardStandaloneService {
    port: AtomicU32,
    calls: AtomicUsize,
}

impl FrontBoardStandaloneService {
    fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            calls: AtomicUsize::new(0),
        }
    }

    fn is_bsxpc(payload: &[u8]) -> bool {
        let Some(root) = crate::xpc::XpcDecoder::parse_root(payload) else {
            return false;
        };
        crate::xpc::XpcDecoder::dictionary_get(root, b"bsxpc_SEL").is_some()
    }

    fn summarize_xpc(payload: &[u8]) -> String {
        use crate::xpc::{
            XpcDecoder, XPC_TYPE_BOOL, XPC_TYPE_INT64, XPC_TYPE_STRING, XPC_TYPE_UINT64,
        };
        let Some(root) = XpcDecoder::parse_root(payload) else {
            return format!("raw_len={}", payload.len());
        };
        let mut cursor = 0usize;
        let mut budget = 1024u32;
        let mut parts = Vec::new();
        for _ in 0..root.count.min(8) {
            let Some(k) = XpcDecoder::key(root.body, &mut cursor) else {
                break;
            };
            let Some(v) = XpcDecoder::parse_value(root.body, &mut cursor, 0, &mut budget) else {
                break;
            };
            let ks = String::from_utf8_lossy(k);
            let vs = match v.kind {
                XPC_TYPE_STRING => {
                    let s = v.body.strip_suffix(&[0]).unwrap_or(v.body);
                    format!("\"{}\"", String::from_utf8_lossy(s))
                }
                XPC_TYPE_INT64 => format!("{:?}", XpcDecoder::int64(v)),
                XPC_TYPE_UINT64 => format!("{:?}", XpcDecoder::uint64(v)),
                XPC_TYPE_BOOL => format!("{:?}", XpcDecoder::bool_val(v)),
                _ => format!("t={:#x}(n={})", v.kind, v.count),
            };
            parts.push(format!("{ks}={vs}"));
        }
        parts.join(" ")
    }
}

impl SystemService for FrontBoardStandaloneService {
    fn name(&self) -> &'static str {
        "com.apple.frontboard.*"
    }

    fn bootstrap_port(&self, process: &crate::darwin::Process) -> Option<u32> {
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
        process: &crate::darwin::Process,
        _reply_buf: &mut [u8],
    ) -> Option<crate::services::system_service::MachServiceResult> {
        let port = self.port.load(Ordering::Acquire);
        if port == 0 || port != remote_dest || request.len() < 24 {
            return None;
        }
        let reply_port = u32::from_le_bytes(request[12..16].try_into().ok()?);
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        if call < 5 {
            crate::darwin::xpc::console_line(
                process,
                format_args!(
                    "[TUNE] standalone_fb_mach call={} len={} reply={:#x}",
                    call,
                    request.len(),
                    reply_port
                ),
            );
        }
        if reply_port == 0 {
            Some(crate::services::system_service::MachServiceResult::Accepted)
        } else {
            None
        }
    }

    fn can_handle_xpc(
        &self,
        payload: &[u8],
        remote_dest: u32,
        _process: &crate::darwin::Process,
        connections: &[u32],
    ) -> bool {
        let port = self.port.load(Ordering::Acquire);
        (port != 0 && port == remote_dest)
            || (connections.contains(&remote_dest) && Self::is_bsxpc(payload))
    }

    fn handle_xpc(
        &self,
        payload: &[u8],
        reply_port: u32,
        remote_dest: u32,
        process: &crate::darwin::Process,
        reply_buf: &mut [u8],
    ) -> Option<usize> {
        let call = self.calls.fetch_add(1, Ordering::Relaxed);
        let root = crate::xpc::XpcDecoder::parse_root(payload);
        let cid = root
            .and_then(|r| crate::xpc::XpcDecoder::dictionary_get(r, b"bsxpc_CID"))
            .and_then(crate::xpc::XpcDecoder::int64);
        if call < 12 || call % 50000 == 0 {
            let summary = Self::summarize_xpc(payload);
            crate::darwin::xpc::console_line(
                process,
                format_args!(
                    "[TUNE] standalone_fb_xpc call={} reply={:#x} remote={:#x} {}",
                    call, reply_port, remote_dest, summary
                ),
            );
        }
        if let Some(cid) = cid {
            if let Some(mut b) = crate::xpc::XpcReplyBuilder::new_simple(reply_buf, reply_port) {
                let _ = b.put_int64(b"bsxpc_CID", cid);
                let _ = b.put_bool(b"bsxpc_CIDr", true);
                let _ = b.put_empty_dict(b"bsxpc_0");
                if let Some(len) = b.finish() {
                    return Some(len);
                }
            }
        }
        Some(crate::xpc::XpcEncoder::build_connection_invalid_reply(
            reply_buf, reply_port,
        ))
    }

    fn handle(&self, _request: &XpcMessage) -> Option<XpcMessage> {
        None
    }
}

pub fn default_bootstrap() -> BootstrapNamespace {
    let bs = BootstrapNamespace::new();
    bs.register_service(Arc::new(NotificationCenterService));
    bs.register_service(Arc::new(RunningBoardService));
    let cfprefsd = Arc::new(CfprefsdService);
    bs.register_service(cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.daemon.system", cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.agent", cfprefsd);
    bs.register_service(Arc::new(BackBoardHidService));
    bs.register_prefix_service(
        "com.apple.backboard.",
        Arc::new(KeepAliveMachService::new("com.apple.backboard.*")),
    );
    if crate::darwin::xpc::is_standalone_bootstrap() {
        bs.register_prefix_service(
            "com.apple.frontboard.",
            Arc::new(FrontBoardStandaloneService::new()),
        );
    }
    bs.register_service(Arc::new(MobileGestaltService::default()));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.DragUI.druid.system",
    )));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.distributed_notifications@Uv3",
    )));
    bs.register_prefix_service(
        "com.apple.lsd.",
        Arc::new(KeepAliveMachService::new("com.apple.lsd.*")),
    );
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.SecurityServer",
    )));
    bs.register_service(Arc::new(KeepAliveMachService::new("com.apple.securityd")));
    let containermanager = Arc::new(ContainerManagerService::default());
    bs.register_service(containermanager.clone());
    bs.register_service_alias("com.apple.containermanagerd.system", containermanager);
    let core_animation = Arc::new(CoreAnimationRenderService::default());
    bs.register_service(core_animation.clone());
    bs.register_service_alias("com.apple.CARenderServer", core_animation);
    bs
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn default_bootstrap_registers_standard_services() {
        let bs = default_bootstrap();
        assert!(bs.is_registered("com.apple.system.notification_center"));
        assert!(bs.is_registered("com.apple.runningboard"));
        assert!(bs.is_registered("com.apple.cfprefsd.daemon"));
        assert!(bs.is_registered("com.apple.cfprefsd.daemon.system"));
        assert!(bs.is_registered("com.apple.distributed_notifications@Uv3"));
        assert!(bs.is_registered("com.apple.backboard.applicationstate"));
        assert!(bs.is_registered("com.apple.containermanagerd"));
        assert!(bs.is_registered("com.apple.lsd.mapdb"));
        assert!(bs.is_registered("com.apple.SecurityServer"));
        assert!(bs.is_registered("com.apple.securityd"));
        assert!(bs.is_registered("com.apple.coreanimation.render-server"));
        assert!(bs.is_registered("com.apple.CARenderServer"));
        assert!(!bs.is_registered("com.apple.unknown.service"));
    }
}

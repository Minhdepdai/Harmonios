pub mod backboard_hid;
pub mod bootstrap;
pub mod cfprefsd;
pub mod containermanager;
pub mod core_animation;
pub mod locationd;
pub mod logd;
pub mod lsd;
pub mod mobilegestalt;
pub mod notification_center;
pub mod runningboard;
pub mod securityd;
pub mod system_service;
pub mod timed;

pub use backboard_hid::BackBoardHidService;
pub use bootstrap::{BootstrapNamespace, ServiceName};
pub use cfprefsd::{CfprefsdService, NativeCfprefsdEngine};
pub use containermanager::ContainerManagerService;
pub use core_animation::CoreAnimationRenderService;
pub use logd::{LogdService, NativeLogdEngine};
pub use lsd::LaunchServicesStub;
pub use mobilegestalt::MobileGestaltService;
pub use notification_center::{
    NativeNotifydEngine, NotificationCenterService, NotifyDelivery, NotifydDispatchOutcome,
};
pub use runningboard::RunningBoardService;
pub use securityd::SecuritydService;
pub use system_service::{SystemService, XpcMessage};
pub use timed::{NativeTimedEngine, TimedService};

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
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

static RUST_STANDALONE_SERVICES_V2_LOGGED: AtomicBool = AtomicBool::new(false);

pub fn default_bootstrap() -> BootstrapNamespace {
    if !RUST_STANDALONE_SERVICES_V2_LOGGED.swap(true, Ordering::AcqRel) {
        eprintln!("[TUNE] rust_standalone_services_v2=1");
    }
    let bs = BootstrapNamespace::new();
    bs.register_service(Arc::new(NotificationCenterService));
    bs.register_service(Arc::new(RunningBoardService));
    let cfprefsd = Arc::new(CfprefsdService);
    bs.register_service(cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.daemon.system", cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.agent", cfprefsd);
    let logd = Arc::new(LogdService::default());
    bs.register_service(logd.clone());
    bs.register_service_alias("com.apple.system.logger", logd);
    let timed = Arc::new(TimedService::default());
    bs.register_service(timed.clone());
    bs.register_service_alias("com.apple.timed", timed);
    bs.register_service(Arc::new(BackBoardHidService));
    bs.register_prefix_service(
        "com.apple.backboard.",
        Arc::new(KeepAliveMachService::new("com.apple.backboard.*")),
    );
    bs.register_prefix_service(
        "com.apple.frontboard.",
        Arc::new(KeepAliveMachService::new("com.apple.frontboard.*")),
    );
    bs.register_prefix_service(
        "com.apple.uikit.",
        Arc::new(KeepAliveMachService::new("com.apple.uikit.*")),
    );
    bs.register_prefix_service(
        "com.apple.coreservices.",
        Arc::new(KeepAliveMachService::new("com.apple.coreservices.*")),
    );
    bs.register_service(Arc::new(MobileGestaltService::default()));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.DragUI.druid.system",
    )));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.distributed_notifications@Uv3",
    )));
    let lsd = Arc::new(LaunchServicesStub::default());
    bs.register_service(lsd.clone());
    bs.register_service_alias("com.apple.lsd.open", lsd.clone());
    bs.register_prefix_service("com.apple.lsd.", lsd);
    let securityd = Arc::new(SecuritydService::default());
    bs.register_service(securityd.clone());
    bs.register_service_alias("com.apple.SecurityServer", securityd);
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
        assert!(bs.is_registered("com.apple.lsd.open"));
        assert!(bs.is_registered("com.apple.lsd.advertisingidentifiers"));
        assert!(bs.is_registered("com.apple.SecurityServer"));
        assert!(bs.is_registered("com.apple.securityd"));
        assert!(bs.is_registered("com.apple.logd"));
        assert!(bs.is_registered("com.apple.system.logger"));
        assert!(bs.is_registered("com.apple.timed.xpc"));
        assert!(bs.is_registered("com.apple.timed"));
        assert!(bs.is_registered("com.apple.frontboard.systemappservices"));
        assert!(bs.is_registered("com.apple.uikit.KeyboardManagement.hosted"));
        assert!(bs.is_registered("com.apple.coreservices.quarantine-resolver"));
        assert!(bs.is_registered("com.apple.coreanimation.render-server"));
        assert!(bs.is_registered("com.apple.CARenderServer"));
        assert!(!bs.is_registered("com.apple.unknown.service"));
    }
}

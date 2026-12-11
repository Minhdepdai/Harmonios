pub mod backboard_hid;
pub mod bootstrap;
pub mod cfprefsd;
pub mod containermanager;
pub mod core_animation;
pub mod mobilegestalt;
pub mod notification_center;
pub mod runningboard;
pub mod system_service;

pub use backboard_hid::BackBoardHidService;
pub use bootstrap::{BootstrapNamespace, ServiceName};
pub use cfprefsd::CfprefsdService;
pub use containermanager::ContainerManagerService;
pub use core_animation::CoreAnimationRenderService;
pub use mobilegestalt::MobileGestaltService;
pub use notification_center::NotificationCenterService;
pub use runningboard::RunningBoardService;
pub use system_service::{SystemService, XpcMessage};

use std::sync::Arc;

pub fn default_bootstrap() -> BootstrapNamespace {
    let bs = BootstrapNamespace::new();
    bs.register_service(Arc::new(NotificationCenterService));
    bs.register_service(Arc::new(RunningBoardService));
    bs.register_service(Arc::new(CfprefsdService));
    bs.register_service(Arc::new(BackBoardHidService));
    bs.register_service(Arc::new(MobileGestaltService::default()));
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
        assert!(bs.is_registered("com.apple.coreanimation.render-server"));
        assert!(bs.is_registered("com.apple.CARenderServer"));
        assert!(!bs.is_registered("com.apple.unknown.service"));
    }
}

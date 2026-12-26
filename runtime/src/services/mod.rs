pub mod backboard_hid;
pub mod bootstrap;
pub mod cfprefsd;
pub mod containermanager;
pub mod core_animation;
pub mod dasd_daemon;
pub mod file_coordination;
pub mod fontservices_daemon;
pub mod frontboard_daemon;
pub mod launchservices_daemon;
pub mod locationd;
pub mod logd;
pub mod mobilegestalt;
pub mod network_config;
pub mod notification_center;
pub mod pasteboard;
pub mod runningboard;
pub mod runningboard_daemon;
pub mod security_daemon;
pub mod system_service;
pub mod timed;
pub mod trustd;
pub mod urlsessiond;

pub use backboard_hid::BackBoardHidService;
pub use bootstrap::{BootstrapNamespace, ServiceName};
pub use cfprefsd::{CfprefsdService, NativeCfprefsdEngine};
pub use containermanager::ContainerManagerService;
pub use core_animation::CoreAnimationRenderService;
pub use dasd_daemon::DasdDaemonService;
pub use file_coordination::FileCoordinationService;
pub use fontservices_daemon::FontServicesDaemonService;
pub use logd::{LogdService, NativeLogdEngine};
pub use mobilegestalt::MobileGestaltService;
pub use network_config::NetworkConfigService;
pub use notification_center::{
    NativeNotifydEngine, NotificationCenterService, NotifyDelivery, NotifydDispatchOutcome,
};
pub use pasteboard::{NativePasteboardStore, PasteboardDaemonService};
pub use runningboard::RunningBoardService;
pub use system_service::{SystemService, XpcMessage};
pub use timed::{NativeTimedEngine, TimedService};
pub use trustd::{NativeTrustdEngine, TrustdService};
pub use urlsessiond::UrlSessionDaemonService;

use std::sync::atomic::{AtomicU32, AtomicUsize, Ordering};
use std::sync::Arc;

/// Persistent Mach service endpoint fallback that keeps `NSXPCConnection` /
/// `libxpc` clients (such as `druid`'s `DRSystemConnection` to
/// `com.apple.DragUI.druid.system`) connected when no virtual process has
/// checked in that Mach service yet. Whenever a real virtual process checks in
/// the same name via `MachHub`, `MachHub::lookup_service` takes priority.
#[derive(Debug)]
pub(crate) struct KeepAliveMachService {
    service_name: &'static str,
    port: AtomicU32,
}

impl KeepAliveMachService {
    pub(crate) fn new(service_name: &'static str) -> Self {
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
        let msg_id = u32::from_le_bytes(request[20..24].try_into().ok()?);
        if reply_port == 0 {
            return Some(crate::services::system_service::MachServiceResult::Accepted);
        }
        // Let XPC messages fall through to `handle_xpc`, but answer any non-XPC
        // MIG requests with a 36-byte MIG_BAD_ID (-303) error reply so clients
        // never hang on an unanswered Mach port.
        let is_xpc = msg_id == 0x1000_0000
            || (msg_id & 0xffff_0000) == 0x4000_0000
            || msg_id == 0x7730_3074
            || msg_id == 0x7749_4e74
            || (request.len() >= 28 && request[24..28] == 0x4213_3742u32.to_le_bytes());
        if !is_xpc && _reply_buf.len() >= 36 {
            let reply_id = msg_id.wrapping_add(100);
            _reply_buf[0..4].copy_from_slice(&0x0000_1200u32.to_le_bytes()); // MACH_MSGH_BITS(0, MACH_MSG_TYPE_PORT_SEND_ONCE)
            _reply_buf[4..8].copy_from_slice(&36u32.to_le_bytes());
            _reply_buf[8..12].copy_from_slice(&0u32.to_le_bytes());
            _reply_buf[12..16].copy_from_slice(&reply_port.to_le_bytes());
            _reply_buf[16..20].copy_from_slice(&0u32.to_le_bytes());
            _reply_buf[20..24].copy_from_slice(&reply_id.to_le_bytes());
            _reply_buf[24..32].copy_from_slice(&[0u8; 8]); // NDR_record_t
            _reply_buf[32..36].copy_from_slice(&(-303i32).to_le_bytes());
            return Some(crate::services::system_service::MachServiceResult::Reply(36));
        }
        None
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
        if reply_port == 0 {
            return None;
        }
        let len = if crate::darwin::xpc::is_standalone_bootstrap() {
            crate::xpc::XpcEncoder::build_connection_invalid_reply(reply_buf, reply_port)
        } else {
            crate::xpc::XpcEncoder::build_service_unavailable_reply(reply_buf, reply_port)
        };
        Some(len)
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

fn extract_app_bundle_path(executable_path: &str) -> Option<String> {
    let trimmed = executable_path.trim().trim_end_matches('\0');
    if trimmed.is_empty() {
        return None;
    }
    let normalized = trimmed.replace('\\', "/");
    let mut best_end: Option<usize> = None;
    let mut search_from = 0usize;
    while let Some(rel) = normalized[search_from..].find(".app") {
        let end = search_from + rel + 4;
        let next_is_boundary =
            end == normalized.len() || normalized.as_bytes().get(end) == Some(&b'/');
        if next_is_boundary {
            best_end = Some(end);
        }
        search_from = end;
    }
    best_end.map(|end| normalized[..end].to_string())
}

fn read_info_plist_metadata(
    bundle_path: &str,
) -> (Option<String>, Option<String>, Vec<String>) {
    let mut candidates = vec![std::path::PathBuf::from(bundle_path).join("Info.plist")];
    let ios_root = crate::darwin::vpm_proc::ios_root();
    let ios_root_trimmed = ios_root.trim();
    if !ios_root_trimmed.is_empty() {
        let rel = bundle_path.trim_start_matches('/');
        candidates.push(
            std::path::PathBuf::from(ios_root_trimmed)
                .join(rel)
                .join("Info.plist"),
        );
    }
    for path in candidates {
        let Ok(plist::Value::Dictionary(dict)) = plist::Value::from_file(&path) else {
            continue;
        };
        let bundle_id = dict
            .get("CFBundleIdentifier")
            .and_then(|v| v.as_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let version = dict
            .get("CFBundleShortVersionString")
            .or_else(|| dict.get("CFBundleVersion"))
            .and_then(|v| v.as_string())
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let mut url_schemes = Vec::new();
        if let Some(types) = dict.get("CFBundleURLTypes").and_then(|v| v.as_array()) {
            for item in types {
                if let Some(schemes) = item
                    .as_dictionary()
                    .and_then(|d| d.get("CFBundleURLSchemes"))
                    .and_then(|v| v.as_array())
                {
                    for s in schemes {
                        if let Some(scheme) = s.as_string() {
                            let clean = scheme.trim();
                            if !clean.is_empty() && !url_schemes.iter().any(|u| u == clean) {
                                url_schemes.push(clean.to_string());
                            }
                        }
                    }
                }
            }
        }
        return (bundle_id, version, url_schemes);
    }
    (None, None, Vec::new())
}

/// Populate `LaunchServicesDaemonService` with the running standalone app's
/// `AppRecord` derived from its executable path and `Info.plist`.
pub fn populate_standalone_app_record(
    bs: &BootstrapNamespace,
    executable_path: &str,
) -> Option<launchservices_daemon::AppRecord> {
    let lsd = bs.launchservices()?;
    let bundle_path = extract_app_bundle_path(executable_path)?;
    let (plist_bundle_id, plist_version, url_schemes) = read_info_plist_metadata(&bundle_path);
    let fallback_stem = bundle_path
        .rsplit('/')
        .next()
        .unwrap_or("App")
        .strip_suffix(".app")
        .unwrap_or("App");
    let bundle_id = plist_bundle_id.unwrap_or_else(|| format!("com.standalone.{fallback_stem}"));
    let version = plist_version.unwrap_or_else(|| "1.0".to_string());
    let container_path = format!("/HarmoniosData/Containers/{bundle_id}");
    let record = launchservices_daemon::AppRecord::new(
        bundle_id,
        bundle_path,
        container_path,
        version,
        url_schemes,
    );
    lsd.register_app(record.clone());
    Some(record)
}

pub fn default_bootstrap() -> BootstrapNamespace {
    let bs = BootstrapNamespace::new();
    let standalone = crate::darwin::xpc::is_standalone_bootstrap();
    bs.register_service(Arc::new(NotificationCenterService::new()));
    if standalone {
        bs.register_service(Arc::new(runningboard_daemon::RunningBoardDaemonService::new()));
    } else {
        bs.register_service(Arc::new(RunningBoardService));
    }
    let cfprefsd = Arc::new(CfprefsdService::new());
    bs.register_service(cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.daemon.system", cfprefsd.clone());
    bs.register_service_alias("com.apple.cfprefsd.agent", cfprefsd);
    bs.register_service(Arc::new(TimedService::default()));
    let logd = Arc::new(LogdService::default());
    bs.register_service(logd.clone());
    bs.register_prefix_service("com.apple.logd.", logd);
    bs.register_service(Arc::new(BackBoardHidService));
    bs.register_prefix_service(
        "com.apple.backboard.",
        Arc::new(KeepAliveMachService::new("com.apple.backboard.*")),
    );
    if standalone {
        bs.register_prefix_service(
            "com.apple.frontboard.",
            Arc::new(frontboard_daemon::FrontBoardDaemonService::new()),
        );
    }
    bs.register_service(Arc::new(MobileGestaltService::default()));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.DragUI.druid.system",
    )));
    bs.register_service(Arc::new(KeepAliveMachService::new(
        "com.apple.distributed_notifications@Uv3",
    )));
    if standalone {
        let lsd = Arc::new(launchservices_daemon::LaunchServicesDaemonService::new());
        bs.set_launchservices(lsd.clone());
        bs.register_prefix_service("com.apple.lsd.", lsd);
        let keychain_store = Arc::new(security_daemon::NativeKeychainStore::new());
        for svc_name in security_daemon::SECURITY_SERVICE_NAMES {
            bs.register_service(Arc::new(
                security_daemon::SecurityDaemonService::with_store(
                    svc_name,
                    Arc::clone(&keychain_store),
                ),
            ));
        }
    } else {
        bs.register_prefix_service(
            "com.apple.lsd.",
            Arc::new(KeepAliveMachService::new("com.apple.lsd.*")),
        );
        for svc_name in security_daemon::SECURITY_SERVICE_NAMES {
            bs.register_service(Arc::new(KeepAliveMachService::new(svc_name)));
        }
    }
    if standalone {
        bs.register_prefix_service(
            "com.apple.TextInput",
            Arc::new(KeepAliveMachService::new("com.apple.TextInput*")),
        );
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.UIKit.KeyboardManagement.hosted",
        )));
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.springboard.services",
        )));
        bs.register_service(Arc::new(fontservices_daemon::FontServicesDaemonService::new()));
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.inputanalyticsd",
        )));
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.analyticsd",
        )));
        bs.register_service(Arc::new(KeepAliveMachService::new("com.apple.bird")));
        bs.register_service(Arc::new(dasd_daemon::DasdDaemonService::new()));
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.PointerUI.pointeruid.service",
        )));
        bs.register_service(Arc::new(KeepAliveMachService::new(
            "com.apple.webprivacyd",
        )));
        let pasteboard_store = Arc::new(pasteboard::NativePasteboardStore::new());
        let pasted_svc = Arc::new(pasteboard::PasteboardDaemonService::with_store(
            "com.apple.pasteboard.pasted",
            Arc::clone(&pasteboard_store),
        ));
        bs.register_service(Arc::clone(&pasted_svc) as Arc<dyn SystemService>);
        bs.register_service(Arc::new(pasteboard::PasteboardDaemonService::with_store(
            "com.apple.UIKit.pasteboardd",
            Arc::clone(&pasteboard_store),
        )));
        bs.register_prefix_service("com.apple.pasteboard.", pasted_svc);
        let trustd_engine = Arc::new(trustd::NativeTrustdEngine::new());
        for svc in trustd::TRUSTD_SERVICE_NAMES {
            bs.register_service(Arc::new(trustd::TrustdService::with_engine(
                svc,
                Arc::clone(&trustd_engine),
            )));
        }
        for svc in network_config::NETWORK_CONFIG_SERVICE_NAMES {
            bs.register_service(Arc::new(network_config::NetworkConfigService::with_name(
                svc,
            )));
        }
        bs.register_service(Arc::new(urlsessiond::UrlSessionDaemonService::new()));
        bs.register_service(Arc::new(file_coordination::FileCoordinationService::new()));
        for svc in [
            "com.apple.assetsd",
            "com.apple.assetsd.changehub",
            "com.apple.photolibraryd",
            "com.apple.photos.service",
            "com.apple.usernotifications.usernotificationservice",
            "com.apple.usernotifications.listener",
            "com.apple.CoreAuthentication.daemon",
            "com.apple.CoreAuthentication.agent",
        ] {
            bs.register_service(Arc::new(KeepAliveMachService::new(svc)));
        }
    }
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
        assert!(bs.is_registered("com.apple.timed.xpc"));
        assert!(bs.is_registered("com.apple.logd"));
        assert!(bs.is_registered("com.apple.logd.events"));
        assert!(bs.is_registered("com.apple.distributed_notifications@Uv3"));
        assert!(bs.is_registered("com.apple.backboard.applicationstate"));
        assert!(bs.is_registered("com.apple.containermanagerd"));
        assert!(bs.is_registered("com.apple.lsd.mapdb"));
        assert!(bs.is_registered("com.apple.SecurityServer"));
        assert!(bs.is_registered("com.apple.securityd"));
        assert!(bs.is_registered("com.apple.securityd.general"));
        assert!(bs.is_registered("com.apple.secd"));
        assert!(bs.is_registered("com.apple.coreanimation.render-server"));
        assert!(bs.is_registered("com.apple.CARenderServer"));
        assert!(!bs.is_registered("com.apple.unknown.service"));
    }

    #[test]
    fn standalone_bootstrap_shares_keychain_and_populates_lsd_app_record() {
        let bs = default_bootstrap();
        let lsd = bs.launchservices().expect("standalone lsd registered");
        let dir = std::env::temp_dir().join(format!(
            "harmonios_lsd_app_{}.app",
            std::process::id()
        ));
        let _ = std::fs::create_dir_all(&dir);
        let mut dict = plist::Dictionary::new();
        dict.insert(
            "CFBundleIdentifier".to_string(),
            plist::Value::String("com.example.StandaloneTest".to_string()),
        );
        dict.insert(
            "CFBundleShortVersionString".to_string(),
            plist::Value::String("3.2.1".to_string()),
        );
        let mut url_type = plist::Dictionary::new();
        url_type.insert(
            "CFBundleURLSchemes".to_string(),
            plist::Value::Array(vec![plist::Value::String("myapp".to_string())]),
        );
        dict.insert(
            "CFBundleURLTypes".to_string(),
            plist::Value::Array(vec![plist::Value::Dictionary(url_type)]),
        );
        plist::to_file_xml(dir.join("Info.plist"), &plist::Value::Dictionary(dict)).unwrap();

        let exe_path = dir.join("StandaloneTest");
        let rec = populate_standalone_app_record(&bs, exe_path.to_str().unwrap())
            .expect("populated AppRecord");
        assert_eq!(rec.bundle_id, "com.example.StandaloneTest");
        assert_eq!(rec.version, "3.2.1");
        assert_eq!(rec.url_schemes, vec!["myapp".to_string()]);
        assert_eq!(
            lsd.lookup_bundle("com.example.StandaloneTest"),
            Some(rec)
        );
        assert!(lsd.can_open_url("myapp://launch"));

        // Verify shared NativeKeychainStore across securityd and secd.
        let sec = bs.get_service_by_name("com.apple.securityd").unwrap();
        let secd = bs.get_service_by_name("com.apple.secd").unwrap();
        let mut add_req = [0u8; 512];
        let mut b = crate::xpc::XpcReplyBuilder::new_simple(&mut add_req, 0x103).unwrap();
        b.put_string(b"op", b"add").unwrap();
        b.put_string(b"class", b"genp").unwrap();
        b.put_string(b"service", b"shared.test").unwrap();
        b.put_string(b"account", b"u1").unwrap();
        b.put_data(b"v_Data", b"tok123").unwrap();
        let add_len = b.finish().unwrap();
        let add_reply = sec
            .handle(&XpcMessage::from_slice(&add_req[24..add_len]))
            .expect("add reply");
        let add_root = crate::xpc::XpcDecoder::parse_root(&add_reply.raw[24..]).unwrap();
        assert_eq!(
            crate::xpc::XpcDecoder::int64(
                crate::xpc::XpcDecoder::dictionary_get(add_root, b"status").unwrap()
            ),
            Some(0)
        );

        let mut get_req = [0u8; 512];
        let mut gb = crate::xpc::XpcReplyBuilder::new_simple(&mut get_req, 0x103).unwrap();
        gb.put_string(b"op", b"copy_matching").unwrap();
        gb.put_string(b"class", b"genp").unwrap();
        gb.put_string(b"service", b"shared.test").unwrap();
        gb.put_string(b"account", b"u1").unwrap();
        let get_len = gb.finish().unwrap();
        let get_reply = secd
            .handle(&XpcMessage::from_slice(&get_req[24..get_len]))
            .expect("secd copy_matching reply");
        let get_root = crate::xpc::XpcDecoder::parse_root(&get_reply.raw[24..]).unwrap();
        assert_eq!(
            crate::xpc::XpcDecoder::data(
                crate::xpc::XpcDecoder::dictionary_get(get_root, b"v_Data").unwrap()
            ),
            Some(b"tok123".as_slice())
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn standalone_broker_services_return_structured_xpc_replies() {
        let bs = default_bootstrap();

        // Logd is enabled in standalone mode.
        assert!(bs.is_registered("com.apple.logd"));
        assert!(bs.is_registered("com.apple.logd.events"));

        // Verify all new broker services are registered and answer structured XPC requests.
        let cases: &[(&str, &str)] = &[
            ("com.apple.trustd", "trust_store_version"),
            ("com.apple.trustd.agent", "stats"),
            ("com.apple.SystemConfiguration.configd", "reachability"),
            ("com.apple.SystemConfiguration.DNSConfiguration", "dns"),
            ("com.apple.SystemConfiguration.NetworkInformation", "network_info"),
            ("com.apple.nehelper", "path_status"),
            ("com.apple.networkd", "path_status"),
            ("com.apple.mDNSResponder", "dns"),
            ("com.apple.dnssd.service", "dns"),
            ("com.apple.FileCoordination", "status"),
            ("com.apple.nsurlsessiond", "status"),
            ("com.apple.duetactivityscheduler", "scores"),
            ("com.apple.fontservicesd", "status"),
        ];

        for &(svc_name, op) in cases {
            let svc = bs
                .get_service_by_name(svc_name)
                .unwrap_or_else(|| panic!("service not registered: {svc_name}"));
            let mut req_buf = [0u8; 512];
            let mut rb = crate::xpc::XpcReplyBuilder::new_simple(&mut req_buf, 0x103).unwrap();
            rb.put_string(b"op", op.as_bytes()).unwrap();
            let req_len = rb.finish().unwrap();
            let reply = svc
                .handle(&XpcMessage::from_slice(&req_buf[24..req_len]))
                .unwrap_or_else(|| panic!("no reply from {svc_name}"));
            let root = crate::xpc::XpcDecoder::parse_root(&reply.raw[24..])
                .unwrap_or_else(|| panic!("invalid xpc reply from {svc_name}"));
            assert_eq!(
                crate::xpc::XpcDecoder::int64(
                    crate::xpc::XpcDecoder::dictionary_get(root, b"status")
                        .unwrap_or_else(|| panic!("missing status key from {svc_name}"))
                ),
                Some(0),
                "unexpected non-zero status from {svc_name}"
            );
        }
    }
}

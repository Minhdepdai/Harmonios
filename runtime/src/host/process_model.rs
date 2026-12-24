//! Trait-based process model separating virtual in-process execution from
//! real OS subprocess hosting.
//!
//! - [`InProcessHost`]: default zero-overhead single-process mode where guest
//!   services share `MachHub`'s in-memory port and bootstrap tables (compatible
//!   with HarmonyOS VPM).
//! - [`SubprocessHost`]: multi-process mode spawning isolated OS worker
//!   processes coordinated over [`IpcTransport`] (backed by `hub.sock` via
//!   [`crate::host::HubRelayClient`]).

use crate::host::hub_relay::{RelayedMachMsg, RelayedOol};
use crate::host::supervisor::{
    run_multi_process, ExecutionMode, MultiProcessConfig, ServiceSpec, SupervisorReport,
};
use std::sync::Arc;

/// Transport used by `MachHub` to coordinate services, Mach messages, and
/// scanout descriptors across isolated processes.
///
/// In [`ExecutionMode::SingleProcess`], `MachHub` leaves the installed
/// transport as `None` so local lookups and routing stay purely in memory with
/// zero serialization or socket overhead.
pub trait IpcTransport: Send + Sync {
    fn register_process(&self, pid: u32, name: &str) -> Result<(), String>;
    fn register_service(&self, pid: u32, service: &str, endpoint: &str) -> Result<(), String>;
    fn lookup_service(&self, service: &str) -> Result<Option<(u32, String)>, String>;
    fn send_mach_msg(
        &self,
        from_pid: u32,
        target_pid: u32,
        service: &str,
        msg_id: u32,
        bytes: Vec<u8>,
    ) -> Result<(), String>;
    fn send_mach_msg_with_ool(
        &self,
        from_pid: u32,
        target_pid: u32,
        service: &str,
        msg_id: u32,
        bytes: Vec<u8>,
        _ool_segments: Vec<RelayedOol>,
    ) -> Result<(), String> {
        self.send_mach_msg(from_pid, target_pid, service, msg_id, bytes)
    }
    fn poll_mach_msgs(&self, pid: u32, limit: usize) -> Result<Vec<RelayedMachMsg>, String>;
    fn publish_surface(
        &self,
        pid: u32,
        surface_id: u32,
        width: u32,
        height: u32,
        bytes_per_row: u32,
        backing_path: &str,
    ) -> Result<(), String>;
}

/// Strategy interface for launching and supervising guest services under a
/// chosen process isolation model.
pub trait ProcessHost {
    fn mode(&self) -> ExecutionMode;
    fn transport(&self) -> Option<Arc<dyn IpcTransport>>;
    fn run_services(&self, services: &[ServiceSpec]) -> Result<SupervisorReport, String>;
}

/// Virtual in-process host: services run as co-resident virtual processes
/// sharing `MachHub` in memory.
#[derive(Clone, Debug, Default)]
pub struct InProcessHost;

impl InProcessHost {
    pub fn new() -> Self {
        Self
    }
}

impl ProcessHost for InProcessHost {
    fn mode(&self) -> ExecutionMode {
        ExecutionMode::SingleProcess
    }

    fn transport(&self) -> Option<Arc<dyn IpcTransport>> {
        None
    }

    fn run_services(&self, services: &[ServiceSpec]) -> Result<SupervisorReport, String> {
        Ok(SupervisorReport {
            schema_version: 1,
            mode: ExecutionMode::SingleProcess,
            elapsed_ms: 0,
            total_traps: 0,
            total_tls_traps: 0,
            hub_processes: services.len(),
            hub_services: 0,
            hub_mach_msgs: 0,
            services: Vec::new(),
        })
    }
}

/// Isolated OS subprocess host coordinated over `hub.sock`.
#[derive(Clone, Debug)]
pub struct SubprocessHost {
    config: MultiProcessConfig,
}

impl SubprocessHost {
    pub fn new(config: MultiProcessConfig) -> Self {
        Self { config }
    }

    pub fn config(&self) -> &MultiProcessConfig {
        &self.config
    }
}

impl ProcessHost for SubprocessHost {
    fn mode(&self) -> ExecutionMode {
        ExecutionMode::MultiProcess
    }

    fn transport(&self) -> Option<Arc<dyn IpcTransport>> {
        let dir = self.config.ipc_dir.as_ref()?;
        Some(Arc::new(crate::host::hub_relay::HubRelayClient::new(
            dir.join("hub.sock"),
        )))
    }

    fn run_services(&self, services: &[ServiceSpec]) -> Result<SupervisorReport, String> {
        let mut cfg = self.config.clone();
        cfg.services = services.to_vec();
        run_multi_process(&cfg)
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::host::hub_relay::{HubRelayClient, HubRelayServer};
    use std::path::PathBuf;

    #[test]
    fn in_process_host_has_no_external_transport() {
        let host = InProcessHost::new();
        assert_eq!(host.mode(), ExecutionMode::SingleProcess);
        assert!(host.transport().is_none());
    }

    #[test]
    fn subprocess_host_exposes_hub_relay_transport() {
        let ipc_dir = std::env::temp_dir().join(format!("hm_pm_test_{}", std::process::id()));
        let sock = ipc_dir.join("hub.sock");
        let _server = HubRelayServer::start(&sock).expect("start relay");

        let cfg = MultiProcessConfig {
            emulator_bin: PathBuf::from("/bin/true"),
            cache: PathBuf::from("/dev/null"),
            cache_info: PathBuf::from("/dev/null"),
            rootfs: Vec::new(),
            ipc_dir: Some(ipc_dir.clone()),
            probe_4cc664: false,
            timeout_ms: 1000,
            services: Vec::new(),
        };
        let host = SubprocessHost::new(cfg);
        assert_eq!(host.mode(), ExecutionMode::MultiProcess);
        let transport: Arc<dyn IpcTransport> = host.transport().expect("hub transport");
        transport.register_process(2, "backboardd").unwrap();
        transport
            .register_service(2, "com.apple.backboard.display", "port:0x703")
            .unwrap();
        assert_eq!(
            transport.lookup_service("com.apple.backboard.display").unwrap(),
            Some((2, "port:0x703".into()))
        );
        // Verify HubRelayClient directly satisfies the same trait object boundary.
        let direct: Arc<dyn IpcTransport> = Arc::new(HubRelayClient::new(&sock));
        assert_eq!(
            direct.lookup_service("com.apple.backboard.display").unwrap(),
            Some((2, "port:0x703".into()))
        );
    }
}

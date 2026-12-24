//! Trait-based process model separating virtual in-process execution from
//! multi-process transport (ported from upstream `Harmonios` commit `70d9891`).

use std::sync::Arc;

#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum ExecutionMode {
    SingleProcess,
    MultiProcess,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RelayedMachMsg {
    pub from_pid: u32,
    pub target_pid: u32,
    pub service: String,
    pub msg_id: u32,
    pub bytes: Vec<u8>,
}

/// Transport used to coordinate services, Mach messages, and scanout descriptors.
///
/// In [`ExecutionMode::SingleProcess`], [`InProcessHost`] leaves the transport
/// as `None` so local lookups and routing stay purely in memory with zero
/// serialization or socket overhead.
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
    fn poll_mach_msgs(&self, pid: u32, limit: usize) -> Result<Vec<RelayedMachMsg>, String>;
}

/// Strategy interface for launching and supervising guest services under a
/// chosen process isolation model.
pub trait ProcessHost {
    fn mode(&self) -> ExecutionMode;
    fn transport(&self) -> Option<Arc<dyn IpcTransport>>;
}

/// Virtual in-process host: services run in-process sharing `BootstrapNamespace`
/// in memory (the default execution model for HarmoniosLite).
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
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn in_process_host_has_no_external_transport() {
        let host = InProcessHost::new();
        assert_eq!(host.mode(), ExecutionMode::SingleProcess);
        assert!(host.transport().is_none());
    }
}

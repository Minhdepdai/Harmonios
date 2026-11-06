use super::bootstrap::ServiceName;
use super::system_service::{MachServiceResult, SystemService};
use crate::darwin::Process;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

const MIG_BAD_ID: i32 = -304;
const NDR: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];

/// Minimal CoreAnimation Mach transport boundary, not a renderer.
#[derive(Debug, Default)]
pub struct CoreAnimationRenderService {
    port: AtomicU32,
}

impl CoreAnimationRenderService {
    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn word(bytes: &[u8], at: usize) -> Option<u32> {
        Some(u32::from_le_bytes(bytes.get(at..at + 4)?.try_into().ok()?))
    }

    fn log_async(process: &Process, id: u32, size: usize) {
        let Some(console) = process.console else {
            return;
        };
        let mut storage = [0u8; 96];
        let mut output = std::io::Cursor::new(&mut storage[..]);
        if write!(output, "CoreAnimation async Mach: id=0x{id:x} size={size}\n").is_err() {
            return;
        }
        let length = output.position() as usize;
        unsafe {
            console(process.host_context, 2, storage.as_ptr(), length);
        }
    }
}

impl SystemService for CoreAnimationRenderService {
    fn name(&self) -> &'static str {
        "com.apple.coreanimation.render-server"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = self.port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            process.bootstrap_namespace.bootstrap_register(
                ServiceName::from(self.name()), existing);
            process.bootstrap_namespace.bootstrap_register(
                ServiceName::from("com.apple.CARenderServer"), existing);
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self.port.compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire) {
            Ok(_) => {
                process.bootstrap_namespace.bootstrap_register(
                    ServiceName::from(self.name()), candidate);
                process.bootstrap_namespace.bootstrap_register(
                    ServiceName::from("com.apple.CARenderServer"), candidate);
                Some(candidate)
            }
            Err(existing) => {
                process.ports.discard_unpublished(candidate);
                if existing != 0 && process.ports.has_receive(existing) {
                    process.bootstrap_namespace.bootstrap_register(
                        ServiceName::from(self.name()), existing);
                    process.bootstrap_namespace.bootstrap_register(
                        ServiceName::from("com.apple.CARenderServer"), existing);
                    Some(existing)
                } else {
                    None
                }
            }
        }
    }

    fn handle_mach(
        &self,
        request: &[u8],
        remote_dest: u32,
        process: &Process,
        reply_buf: &mut [u8; 512],
    ) -> Option<MachServiceResult> {
        if self.port.load(Ordering::Acquire) != remote_dest || request.len() < 24 {
            return None;
        }
        let id = Self::word(request, 20)?;
        let reply_port = Self::word(request, 12)?;
        if reply_port == 0 {
            Self::log_async(process, id, request.len());
            // Transport acceptance only: no render success and no reply message.
            return Some(MachServiceResult::Accepted);
        }

        if let Some(console) = process.console {
            let mut storage = [0u8; 112];
            let mut output = std::io::Cursor::new(&mut storage[..]);
            if write!(output, "CoreAnimation sync Mach: id=0x{id:x} size={} -> MIG_BAD_ID\n", request.len()).is_ok() {
                let length = output.position() as usize;
                unsafe { console(process.host_context, 2, storage.as_ptr(), length); }
            }
        }
        // No render-server request IDs are implemented yet. Unknown synchronous
        // calls fail explicitly instead of receiving a blanket success reply.
        reply_buf.fill(0);
        Self::put(reply_buf, 0, 0x1200);
        Self::put(reply_buf, 4, 36);
        Self::put(reply_buf, 8, 0);
        Self::put(reply_buf, 12, reply_port);
        Self::put(reply_buf, 16, 0);
        Self::put(reply_buf, 20, id.wrapping_add(100));
        reply_buf[24..32].copy_from_slice(&NDR);
        Self::put(reply_buf, 32, MIG_BAD_ID as u32);
        Some(MachServiceResult::Reply(36))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn bootstrap_port_registers_render_server_aliases() {
        let process = Process::new(1, 0, 2);
        let service = CoreAnimationRenderService::default();
        let port = service.bootstrap_port(&process).unwrap();
        assert_eq!(process.bootstrap_namespace.bootstrap_look_up(
            &ServiceName::from("com.apple.coreanimation.render-server")), Some(port));
        assert_eq!(process.bootstrap_namespace.bootstrap_look_up(
            &ServiceName::from("com.apple.CARenderServer")), Some(port));
    }
}

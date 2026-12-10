use super::system_service::{MachServiceResult, SystemService};
use crate::darwin::Process;
use std::sync::atomic::Ordering;

#[derive(Debug, Default)]
pub struct NotificationCenterService;

// Apple Libnotify notify_ipc.defs, subsystem 1000.
const CHECK_IN: u32 = 1023;
const FILTERED_CHECK_IN: u32 = 1028;
const IPC_VERSION: u32 = 3;
const NDR: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];

impl SystemService for NotificationCenterService {
    fn name(&self) -> &'static str {
        "com.apple.system.notification_center"
    }

    fn bootstrap_port(&self, process: &Process) -> Option<u32> {
        let existing = process.notification_center_port.load(Ordering::Acquire);
        if existing != 0 && process.ports.has_receive(existing) {
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match process.notification_center_port.compare_exchange(
            0,
            candidate,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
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
        process: &Process,
        reply_buf: &mut [u8],
    ) -> Option<MachServiceResult> {
        if remote_dest == 0
            || process.notification_center_port.load(Ordering::Acquire) != remote_dest
        {
            return None;
        }
        use crate::darwin::abi::{KernReturn, MigReturn};
        use crate::darwin::xpc::{put, word};
        use crate::mig::PortDisposition;
        let reply_port = word(request, 12)?;
        if reply_port == 0 {
            return None;
        }
        let id = word(request, 20)?;
        let request_bits = word(request, 0)?;
        let disposition = match PortDisposition::from_raw((request_bits >> 8) & 0xff) {
            Some(PortDisposition::MoveSendOnce | PortDisposition::MakeSendOnce) => {
                PortDisposition::MoveSendOnce.raw()
            }
            Some(
                PortDisposition::MoveSend | PortDisposition::CopySend | PortDisposition::MakeSend,
            ) => PortDisposition::MoveSend.raw(),
            _ => return None,
        };
        let result = match id {
            CHECK_IN | FILTERED_CHECK_IN if request.len() == 24 && request_bits >> 31 == 0 => {
                KernReturn::Success.code() as i32
            }
            CHECK_IN | FILTERED_CHECK_IN => MigReturn::BadArguments.as_i32(),
            _ => MigReturn::BadId.as_i32(),
        };
        let length = if result == 0 { 48 } else { 36 };
        reply_buf.get_mut(..length)?.fill(0);
        put(reply_buf, 0, disposition << 8);
        put(reply_buf, 4, length as u32);
        put(reply_buf, 12, reply_port);
        put(reply_buf, 20, id.wrapping_add(100));
        reply_buf[24..32].copy_from_slice(&NDR);
        put(reply_buf, 32, result as u32);
        if result == 0 {
            put(reply_buf, 36, IPC_VERSION);
            // Libnotify only installs a process-exit watch for a nonzero
            // server PID. This endpoint has no independently running daemon.
            put(reply_buf, 40, 0);
        }
        Some(MachServiceResult::Reply(length))
    }
}

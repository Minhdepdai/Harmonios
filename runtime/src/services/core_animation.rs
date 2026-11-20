use super::system_service::{MachServiceResult, SystemService};
use crate::darwin::Process;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};

const MIG_BAD_ID: i32 = -303;
const MIG_BAD_ARGUMENTS: i32 = -304;
const CAS_GET_DISPLAYS: u32 = 0x9d27;
const CAS_DISPLAY_REPLY_SIZE: usize = 56;
const NDR: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
const DISPLAY_LIST: &[u8] = br#"<?xml version="1.0" encoding="UTF-8"?>
<plist version="1.0"><array><dict>
<key>kCADisplayName</key><string>Internal</string>
<key>kCADisplayDeviceName</key><string>Harmonios Host Display</string>
<key>kCADisplayId</key><integer>1</integer>
</dict></array></plist>"#;
const EMPTY_DISPLAY_LIST: &[u8] = b"<?xml version=\"1.0\"?><plist version=\"1.0\"><array/></plist>";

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
            return Some(existing);
        }
        let candidate = process.ports.construct(0x10).ok()?;
        match self.port.compare_exchange(0, candidate, Ordering::AcqRel, Ordering::Acquire) {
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
        if self.port.load(Ordering::Acquire) != remote_dest || request.len() < 24
            || reply_buf.len() < CAS_DISPLAY_REPLY_SIZE
        {
            return None;
        }
        let id = Self::word(request, 20)?;
        let reply_port = Self::word(request, 12)?;
        if reply_port == 0 {
            Self::log_async(process, id, request.len());
            // Transport acceptance only: no render success and no reply message.
            return Some(MachServiceResult::Accepted);
        }

        reply_buf.fill(0);
        let bits = Self::word(request, 0)?;
        let reply_bits = match (bits >> 8) & 0xff {
            18 | 21 => 18 << 8, // MOVE_SEND_ONCE or MAKE_SEND_ONCE delivers PORT_SEND_ONCE
            _ => 17 << 8,
        };
        Self::put(reply_buf, 0, reply_bits);
        Self::put(reply_buf, 12, reply_port);
        Self::put(reply_buf, 20, id.wrapping_add(100));

        let status = if id == CAS_GET_DISPLAYS {
            if bits & 0x8000_0000 == 0 && request.len() == 36 {
                if Self::word(request, 32)? == 0 {
                    // QuartzCore decodes a CF property list after receiving the
                    // OOL bytes. The display id is local to this render service.
                    let displays = if process.display_width != 0 && process.display_height != 0 {
                        DISPLAY_LIST
                    } else {
                        EMPTY_DISPLAY_LIST
                    };
                    Self::put(reply_buf, 0, 0x8000_0000 | reply_bits);
                    Self::put(reply_buf, 4, CAS_DISPLAY_REPLY_SIZE as u32);
                    Self::put(reply_buf, 24, 1);
                    reply_buf[36] = 1; // deallocate
                    reply_buf[37] = 1; // MACH_MSG_VIRTUAL_COPY
                    reply_buf[39] = 1; // MACH_MSG_OOL_DESCRIPTOR
                    Self::put(reply_buf, 40, displays.len() as u32);
                    reply_buf[44..52].copy_from_slice(&NDR);
                    Self::put(reply_buf, 52, displays.len() as u32);
                    return Some(MachServiceResult::ReplyWithOutOfLine(
                        CAS_DISPLAY_REPLY_SIZE,
                        displays,
                    ));
                }
                5 // KERN_FAILURE for unsupported options
            } else {
                MIG_BAD_ARGUMENTS
            }
        } else {
            MIG_BAD_ID
        };
        if let Some(console) = process.console {
            let mut storage = [0u8; 112];
            let mut output = std::io::Cursor::new(&mut storage[..]);
            if write!(output, "CoreAnimation sync Mach: id=0x{id:x} size={} status={status}\n", request.len()).is_ok() {
                let length = output.position() as usize;
                unsafe { console(process.host_context, 2, storage.as_ptr(), length); }
            }
        }
        Self::put(reply_buf, 4, 36);
        reply_buf[24..32].copy_from_slice(&NDR);
        Self::put(reply_buf, 32, status as u32);
        Some(MachServiceResult::Reply(36))
    }
}

use super::system_service::{MachServiceResult, SystemService};
use crate::darwin::Process;
use std::io::Write;
use std::sync::atomic::{AtomicU32, Ordering};
use std::sync::Mutex;

const MIG_BAD_ID: i32 = -304;
const NDR: [u8; 8] = [0, 0, 0, 0, 1, 0, 0, 0];
const GET_DISPLAYS_REQUEST_ID: u32 = 0x9d27;
const GET_DISPLAYS_REPLY_ID: u32 = 0x9d8b;
const GET_DISPLAY_INFO_REQUEST_ID: u32 = 0x9d28;
const GET_DISPLAY_INFO_REPLY_ID: u32 = 0x9d8c;
const DISPLAY_INFO_REPLY_SIZE: usize = 540;
const DISPLAY_MODE_OFFSET: usize = 128;
const DISPLAY_PER_MODE_OFFSET: usize = 160;
const DISPLAY_SYSTEM_IDS_OFFSET: usize = 192;
const DISPLAY_MODE_SIZE: u32 = 8;
const DISPLAY_PER_MODE_SIZE: u32 = 24;
const DISPLAY_REFRESH_RATE_HZ: u32 = 60;
const DISPLAY_SYSTEM_IDS_PLIST: &[u8] = &[
    0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0xa1, 0x01, 0x58, 0x49,
    0x6e, 0x74, 0x65, 0x72, 0x6e, 0x61, 0x6c, 0x08, 0x0a, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x02, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x13,
];
const DISPLAY_PLIST: &[u8] = &[
    0x62, 0x70, 0x6c, 0x69, 0x73, 0x74, 0x30, 0x30, 0xa1, 0x01, 0xd3, 0x02, 0x03, 0x04, 0x05, 0x06,
    0x07, 0x5f, 0x10, 0x14, 0x6b, 0x43, 0x41, 0x44, 0x69, 0x73, 0x70, 0x6c, 0x61, 0x79, 0x44, 0x65,
    0x76, 0x69, 0x63, 0x65, 0x4e, 0x61, 0x6d, 0x65, 0x5c, 0x6b, 0x43, 0x41, 0x44, 0x69, 0x73, 0x70,
    0x6c, 0x61, 0x79, 0x49, 0x64, 0x5e, 0x6b, 0x43, 0x41, 0x44, 0x69, 0x73, 0x70, 0x6c, 0x61, 0x79,
    0x4e, 0x61, 0x6d, 0x65, 0x58, 0x49, 0x6e, 0x74, 0x65, 0x72, 0x6e, 0x61, 0x6c, 0x10, 0x01, 0x53,
    0x4c, 0x43, 0x44, 0x08, 0x0a, 0x11, 0x28, 0x35, 0x44, 0x4d, 0x4f, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x01, 0x01, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08, 0x00, 0x00, 0x00, 0x00, 0x00,
    0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x53,
];

#[repr(align(16384))]
#[derive(Debug)]
struct DisplayPlistStorage([u8; 512]);

impl Default for DisplayPlistStorage {
    fn default() -> Self {
        Self([0; 512])
    }
}

/// Minimal CoreAnimation Mach transport boundary, not a renderer.
#[derive(Debug, Default)]
pub struct CoreAnimationRenderService {
    port: AtomicU32,
    display_notification_port: AtomicU32,
    display_plist: Mutex<DisplayPlistStorage>,
}

impl CoreAnimationRenderService {
    fn put(bytes: &mut [u8], at: usize, value: u32) {
        bytes[at..at + 4].copy_from_slice(&value.to_le_bytes());
    }

    fn put64(bytes: &mut [u8], at: usize, value: u64) {
        bytes[at..at + 8].copy_from_slice(&value.to_le_bytes());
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

        if id == GET_DISPLAYS_REQUEST_ID {
            let mut plist = self.display_plist.lock().unwrap_or_else(|error| error.into_inner());
            if plist.0[0] == 0 {
                plist.0[..DISPLAY_PLIST.len()].copy_from_slice(DISPLAY_PLIST);
            }
            let address = plist.0.as_ptr() as u64;
            let size = DISPLAY_PLIST.len() as u32;
            drop(plist);

            reply_buf.fill(0);
            Self::put(reply_buf, 0, 0x8000_0000);
            Self::put(reply_buf, 4, 56);
            Self::put(reply_buf, 8, 0);
            Self::put(reply_buf, 12, reply_port);
            Self::put(reply_buf, 16, 0);
            Self::put(reply_buf, 20, GET_DISPLAYS_REPLY_ID);
            Self::put(reply_buf, 24, 1);
            Self::put64(reply_buf, 28, address);
            Self::put(reply_buf, 36, 0x0100_0101);
            Self::put(reply_buf, 40, size);
            reply_buf[44..52].copy_from_slice(&NDR);
            Self::put(reply_buf, 52, size);
            if let Some(console) = process.console {
                let mut storage = [0u8; 112];
                let mut output = std::io::Cursor::new(&mut storage[..]);
                if write!(output, "CoreAnimation displays: address=0x{address:x} size={size}\n").is_ok() {
                    let length = output.position() as usize;
                    unsafe { console(process.host_context, 2, storage.as_ptr(), length); }
                }
            }
            return Some(MachServiceResult::Reply(56));
        }

        if id == GET_DISPLAY_INFO_REQUEST_ID {
            if reply_buf.len() < DISPLAY_INFO_REPLY_SIZE {
                return None;
            }
            let existing = self.display_notification_port.load(Ordering::Acquire);
            let notification_port = if existing != 0 && process.ports.has_receive(existing) {
                existing
            } else {
                let candidate = process.ports.construct(0x10).ok()?;
                match self.display_notification_port.compare_exchange(
                    0,
                    candidate,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                ) {
                    Ok(_) => candidate,
                    Err(existing) => {
                        process.ports.discard_unpublished(candidate);
                        if existing != 0 && process.ports.has_receive(existing) {
                            existing
                        } else {
                            return None;
                        }
                    }
                }
            };
            let mut storage = self.display_plist.lock().unwrap_or_else(|error| error.into_inner());
            let mode = 1272u64 | (2860u64 << 14) | 0x1080_0000_0000_0000;
            Self::put64(&mut storage.0, DISPLAY_MODE_OFFSET, mode);
            Self::put64(&mut storage.0, DISPLAY_PER_MODE_OFFSET, f64::from(DISPLAY_REFRESH_RATE_HZ).to_bits());
            Self::put64(&mut storage.0, DISPLAY_PER_MODE_OFFSET + 8, 2.0f64.to_bits());
            // CADisplayMode reads the refresh rate from the last word of
            // PerModeInfo as an unsigned 16.16 fixed-point value.
            Self::put64(&mut storage.0, DISPLAY_PER_MODE_OFFSET + 16, u64::from(DISPLAY_REFRESH_RATE_HZ) << 16);
            storage.0[DISPLAY_SYSTEM_IDS_OFFSET..DISPLAY_SYSTEM_IDS_OFFSET + DISPLAY_SYSTEM_IDS_PLIST.len()]
                .copy_from_slice(DISPLAY_SYSTEM_IDS_PLIST);
            let base = storage.0.as_ptr() as u64;
            let mode_address = base + DISPLAY_MODE_OFFSET as u64;
            let per_mode_address = base + DISPLAY_PER_MODE_OFFSET as u64;
            let system_ids_address = base + DISPLAY_SYSTEM_IDS_OFFSET as u64;
            drop(storage);

            reply_buf.fill(0);
            Self::put(reply_buf, 0, 0x8000_0000);
            Self::put(reply_buf, 4, DISPLAY_INFO_REPLY_SIZE as u32);
            Self::put(reply_buf, 8, 0);
            Self::put(reply_buf, 12, reply_port);
            Self::put(reply_buf, 16, 0);
            Self::put(reply_buf, 20, GET_DISPLAY_INFO_REPLY_ID);
            Self::put(reply_buf, 24, 6);
            Self::put64(reply_buf, 28, mode_address);
            Self::put(reply_buf, 36, 0x0100_0101);
            Self::put(reply_buf, 40, DISPLAY_MODE_SIZE);
            Self::put(reply_buf, 52, 0x0100_0101);
            Self::put64(reply_buf, 60, mode_address);
            Self::put(reply_buf, 68, 0x0100_0101);
            Self::put(reply_buf, 72, DISPLAY_MODE_SIZE);
            Self::put64(reply_buf, 76, per_mode_address);
            Self::put(reply_buf, 84, 0x0100_0101);
            Self::put(reply_buf, 88, DISPLAY_PER_MODE_SIZE);
            Self::put(reply_buf, 92, notification_port);
            Self::put(reply_buf, 100, 0x0011_0001);
            Self::put64(reply_buf, 104, system_ids_address);
            Self::put(reply_buf, 112, 0x0100_0101);
            Self::put(reply_buf, 116, DISPLAY_SYSTEM_IDS_PLIST.len() as u32);
            reply_buf[120..128].copy_from_slice(&NDR);
            Self::put(reply_buf, 128, 1272);
            Self::put(reply_buf, 132, 2860);
            Self::put(reply_buf, 140, 4);
            reply_buf[144..148].copy_from_slice(b"LCD\0");
            Self::put(reply_buf, 152, 9);
            reply_buf[156..165].copy_from_slice(b"Internal\0");
            Self::put(reply_buf, 172, 4);
            reply_buf[176..180].copy_from_slice(b"LCD\0");
            // CASGetDisplayInfo checks these inline byte counts against the
            // corresponding out-of-line descriptors before decoding any fields.
            Self::put(reply_buf, 180, DISPLAY_MODE_SIZE);
            Self::put(reply_buf, 188, DISPLAY_MODE_SIZE);
            Self::put(reply_buf, 192, 1);
            Self::put(reply_buf, 196, 1);
            Self::put(reply_buf, 204, 8);
            Self::put(reply_buf, 228, 1);
            Self::put64(reply_buf, 232, mode);
            Self::put(reply_buf, 316, 1);
            Self::put(reply_buf, 320, DISPLAY_PER_MODE_SIZE);
            Self::put(reply_buf, 324, 1);
            Self::put(reply_buf, 348, 1);
            Self::put(reply_buf, 360, 1272);
            Self::put(reply_buf, 368, 2860);
            Self::put(reply_buf, 376, 1);
            Self::put(reply_buf, 384, 4);
            Self::put(reply_buf, 388, 9);
            Self::put64(reply_buf, 404, 1);
            Self::put64(reply_buf, 428, mode_address);
            Self::put(reply_buf, 536, DISPLAY_SYSTEM_IDS_PLIST.len() as u32);
            if let Some(console) = process.console {
                let mut output_storage = [0u8; 112];
                let mut output = std::io::Cursor::new(&mut output_storage[..]);
                if write!(output, "CoreAnimation display info: 1272x2860 port=0x{notification_port:x}\n").is_ok() {
                    let length = output.position() as usize;
                    unsafe { console(process.host_context, 2, output_storage.as_ptr(), length); }
                }
            }
            return Some(MachServiceResult::Reply(DISPLAY_INFO_REPLY_SIZE));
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
    fn display_query_returns_one_persistent_lcd_descriptor() {
        let process = Process::new(42, 1, 99);
        let service = CoreAnimationRenderService::default();
        let port = service.bootstrap_port(&process).unwrap();
        let reply_port = process.ports.construct(0x10).unwrap();
        let mut request = [0u8; 36];
        CoreAnimationRenderService::put(&mut request, 12, reply_port);
        CoreAnimationRenderService::put(&mut request, 20, GET_DISPLAYS_REQUEST_ID);
        let mut reply = [0u8; 512];

        assert_eq!(
            service.handle_mach(&request, port, &process, &mut reply),
            Some(MachServiceResult::Reply(56))
        );
        assert_eq!(CoreAnimationRenderService::word(&reply, 0), Some(0x8000_0000));
        assert_eq!(CoreAnimationRenderService::word(&reply, 4), Some(56));
        assert_eq!(CoreAnimationRenderService::word(&reply, 12), Some(reply_port));
        assert_eq!(CoreAnimationRenderService::word(&reply, 20), Some(GET_DISPLAYS_REPLY_ID));
        assert_eq!(CoreAnimationRenderService::word(&reply, 24), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 36), Some(0x0100_0101));
        let address = u64::from_le_bytes(reply[28..36].try_into().unwrap());
        assert_eq!(address & 0x3fff, 0);
        let size = CoreAnimationRenderService::word(&reply, 40).unwrap() as usize;
        assert_eq!(&reply[44..52], &NDR);
        assert_eq!(reply[39], 1);
        assert_eq!(CoreAnimationRenderService::word(&reply, 52), Some(size as u32));
        let plist = unsafe { std::slice::from_raw_parts(address as *const u8, size) };
        assert_eq!(plist, DISPLAY_PLIST);
        assert_eq!(plist.len(), 123);
        assert_eq!(
            &plist[plist.len() - 32..],
            &[
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x01, 0x01,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x08,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00,
                0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x00, 0x53,
            ]
        );
        assert!(plist.windows(b"kCADisplayId".len()).any(|window| window == b"kCADisplayId"));
    }

    #[test]
    fn display_info_query_returns_one_mode_and_notification_port() {
        let process = Process::new(42, 1, 99);
        let service = CoreAnimationRenderService::default();
        let port = service.bootstrap_port(&process).unwrap();
        let reply_port = process.ports.construct(0x10).unwrap();
        let mut request = [0u8; 36];
        CoreAnimationRenderService::put(&mut request, 12, reply_port);
        CoreAnimationRenderService::put(&mut request, 20, GET_DISPLAY_INFO_REQUEST_ID);
        CoreAnimationRenderService::put(&mut request, 32, 1);
        let mut reply = [0u8; 2048];

        assert_eq!(
            service.handle_mach(&request, port, &process, &mut reply),
            Some(MachServiceResult::Reply(DISPLAY_INFO_REPLY_SIZE))
        );
        assert_eq!(CoreAnimationRenderService::word(&reply, 4), Some(540));
        assert_eq!(CoreAnimationRenderService::word(&reply, 20), Some(GET_DISPLAY_INFO_REPLY_ID));
        assert_eq!(CoreAnimationRenderService::word(&reply, 24), Some(6));
        assert_eq!(reply[39], 1);
        assert_eq!(reply[55], 1);
        assert_eq!(reply[71], 1);
        assert_eq!(reply[87], 1);
        assert_eq!(u16::from_le_bytes(reply[102..104].try_into().unwrap()), 0x0011);
        assert_eq!(reply[115], 1);
        assert_eq!(&reply[120..128], &NDR);
        assert_eq!(CoreAnimationRenderService::word(&reply, 128), Some(1272));
        assert_eq!(CoreAnimationRenderService::word(&reply, 132), Some(2860));
        assert_eq!(&reply[144..148], b"LCD\0");
        assert_eq!(&reply[156..165], b"Internal\0");
        assert_eq!(&reply[176..180], b"LCD\0");
        assert_eq!(CoreAnimationRenderService::word(&reply, 40), Some(8));
        for (descriptor, inline_count) in [(40, 180), (56, 184), (72, 188), (88, 320), (116, 536)] {
            assert_eq!(
                CoreAnimationRenderService::word(&reply, descriptor),
                CoreAnimationRenderService::word(&reply, inline_count)
            );
        }
        assert_eq!(CoreAnimationRenderService::word(&reply, 196), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 204), Some(8));
        assert_eq!(CoreAnimationRenderService::word(&reply, 228), Some(1));
        assert_eq!(
            u64::from_le_bytes(reply[232..240].try_into().unwrap()),
            1272 | (2860 << 14) | 0x1080_0000_0000_0000
        );
        assert_eq!(CoreAnimationRenderService::word(&reply, 88), Some(24));
        assert_eq!(CoreAnimationRenderService::word(&reply, 192), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 324), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 348), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 360), Some(1272));
        assert_eq!(CoreAnimationRenderService::word(&reply, 368), Some(2860));
        assert_eq!(CoreAnimationRenderService::word(&reply, 376), Some(1));
        assert_eq!(CoreAnimationRenderService::word(&reply, 384), Some(4));
        assert_eq!(CoreAnimationRenderService::word(&reply, 388), Some(9));
        let notification_port = CoreAnimationRenderService::word(&reply, 92).unwrap();
        assert!(process.ports.has_receive(notification_port));
        let mode_address = u64::from_le_bytes(reply[28..36].try_into().unwrap());
        assert_eq!(u64::from_le_bytes(reply[44..52].try_into().unwrap()), 0);
        assert_eq!(u64::from_le_bytes(reply[60..68].try_into().unwrap()), mode_address);
        assert_eq!(CoreAnimationRenderService::word(&reply, 72), Some(8));
        assert_eq!(CoreAnimationRenderService::word(&reply, 404), Some(1));
        assert_eq!(u64::from_le_bytes(reply[428..436].try_into().unwrap()), mode_address);
        assert_eq!(CoreAnimationRenderService::word(&reply, 184), Some(0));
        let mode = unsafe { (mode_address as *const u64).read() };
        assert_eq!(mode & 0x3fff, 1272);
        assert_eq!((mode >> 14) & 0x3fff, 2860);
        assert_eq!(mode & !0xfffffff, 0x1080_0000_0000_0000);
        let per_mode_address = u64::from_le_bytes(reply[76..84].try_into().unwrap());
        assert_eq!(CoreAnimationRenderService::word(&reply, 316), Some(1));
        assert_eq!(u64::from_le_bytes(reply[396..404].try_into().unwrap()), 0);
        assert_eq!(CoreAnimationRenderService::word(&reply, 332), Some(0));
        let refresh_rate = unsafe { (per_mode_address as *const f64).read() };
        assert_eq!(refresh_rate, 60.0);
        let scale = unsafe { ((per_mode_address + 8) as *const f64).read() };
        assert_eq!(scale, 2.0);
        let fixed_point_refresh_rate = unsafe { ((per_mode_address + 16) as *const u64).read() };
        assert_eq!(fixed_point_refresh_rate, 60 << 16);
        let system_ids_address = u64::from_le_bytes(reply[104..112].try_into().unwrap());
        assert_eq!(CoreAnimationRenderService::word(&reply, 116), Some(DISPLAY_SYSTEM_IDS_PLIST.len() as u32));
        assert_eq!(CoreAnimationRenderService::word(&reply, 536), Some(DISPLAY_SYSTEM_IDS_PLIST.len() as u32));
        let system_ids = unsafe { std::slice::from_raw_parts(system_ids_address as *const u8, DISPLAY_SYSTEM_IDS_PLIST.len()) };
        assert_eq!(system_ids, DISPLAY_SYSTEM_IDS_PLIST);
    }
}

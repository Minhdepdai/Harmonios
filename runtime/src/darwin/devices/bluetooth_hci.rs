//! Virtual H4 HCI controller for iOS `/usr/sbin/bluetoothd` (`VIRT` transport).
//!
//! Clean-room Rust port inspired by `external_refs/iDroid/kernel/bluetooth.cpp`:
//! - Injected via `BT_HCI_TRANSPORT=VIRT:VIRT:/dev/harmonios-hci`.
//! - `native/platform/guest_files.cpp` intercepts `/dev/harmonios-hci-in` (commands)
//!   and `/dev/harmonios-hci-out` (events) and routes them to `hm_bt_hci_open_endpoint`.
//! - HarmonyOS `@kit.ConnectivityKit` (`ble.startBLEScan` and
//!   `connection.startBluetoothDiscovery`) feeds discovered BLE advertisements and
//!   Classic devices over N-API; the controller encodes standard Bluetooth Core
//!   Vol 4 Part E HCI events back to `bluetoothd`.

use std::sync::atomic::{AtomicBool, AtomicU32, Ordering};
use std::sync::{Mutex, OnceLock};
use std::time::{Duration, Instant};

pub const BT_TRANSPORT_ENV: &str = "BT_HCI_TRANSPORT=VIRT:VIRT:/dev/harmonios-hci";
pub const BT_COMMANDS_PATH: &str = "/dev/harmonios-hci-in";
pub const BT_EVENTS_PATH: &str = "/dev/harmonios-hci-out";

const MAX_PENDING_EVENTS: usize = 128;

/// Live scan-demand bits exported to ArkTS (`hm_bt_scan_want_state()`):
/// - bit 0 (`1`): LE scanning active
/// - bit 1 (`2`): Classic inquiry active
static SCAN_WANT_BITS: AtomicU32 = AtomicU32::new(0);
static ENABLED: AtomicBool = AtomicBool::new(true);

pub fn is_enabled() -> bool {
    ENABLED.load(Ordering::Relaxed)
}

pub fn scan_want_state() -> u32 {
    SCAN_WANT_BITS.load(Ordering::Acquire)
}

/// Outbound H4 event queue pushed by ArkTS scan callbacks to the active HCI worker.
static EVENT_QUEUE: OnceLock<Mutex<std::collections::VecDeque<Vec<u8>>>> = OnceLock::new();
static SNAPSHOT_INQUIRY_MODE: AtomicU32 = AtomicU32::new(2);
static SNAPSHOT_INQUIRY_ACTIVE: AtomicBool = AtomicBool::new(false);
static SNAPSHOT_LE_ACTIVE: AtomicBool = AtomicBool::new(false);

fn event_queue() -> &'static Mutex<std::collections::VecDeque<Vec<u8>>> {
    EVENT_QUEUE.get_or_init(|| Mutex::new(std::collections::VecDeque::with_capacity(32)))
}

fn push_queued_event(bytes: Vec<u8>) {
    if bytes.is_empty() {
        return;
    }
    let mut q = event_queue().lock().unwrap_or_else(|e| e.into_inner());
    if q.len() >= MAX_PENDING_EVENTS {
        let _ = q.pop_front();
    }
    q.push_back(bytes);
}

fn pop_queued_event() -> Option<Vec<u8>> {
    let mut q = event_queue().lock().unwrap_or_else(|e| e.into_inner());
    q.pop_front()
}

/// Split one combined AD+SCAN_RSP buffer at AD structure boundaries into standard
/// HCI LE Advertising Report events (`0x04, 0x3e, ..., subevent=0x02`).
pub fn encode_le_advertisement(
    addr_be: &[u8; 6],
    addr_type: u8,
    connectable: bool,
    rssi: i8,
    raw: &[u8],
) -> Vec<Vec<u8>> {
    if addr_type > 1 || raw.len() > 62 {
        return Vec::new();
    }
    if rssi < -127 || (rssi > 20 && rssi != 127) {
        return Vec::new();
    }
    let mut out = Vec::new();
    let mut pos = 0usize;
    let end = raw.len();
    for part in 0..2 {
        let start = pos;
        while pos < end && raw[pos] != 0 {
            let field = 1usize + raw[pos] as usize;
            if field > 31 || field > end - pos {
                return Vec::new();
            }
            if (pos - start) + field > 31 {
                break;
            }
            pos += field;
        }
        let size = pos - start;
        if part == 0 && end - start > 31 && pos < end && raw[pos] == 0 {
            if raw[pos..start + 31].iter().all(|&b| b == 0) {
                pos = start + 31;
            }
        }
        let has_rsp = pos < end && raw[pos] != 0;
        if size == 0 && !has_rsp {
            break;
        }
        if part == 1 && has_rsp {
            return Vec::new();
        }
        let evt_type = if part == 1 {
            4u8 // SCAN_RSP
        } else if connectable {
            0u8 // ADV_IND
        } else if has_rsp {
            2u8 // ADV_SCAN_IND
        } else {
            3u8 // ADV_NONCONN_IND
        };
        let mut ev = vec![0u8; 15 + size];
        ev[0] = 4;
        ev[1] = 0x3e;
        ev[2] = (12 + size) as u8;
        ev[3] = 2; // LE Advertising Report subevent
        ev[4] = 1; // num reports
        ev[5] = evt_type;
        ev[6] = addr_type;
        for i in 0..6 {
            ev[7 + i] = addr_be[5 - i]; // HCI little-endian BD_ADDR
        }
        ev[13] = size as u8;
        if size > 0 {
            ev[14..14 + size].copy_from_slice(&raw[start..start + size]);
        }
        ev[14 + size] = rssi as u8;
        out.push(ev);
        if !has_rsp {
            break;
        }
    }
    out
}

/// Encode Classic Inquiry Result (`0x02`), Inquiry Result with RSSI (`0x22`),
/// or Extended Inquiry Result (`0x2f`) matching Bluetooth Core Vol 4 E.
pub fn encode_inquiry_result(
    mode: u8,
    addr_be: &[u8; 6],
    cod: [u8; 3],
    rssi: i8,
    name: &[u8],
) -> Option<Vec<u8>> {
    if name.is_empty() || name.len() > 248 {
        return None;
    }
    if addr_be.iter().all(|&b| b == 0) || addr_be.iter().all(|&b| b == 0xff) {
        return None;
    }
    if rssi < -127 || rssi > 20 {
        return None;
    }
    let param_len: usize = if mode == 2 { 255 } else { 15 };
    let mut out = vec![0u8; 3 + param_len];
    out[0] = 4;
    out[1] = match mode {
        2 => 0x2f,
        1 => 0x22,
        _ => 0x02,
    };
    out[2] = param_len as u8;
    out[3] = 1; // num responses
    for i in 0..6 {
        out[4 + i] = addr_be[5 - i]; // HCI little-endian BD_ADDR
    }
    out[10] = 1; // page scan repetition mode R1
    let cod_off = if mode != 0 { 12 } else { 13 };
    out[cod_off..cod_off + 3].copy_from_slice(&cod);
    if mode != 0 {
        out[17] = rssi as u8;
    }
    if mode == 2 {
        let mut nlen = name.len();
        if nlen > 238 {
            nlen = 238;
            while nlen > 0 && (name[nlen] & 0xc0) == 0x80 {
                nlen -= 1;
            }
            if nlen == 0 {
                return None;
            }
        }
        out[18] = (1 + nlen) as u8;
        out[19] = if nlen == name.len() { 9 } else { 8 }; // complete / shortened local name
        out[20..20 + nlen].copy_from_slice(&name[..nlen]);
    }
    Some(out)
}

/// Virtual Bluetooth controller state machine.
pub struct Controller {
    pub address: [u8; 6],
    pub name: [u8; 248],
    pub device_class: [u8; 3],
    pub eir: [u8; 241],
    pub inquiry_mode: u8,
    pub pairing: u8,
    pub page_scan: u8,
    pub le_host: u8,
    pub remaining: u8,
    pub inquiry_complete: bool,
    pub results: [bool; 3],
    pub scanning: bool,
    pub meta_events: bool,
    pub reports: bool,
    pub listed: bool,
    pub filter: [u8; 7],
    pub inquiry_deadline: Option<Instant>,
}

impl Default for Controller {
    fn default() -> Self {
        Self {
            address: [2, 0, 0, 0x7a, 0xd2, 2],
            name: [0; 248],
            device_class: [0; 3],
            eir: [0; 241],
            inquiry_mode: 0,
            pairing: 0,
            page_scan: 0,
            le_host: 0,
            remaining: 0,
            inquiry_complete: true,
            results: [true, true, false],
            scanning: false,
            meta_events: false,
            reports: false,
            listed: false,
            filter: [0; 7],
            inquiry_deadline: None,
        }
    }
}

impl Controller {
    pub fn discovering(&self) -> bool {
        self.scanning && self.meta_events && self.reports
    }

    pub fn inquiring(&self) -> bool {
        self.inquiry_deadline.is_some() && self.results[usize::from(self.inquiry_mode.min(2))]
    }

    pub fn handle_command(&mut self, opcode: u16, p: &[u8]) -> Option<Vec<u8>> {
        if opcode == 0x0c35 {
            // Host Number Of Completed Packets has no event reply.
            return None;
        }
        let mut ev = vec![0u8; 258];
        ev[0] = 4;
        ev[1] = 0x0e; // Command Complete
        ev[2] = 4;
        ev[3] = 1; // num HCI command packets
        ev[4] = opcode as u8;
        ev[5] = (opcode >> 8) as u8;
        ev[6] = 0; // status OK
        let n = p.len();

        let mut err = |code: u8| {
            ev[6] = code;
        };

        match opcode {
            0x0c03 => {
                // Reset retains controller BD_ADDR.
                if n != 0 {
                    err(0x12);
                } else {
                    let addr = self.address;
                    *self = Self::default();
                    self.address = addr;
                }
            }
            0x1001 => {
                // Local Version Information
                if n != 0 {
                    err(0x12);
                } else {
                    const VER: [u8; 8] = [9, 0, 0, 9, 15, 0, 0, 0];
                    ev[7..15].copy_from_slice(&VER);
                    ev[2] += 8;
                }
            }
            0x1002 => {
                // Supported Commands (64-byte mask matching iDroid)
                if n != 0 {
                    err(0x12);
                } else {
                    let d = &mut ev[7..71];
                    d[0] = 0xb3;
                    d[1] = 0xcf;
                    d[2] = 0xa9;
                    d[4] = 0x80;
                    d[5] = 0xc4;
                    d[7] = 0xc3;
                    d[9] = 0x33;
                    d[10] = 0x60;
                    d[11] = 0x02;
                    d[12] = 0xc0;
                    d[14] = 0xe8;
                    d[15] = 0x02;
                    d[17] = 0x63;
                    d[18] = 0x88;
                    d[19] = 0x03;
                    d[20] = 0x18;
                    d[24] = 0x40;
                    d[25] = 0x17;
                    d[26] = 0xec;
                    d[27] = 0xa3;
                    d[28] = 0x08;
                    d[37] = 0x80;
                    ev[2] += 64;
                }
            }
            0x1003 | 0x1004 => {
                let extended = opcode == 0x1004;
                if n != usize::from(extended) {
                    err(0x12);
                } else {
                    let page = if extended { p[0] } else { 0 };
                    if page > 2 {
                        err(0x12);
                    } else {
                        let mut off = 7usize;
                        if extended {
                            ev[off] = page;
                            ev[off + 1] = 2;
                            off += 2;
                            ev[2] += 2;
                        }
                        if page == 0 {
                            ev[off] = 0x04;
                            ev[off + 3] = 0x40;
                            ev[off + 4] = 0x40;
                            ev[off + 6] = 0x09;
                            ev[off + 7] = 0x80;
                        } else if page == 1 {
                            ev[off] = self.pairing | self.le_host;
                        }
                        ev[2] += 8;
                    }
                }
            }
            0x1005 | 0x2002 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7] = 251;
                    ev[7 + if opcode == 0x1005 { 3 } else { 2 }] = 4;
                    ev[2] += if opcode == 0x1005 { 7 } else { 3 };
                }
            }
            0x1009 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7..13].copy_from_slice(&self.address);
                    ev[2] += 6;
                }
            }
            0x0c01 => {
                if n != 8 {
                    err(0x12);
                } else {
                    self.inquiry_complete = (p[0] & 1) != 0;
                    self.results[0] = (p[0] & 2) != 0;
                    self.results[1] = (p[4] & 2) != 0;
                    self.results[2] = (p[5] & 0x40) != 0;
                    self.meta_events = (p[7] & 0x20) != 0;
                }
            }
            0x2001 => {
                if n != 8 {
                    err(0x12);
                } else {
                    self.reports = (p[0] & 2) != 0;
                }
            }
            0x0c13 => {
                if n != 248 {
                    err(0x12);
                } else {
                    self.name.copy_from_slice(p);
                }
            }
            0x0c14 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7..255].copy_from_slice(&self.name);
                    ev[2] += 248;
                }
            }
            0x0c19 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7] = self.page_scan;
                    ev[2] += 1;
                }
            }
            0x0c1a => {
                if n != 1 || p[0] > 3 {
                    err(0x12);
                } else {
                    self.page_scan = p[0];
                }
            }
            0x0c23 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7..10].copy_from_slice(&self.device_class);
                    ev[2] += 3;
                }
            }
            0x0c24 => {
                if n != 3 {
                    err(0x12);
                } else {
                    self.device_class.copy_from_slice(p);
                }
            }
            0x0c31 | 0x0c5b => {
                if n != 1 {
                    err(0x12);
                }
            }
            0x0c33 => {
                if n != 7 {
                    err(0x12);
                }
            }
            0x0c44 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7] = self.inquiry_mode;
                    ev[2] += 1;
                }
            }
            0x0c45 => {
                if n != 1 || p[0] > 2 {
                    err(0x12);
                } else {
                    self.inquiry_mode = p[0];
                }
            }
            0x0c51 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7..248].copy_from_slice(&self.eir);
                    ev[2] += 241;
                }
            }
            0x0c52 => {
                if n != 241 {
                    err(0x12);
                } else {
                    self.eir.copy_from_slice(p);
                }
            }
            0x0c55 => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7] = self.pairing;
                    ev[2] += 1;
                }
            }
            0x0c56 => {
                if n != 1 || p[0] > 1 {
                    err(0x12);
                } else {
                    self.pairing = p[0];
                }
            }
            0x0c6d => {
                if n != 2 || p[0] > 1 || p[1] > 1 {
                    err(0x12);
                } else {
                    self.le_host = (p[0] << 1) | (p[1] << 2);
                }
            }
            0x2003 | 0x201c => {
                if n != 0 {
                    err(0x12);
                } else {
                    if opcode == 0x201c {
                        ev[7] = 0x70;
                        ev[9] = 0xc0;
                        ev[10] = 0x03;
                    }
                    ev[2] += 8;
                }
            }
            0x2005 => {
                if n != 6 {
                    err(0x12);
                }
            }
            0x200f => {
                if n != 0 {
                    err(0x12);
                } else {
                    ev[7] = 1;
                    ev[2] += 1;
                }
            }
            0x2010 => {
                if n != 0 {
                    err(0x12);
                } else {
                    self.listed = false;
                }
            }
            0x2011 | 0x2012 => {
                if n != 7 || p[0] > 1 {
                    err(0x12);
                } else if opcode == 0x2011 {
                    if self.listed && self.filter != p[..7] {
                        err(0x07);
                    } else {
                        self.filter.copy_from_slice(p);
                        self.listed = true;
                    }
                } else if !self.listed || self.filter != p[..7] {
                    err(0x02);
                } else {
                    self.listed = false;
                }
            }
            0x2018 => {
                if n != 0 {
                    err(0x12);
                } else {
                    // Simple deterministic-free entropy via system nanos/addr mix
                    let t = Instant::now().elapsed().as_nanos() as u64;
                    let mut x = t ^ (self as *const Self as u64).rotate_left(17) ^ 0x9e37_79b9_7f4a_7c15;
                    for slot in &mut ev[7..15] {
                        x ^= x << 13;
                        x ^= x >> 7;
                        x ^= x << 17;
                        *slot = x as u8;
                    }
                    ev[2] += 8;
                }
            }
            0x200b => {
                // LE Set Scan Parameters
                if n != 7 {
                    err(0x12);
                } else if self.scanning {
                    err(0x0c);
                }
            }
            0x200c => {
                // LE Set Scan Enable
                if n != 2 || p[0] > 1 || p[1] > 1 {
                    err(0x12);
                } else {
                    self.scanning = p[0] != 0;
                }
            }
            0x0401 => {
                // Inquiry -> Command Status
                let mut status = 0u8;
                if n != 5 || p[3] == 0 || p[3] > 0x30 {
                    status = 0x12;
                } else if self.inquiry_deadline.is_some() {
                    status = 0x0c;
                } else {
                    self.inquiry_deadline =
                        Some(Instant::now() + Duration::from_millis(1280 * u64::from(p[3])));
                    self.remaining = p[4];
                }
                return Some(vec![4, 0x0f, 4, status, 1, 0x01, 0x04]);
            }
            0x0402 => {
                // Inquiry Cancel
                if n != 0 {
                    err(0x12);
                } else if self.inquiry_deadline.is_none() {
                    err(0x0c);
                } else {
                    self.inquiry_deadline = None;
                }
            }
            0xfc01 => {
                if n != 6 {
                    err(0x12);
                } else {
                    self.address.copy_from_slice(p);
                }
            }
            0xfce2 => {
                if n < 4 || n > 251 {
                    err(0x12);
                } else {
                    ev[7..7 + n].copy_from_slice(p);
                    ev[2] += n as u8;
                }
            }
            0xfe29 => {
                // 24B156 LE scan enable vendor opcode
                if n != 9 || (p[0] > 1 && p[0] != 0x19) {
                    err(0x12);
                } else {
                    self.scanning = p[0] != 0;
                }
            }
            0xfe37 => {
                if n != 12 {
                    err(0x12);
                }
            }
            0xfe3b => {
                if n != 1 {
                    err(0x12);
                } else {
                    ev[2] += 248;
                }
            }
            _ => err(1), // Unknown HCI Command
        }

        ev.truncate(3 + ev[2] as usize);
        Some(ev)
    }
}

#[cfg(unix)]
fn serve_transport(cmd_fd: i32, evt_fd: i32) {
    extern "C" {
        fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
        fn write(fd: i32, buf: *const u8, count: usize) -> isize;
        fn close(fd: i32) -> i32;
        fn poll(fds: *mut PollFd, nfds: u64, timeout: i32) -> i32;
    }
    #[repr(C)]
    struct PollFd {
        fd: i32,
        events: i16,
        revents: i16,
    }
    const POLLIN: i16 = 0x0001;

    let mut ctrl = Controller::default();
    let mut pkt = [0u8; 259];
    let mut have = 0usize;

    let write_ev = |bytes: &[u8]| -> bool {
        let rc = unsafe { write(evt_fd, bytes.as_ptr(), bytes.len()) };
        rc == bytes.len() as isize
    };

    loop {
        // Update atomic demand bits for ArkTS scanner loop.
        let mut bits = 0u32;
        if ctrl.discovering() {
            bits |= 1;
        }
        if ctrl.inquiring() {
            bits |= 2;
        }
        SCAN_WANT_BITS.store(bits, Ordering::Release);
        SNAPSHOT_INQUIRY_MODE.store(u32::from(ctrl.inquiry_mode), Ordering::Release);
        SNAPSHOT_LE_ACTIVE.store(ctrl.discovering(), Ordering::Release);
        SNAPSHOT_INQUIRY_ACTIVE.store(ctrl.inquiring(), Ordering::Release);

        // Drain any host-supplied BLE/Classic scan events.
        while let Some(ev) = pop_queued_event() {
            let is_le = ev.len() > 1 && ev[1] == 0x3e;
            let is_inq = ev.len() > 1 && matches!(ev[1], 0x02 | 0x22 | 0x2f);
            if (is_le && ctrl.discovering()) || (is_inq && ctrl.inquiring()) {
                let _ = write_ev(&ev);
                if is_inq && ctrl.remaining > 0 {
                    ctrl.remaining -= 1;
                    if ctrl.remaining == 0 {
                        ctrl.inquiry_deadline = Some(Instant::now());
                    }
                }
            }
        }

        // Complete inquiry if deadline reached.
        if let Some(dl) = ctrl.inquiry_deadline {
            if Instant::now() >= dl {
                ctrl.inquiry_deadline = None;
                if ctrl.inquiry_complete {
                    let _ = write_ev(&[4, 0x01, 1, 0]);
                }
            }
        }

        let mut pfd = PollFd {
            fd: cmd_fd,
            events: POLLIN,
            revents: 0,
        };
        let r = unsafe { poll(&mut pfd, 1, 100) };
        if r <= 0 {
            continue;
        }
        if (pfd.revents & POLLIN) == 0 {
            break;
        }
        let need = if have < 4 { 4 } else { 4 + pkt[3] as usize + usize::from(pkt[0] == 2) };
        let n = unsafe { read(cmd_fd, pkt.as_mut_ptr().add(have), need - have) };
        if n <= 0 {
            break;
        }
        have += n as usize;
        if pkt[0] == 1 {
            if have < 4 || have < 4 + pkt[3] as usize {
                continue;
            }
            let opcode = u16::from(pkt[1]) | (u16::from(pkt[2]) << 8);
            let params = &pkt[4..4 + pkt[3] as usize];
            if let Some(reply) = ctrl.handle_command(opcode, params) {
                if !write_ev(&reply) {
                    break;
                }
            }
            have = 0;
        } else {
            have = 0;
        }
    }

    SCAN_WANT_BITS.store(0, Ordering::Release);
    SNAPSHOT_LE_ACTIVE.store(false, Ordering::Release);
    SNAPSHOT_INQUIRY_ACTIVE.store(false, Ordering::Release);
    unsafe {
        let _ = close(cmd_fd);
        let _ = close(evt_fd);
    }
}

/// FFI called by `native/platform/guest_files.cpp` when `bluetoothd` opens
/// `/dev/harmonios-hci-in` (`commands = true`) or `/dev/harmonios-hci-out` (`commands = false`).
#[no_mangle]
pub extern "C" fn hm_bt_hci_open_endpoint(commands: bool, _flags: i32) -> i32 {
    #[cfg(unix)]
    unsafe {
        extern "C" {
            fn pipe(fds: *mut i32) -> i32;
            fn fcntl(fd: i32, cmd: i32, ...) -> i32;
            fn close(fd: i32) -> i32;
        }
        #[cfg(target_os = "macos")]
        const F_SETFL: i32 = 4;
        #[cfg(target_os = "macos")]
        const F_SETFD: i32 = 2;
        #[cfg(target_os = "macos")]
        const O_NONBLOCK: i32 = 0x0004;
        #[cfg(not(target_os = "macos"))]
        const F_SETFL: i32 = 4;
        #[cfg(not(target_os = "macos"))]
        const F_SETFD: i32 = 2;
        #[cfg(not(target_os = "macos"))]
        const O_NONBLOCK: i32 = 0o4000;
        const FD_CLOEXEC: i32 = 1;

        static PENDING_CMD_FD: OnceLock<Mutex<Option<i32>>> = OnceLock::new();
        let pending = PENDING_CMD_FD.get_or_init(|| Mutex::new(None));

        let mut fds = [-1i32; 2];
        if pipe(fds.as_mut_ptr()) != 0 {
            return -1;
        }
        let _ = fcntl(fds[0], F_SETFD, FD_CLOEXEC);
        let _ = fcntl(fds[1], F_SETFD, FD_CLOEXEC);

        if commands {
            let mut slot = pending.lock().unwrap_or_else(|e| e.into_inner());
            if let Some(old) = slot.replace(fds[0]) {
                let _ = close(old);
            }
            return fds[1];
        }

        let cmd_fd = {
            let mut slot = pending.lock().unwrap_or_else(|e| e.into_inner());
            slot.take()
        };
        let Some(cmd_fd) = cmd_fd else {
            let _ = close(fds[0]);
            let _ = close(fds[1]);
            return -1;
        };
        let _ = fcntl(fds[0], F_SETFL, O_NONBLOCK);
        let _ = fcntl(fds[1], F_SETFL, O_NONBLOCK);
        let evt_write = fds[1];
        let _ = std::thread::Builder::new()
            .name("hm-bt-hci".to_string())
            .spawn(move || serve_transport(cmd_fd, evt_write));
        fds[0]
    }
    #[cfg(not(unix))]
    {
        let _ = commands;
        -1
    }
}

/// FFI: push a discovered BLE advertisement from HarmonyOS `ble.on('BLEDeviceFind')`.
#[no_mangle]
pub unsafe extern "C" fn hm_bt_add_le_adv(
    addr_ptr: *const u8,
    addr_type: u8,
    connectable: bool,
    rssi: i32,
    data_ptr: *const u8,
    data_len: usize,
) {
    if !SNAPSHOT_LE_ACTIVE.load(Ordering::Acquire) || addr_ptr.is_null() {
        return;
    }
    let mut addr = [0u8; 6];
    addr.copy_from_slice(std::slice::from_raw_parts(addr_ptr, 6));
    let raw = if !data_ptr.is_null() && data_len > 0 {
        std::slice::from_raw_parts(data_ptr, data_len.min(62))
    } else {
        &[]
    };
    for ev in encode_le_advertisement(&addr, addr_type, connectable, rssi.clamp(-127, 20) as i8, raw) {
        push_queued_event(ev);
    }
}

/// FFI: push a discovered Classic Bluetooth device from HarmonyOS `connection.on('discoveryResult')`.
#[no_mangle]
pub unsafe extern "C" fn hm_bt_add_classic_device(
    addr_ptr: *const u8,
    cod: u32,
    rssi: i32,
    name_ptr: *const u8,
    name_len: usize,
) {
    if !SNAPSHOT_INQUIRY_ACTIVE.load(Ordering::Acquire) || addr_ptr.is_null() || name_ptr.is_null() {
        return;
    }
    let mut addr = [0u8; 6];
    addr.copy_from_slice(std::slice::from_raw_parts(addr_ptr, 6));
    let name = std::slice::from_raw_parts(name_ptr, name_len.min(248));
    let cod_bytes = [
        (cod & 0xff) as u8,
        ((cod >> 8) & 0xff) as u8,
        ((cod >> 16) & 0xff) as u8,
    ];
    let mode = SNAPSHOT_INQUIRY_MODE.load(Ordering::Acquire) as u8;
    if let Some(ev) = encode_inquiry_result(mode, &addr, cod_bytes, rssi.clamp(-127, 20) as i8, name) {
        push_queued_event(ev);
    }
}

#[no_mangle]
pub extern "C" fn hm_bt_scan_want_state() -> u32 {
    scan_want_state()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn controller_answers_reset_version_and_le_scan() {
        let mut c = Controller::default();
        let ev = c.handle_command(0x0c03, &[]).expect("reset");
        assert_eq!(ev[0], 4);
        assert_eq!(ev[1], 0x0e);
        assert_eq!(ev[6], 0);

        let ver = c.handle_command(0x1001, &[]).expect("version");
        assert_eq!(ver[6], 0);
        assert_eq!(ver[7], 9);

        let mask = [0xffu8; 8];
        let _ = c.handle_command(0x0c01, &mask);
        let _ = c.handle_command(0x2001, &mask);
        let _ = c.handle_command(0x200c, &[1, 0]);
        assert!(c.discovering());
    }

    #[test]
    fn encodes_le_adv_and_classic_eir_packets() {
        let addr = [0xaa, 0xbb, 0xcc, 0xdd, 0xee, 0x01];
        // AD: len=5, type=0x09 (Complete Name), "Test"
        let ad = [5, 0x09, b'T', b'e', b's', b't'];
        let evs = encode_le_advertisement(&addr, 0, true, -55, &ad);
        assert_eq!(evs.len(), 1);
        assert_eq!(evs[0][1], 0x3e);
        assert_eq!(evs[0][7], 0x01); // reversed BD_ADDR

        let eir = encode_inquiry_result(2, &addr, [0x04, 0x04, 0x24], -60, b"AirPods Pro")
            .expect("eir");
        assert_eq!(eir[1], 0x2f);
        assert_eq!(eir[19], 9);
        assert_eq!(&eir[20..31], b"AirPods Pro");
    }
}

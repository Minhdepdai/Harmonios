//! Userspace virtual PTY (`openpty` / `/dev/ptmx` / `/dev/ttysNNN`), `ioctl`
//! (`TIOC*`), and `posix_spawn` / `wait4` / `kill` authentic iOS Darwin shell.
//!
//! HarmonyOS application sandboxes deny access to `/dev/ptmx` via SELinux,
//! and multi-threaded host processes cannot safely `fork()`. Backing each
//! Darwin PTY with a host `AF_UNIX` `SOCK_STREAM` socketpair gives guests a
//! real bidirectional descriptor compatible with `read`, `write`, `fcntl`,
//! `poll`, `select`, and `kevent`/`DispatchSourceRead`, while running an
//! iOS-authentic interactive Darwin shell (`iPhone:~ mobile% `) with virtual
//! Darwin path mapping (`/var/mobile`, `/System`, `/usr`, `/dev`, `/tmp`),
//! VT100 line editing, command history, tab completion, pipes/redirects,
//! `OSC 0`/`OSC 7` title updates, and standard iOS/Darwin CLI utilities.

use super::abi::Errno;
use super::{Process, TrapFrame};
use std::collections::BTreeMap;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{SystemTime, UNIX_EPOCH};

// Darwin ARM64 ioctl numbers (`sys/ttycom.h`, `sys/filio.h`).
const TIOCGETA: u32 = 0x4048_7413;
const TIOCSETA: u32 = 0x8048_7414;
const TIOCSETAW: u32 = 0x8048_7415;
const TIOCSETAF: u32 = 0x8048_7416;
const TIOCPTYUNLK: u32 = 0x2000_7452;
const TIOCPTYGNAME: u32 = 0x4080_7453;
const TIOCPTYGRANT: u32 = 0x2000_7454;
const TIOCSCTTY: u32 = 0x2000_7461;
const TIOCSWINSZ: u32 = 0x8008_7467;
const TIOCGWINSZ: u32 = 0x4008_7468;
const TIOCSPGRP: u32 = 0x8004_7476;
const TIOCGPGRP: u32 = 0x4004_7477;
const FIONBIO: u32 = 0x8004_667e;
const FIONREAD: u32 = 0x4004_667f;

const WNOHANG: u32 = 1;
const DARWIN_TERMIOS_SIZE: usize = 72;

#[derive(Default)]
pub(crate) struct State {
    inner: Mutex<PtyTable>,
    active: AtomicUsize,
}

#[derive(Default)]
struct PtyTable {
    next_id: u32,
    entries: Vec<PtyEntry>,
}

struct PtyEntry {
    id: u32,
    name: String,
    master_guest_fd: u32,
    #[allow(dead_code)]
    master_host_fd: i32,
    slave_host_fd: i32,
    slave_guest_fds: Vec<u32>,
    winsize: Arc<Mutex<[u16; 4]>>, // row, col, xpixel, ypixel
    termios: Arc<Mutex<[u8; DARWIN_TERMIOS_SIZE]>>,
    pgrp: i32,
    child_pid: Option<u32>,
    child_exited: Arc<AtomicBool>,
    child_kill: Arc<AtomicBool>,
}

fn default_darwin_termios() -> [u8; DARWIN_TERMIOS_SIZE] {
    let mut t = [0u8; DARWIN_TERMIOS_SIZE];
    // c_iflag (ICRNL | IXON = 0x0300)
    t[0..8].copy_from_slice(&0x0300u64.to_le_bytes());
    // c_oflag (OPOST | ONLCR = 0x0003)
    t[8..16].copy_from_slice(&0x0003u64.to_le_bytes());
    // c_cflag (CREAD | CS8 = 0x0b00)
    t[16..24].copy_from_slice(&0x0b00u64.to_le_bytes());
    // c_lflag (ECHO | ICANON | ISIG | IEXTEN = 0x05cb)
    t[24..32].copy_from_slice(&0x05cbu64.to_le_bytes());
    // c_cc defaults (VEOF=4, VERASE=0x7f, VINTR=3, VQUIT=28)
    t[32] = 0x04;
    t[35] = 0x7f;
    t[40] = 0x03;
    t[41] = 0x1c;
    // c_ispeed / c_ospeed = 38400
    t[56..64].copy_from_slice(&38400u64.to_le_bytes());
    t[64..72].copy_from_slice(&38400u64.to_le_bytes());
    t
}

#[cfg(unix)]
extern "C" {
    fn socketpair(domain: i32, ty: i32, protocol: i32, sv: *mut i32) -> i32;
    fn dup(fd: i32) -> i32;
    fn close(fd: i32) -> i32;
    fn read(fd: i32, buf: *mut u8, count: usize) -> isize;
    fn write(fd: i32, buf: *const u8, count: usize) -> isize;
    fn poll(fds: *mut PollFd, nfds: u64, timeout: i32) -> i32;
}

#[cfg(unix)]
#[repr(C)]
struct PollFd {
    fd: i32,
    events: i16,
    revents: i16,
}

#[cfg(unix)]
const AF_UNIX: i32 = 1;
#[cfg(unix)]
const SOCK_STREAM: i32 = 1;
#[cfg(unix)]
const POLLIN: i16 = 0x0001;

pub(crate) fn is_ptmx_path(path: &[u8]) -> bool {
    path == b"/dev/ptmx" || path == b"/private/dev/ptmx"
}

pub(crate) fn is_slave_tty_path(path: &[u8]) -> bool {
    path.starts_with(b"/dev/ttys") || path.starts_with(b"/private/dev/ttys")
}

fn fill_darwin_tty_stat(id: u32, out: &mut [u8; 144]) {
    out.fill(0);
    // st_dev (u32 @ 0)
    out[0..4].copy_from_slice(&0x10u32.to_le_bytes());
    // st_mode (u16 @ 4): S_IFCHR (0o020000) | 0o620 = 0x2190
    out[4..6].copy_from_slice(&0x2190u16.to_le_bytes());
    // st_nlink (u16 @ 6)
    out[6..8].copy_from_slice(&1u16.to_le_bytes());
    // st_ino (u64 @ 8)
    out[8..16].copy_from_slice(&u64::from(0x7400 + id).to_le_bytes());
    // st_uid (u32 @ 16): iOS mobile = 501
    out[16..20].copy_from_slice(&501u32.to_le_bytes());
    // st_gid (u32 @ 20): tty = 4
    out[20..24].copy_from_slice(&4u32.to_le_bytes());
    // st_rdev (u32 @ 24): major 16, minor id
    out[24..28].copy_from_slice(&((16u32 << 24) | id).to_le_bytes());
}

pub(crate) fn stat_tty_path(process: &Process, path: &[u8], out: &mut [u8; 144]) -> bool {
    if is_ptmx_path(path) {
        fill_darwin_tty_stat(0, out);
        return true;
    }
    if !is_slave_tty_path(path) || process.pty.active.load(Ordering::Acquire) == 0 {
        return false;
    }
    let normalized = path.strip_prefix(b"/private").unwrap_or(path);
    let Ok(target_name) = std::str::from_utf8(normalized) else {
        return false;
    };
    let table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = table.entries.iter().find(|e| e.name == target_name) {
        fill_darwin_tty_stat(entry.id, out);
        return true;
    }
    false
}

pub(crate) fn stat_tty_fd(process: &Process, guest_fd: u32, out: &mut [u8; 144]) -> bool {
    if process.pty.active.load(Ordering::Acquire) == 0 {
        return false;
    }
    let table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    if let Some(entry) = table
        .entries
        .iter()
        .find(|e| e.master_guest_fd == guest_fd || e.slave_guest_fds.contains(&guest_fd))
    {
        fill_darwin_tty_stat(entry.id, out);
        return true;
    }
    false
}

pub(crate) fn is_pty_fd(process: &Process, guest_fd: u32) -> bool {
    if process.pty.active.load(Ordering::Acquire) == 0 {
        return false;
    }
    let table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    table
        .entries
        .iter()
        .any(|e| e.master_guest_fd == guest_fd || e.slave_guest_fds.contains(&guest_fd))
}

#[cfg(unix)]
pub(crate) fn poll_readable(process: &Process, guest_fd: u32) -> Option<u64> {
    let host_fd = process.files.host(guest_fd)?;
    let mut pfd = PollFd {
        fd: host_fd,
        events: POLLIN,
        revents: 0,
    };
    let rc = unsafe { poll(&mut pfd as *mut PollFd, 1, 0) };
    if rc > 0 && (pfd.revents & POLLIN) != 0 {
        Some(4096)
    } else {
        None
    }
}

#[cfg(not(unix))]
pub(crate) fn poll_readable(_process: &Process, _guest_fd: u32) -> Option<u64> {
    None
}

#[cfg(unix)]
pub(crate) fn open_ptmx(process: &Process) -> Result<u32, Errno> {
    let mut sv = [-1i32; 2];
    if unsafe { socketpair(AF_UNIX, SOCK_STREAM, 0, sv.as_mut_ptr()) } != 0 {
        return Err(Errno::Emfile);
    }
    let Some(master_guest_fd) = process.files.insert(sv[0]) else {
        unsafe {
            close(sv[0]);
            close(sv[1]);
        }
        return Err(Errno::Emfile);
    };
    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1);
    table.entries.push(PtyEntry {
        id,
        name: format!("/dev/ttys{:03}", id),
        master_guest_fd,
        master_host_fd: sv[0],
        slave_host_fd: sv[1],
        slave_guest_fds: Vec::new(),
        winsize: Arc::new(Mutex::new([24, 80, 0, 0])),
        termios: Arc::new(Mutex::new(default_darwin_termios())),
        pgrp: process.pid as i32,
        child_pid: None,
        child_exited: Arc::new(AtomicBool::new(false)),
        child_kill: Arc::new(AtomicBool::new(false)),
    });
    process.pty.active.store(table.entries.len(), Ordering::Release);
    Ok(master_guest_fd)
}

#[cfg(not(unix))]
pub(crate) fn open_ptmx(_process: &Process) -> Result<u32, Errno> {
    Err(Errno::Enosys)
}

#[cfg(unix)]
pub(crate) fn open_slave(process: &Process, path: &[u8]) -> Result<u32, Errno> {
    let normalized = path.strip_prefix(b"/private").unwrap_or(path);
    let target_name = std::str::from_utf8(normalized).map_err(|_| Errno::Enoent)?;
    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = table.entries.iter_mut().find(|e| e.name == target_name) else {
        return Err(Errno::Enoent);
    };
    let duped = unsafe { dup(entry.slave_host_fd) };
    if duped < 0 {
        return Err(Errno::Emfile);
    }
    let Some(slave_guest_fd) = process.files.insert(duped) else {
        unsafe {
            close(duped);
        }
        return Err(Errno::Emfile);
    };
    entry.slave_guest_fds.push(slave_guest_fd);
    Ok(slave_guest_fd)
}

#[cfg(not(unix))]
pub(crate) fn open_slave(_process: &Process, _path: &[u8]) -> Result<u32, Errno> {
    Err(Errno::Enosys)
}

pub(crate) fn on_close(process: &Process, guest_fd: u32) {
    if process.pty.active.load(Ordering::Acquire) == 0 {
        return;
    }
    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut remove_idx = None;
    for (idx, entry) in table.entries.iter_mut().enumerate() {
        if entry.master_guest_fd == guest_fd {
            entry.child_kill.store(true, Ordering::Release);
            #[cfg(unix)]
            if entry.slave_host_fd >= 0 {
                unsafe {
                    close(entry.slave_host_fd);
                }
                entry.slave_host_fd = -1;
            }
            remove_idx = Some(idx);
            break;
        }
        entry.slave_guest_fds.retain(|&fd| fd != guest_fd);
    }
    if let Some(idx) = remove_idx {
        table.entries.remove(idx);
        process.pty.active.store(table.entries.len(), Ordering::Release);
    }
}

fn find_entry_mut(table: &mut PtyTable, guest_fd: u32) -> Option<&mut PtyEntry> {
    table
        .entries
        .iter_mut()
        .find(|e| e.master_guest_fd == guest_fd || e.slave_guest_fds.contains(&guest_fd))
}

pub(crate) fn ioctl(process: &Process, frame: &mut TrapFrame) -> bool {
    let fd = frame.arguments[0] as u32;
    let req = frame.arguments[1] as u32;
    let arg = frame.arguments[2];

    const FIOCLEX: u32 = 0x2000_6601;
    const FIONCLEX: u32 = 0x2000_6602;
    if req == FIONBIO || req == FIOCLEX || req == FIONCLEX {
        return process.complete_bsd_ok(frame, 0);
    }
    if req == FIONREAD {
        if let Some(copy_out) = process.copy_out {
            let zero = 0i32.to_le_bytes();
            let _ = unsafe { copy_out(process.host_context, arg, zero.as_ptr(), zero.len()) };
        }
        return process.complete_bsd_ok(frame, 0);
    }

    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = find_entry_mut(&mut table, fd) else {
        let group = ((req >> 8) & 0xff) as u8;
        if group == b't' {
            return process.complete_bsd_errno(frame, Errno::Enotty);
        }
        return process.complete_bsd_errno(frame, Errno::Enotsup);
    };

    match req {
        TIOCPTYGRANT | TIOCPTYUNLK | TIOCSCTTY => process.complete_bsd_ok(frame, 0),
        TIOCPTYGNAME => {
            let Some(copy_out) = process.copy_out else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let mut buf = [0u8; 128];
            let bytes = entry.name.as_bytes();
            let len = bytes.len().min(buf.len() - 1);
            buf[..len].copy_from_slice(&bytes[..len]);
            if unsafe { copy_out(process.host_context, arg, buf.as_ptr(), len + 1) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCGWINSZ => {
            let Some(copy_out) = process.copy_out else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let ws = *entry.winsize.lock().unwrap_or_else(|e| e.into_inner());
            let mut raw = [0u8; 8];
            for (i, &v) in ws.iter().enumerate() {
                raw[i * 2..i * 2 + 2].copy_from_slice(&v.to_le_bytes());
            }
            if unsafe { copy_out(process.host_context, arg, raw.as_ptr(), raw.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCSWINSZ => {
            let Some(copy_in) = process.copy_in else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let mut raw = [0u8; 8];
            if unsafe { copy_in(process.host_context, arg, raw.as_mut_ptr(), raw.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            let mut ws = entry.winsize.lock().unwrap_or_else(|e| e.into_inner());
            for i in 0..4 {
                ws[i] = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCGETA => {
            let Some(copy_out) = process.copy_out else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let t = *entry.termios.lock().unwrap_or_else(|e| e.into_inner());
            if unsafe { copy_out(process.host_context, arg, t.as_ptr(), t.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCSETA | TIOCSETAW | TIOCSETAF => {
            let Some(copy_in) = process.copy_in else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let mut raw = [0u8; DARWIN_TERMIOS_SIZE];
            if unsafe { copy_in(process.host_context, arg, raw.as_mut_ptr(), raw.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            *entry.termios.lock().unwrap_or_else(|e| e.into_inner()) = raw;
            process.complete_bsd_ok(frame, 0)
        }
        TIOCGPGRP => {
            let Some(copy_out) = process.copy_out else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let raw = entry.pgrp.to_le_bytes();
            if unsafe { copy_out(process.host_context, arg, raw.as_ptr(), raw.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCSPGRP => {
            let Some(copy_in) = process.copy_in else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            let mut raw = [0u8; 4];
            if unsafe { copy_in(process.host_context, arg, raw.as_mut_ptr(), raw.len()) } != 0 {
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
            entry.pgrp = i32::from_le_bytes(raw);
            process.complete_bsd_ok(frame, 0)
        }
        _ => process.complete_bsd_ok(frame, 0),
    }
}

#[cfg(unix)]
pub(crate) fn posix_spawn(process: &Process, frame: &mut TrapFrame) -> bool {
    let pid_ptr = frame.arguments[0];
    let path_ptr = frame.arguments[1];
    // Virtual Process Model: try spawning a registered Apple daemon or .appex
    // executable as a new in-process virtual process before falling back to
    // the interactive PTY shell path.
    if path_ptr != 0 {
        let mut path_buf = [0u8; 512];
        if let Ok(total) = super::Process::copy_in_cstr(process, path_ptr, &mut path_buf) {
            if let Ok(path_str) = std::str::from_utf8(&path_buf[..total]) {
                if let Some(vpid) = process.mach_hub.spawn_executable(path_str) {
                    if pid_ptr != 0 {
                        if let Some(copy_out) = process.copy_out {
                            let raw = (vpid as i32).to_le_bytes();
                            if unsafe {
                                copy_out(process.host_context, pid_ptr, raw.as_ptr(), raw.len())
                            } != 0
                            {
                                return process.complete_bsd_errno(frame, Errno::Efault);
                            }
                        }
                    }
                    crate::darwin::xpc::console_line(
                        process,
                        format_args!(
                            "VPM posix_spawn: parent={} path={} -> vpid={}",
                            process.pid, path_str, vpid
                        ),
                    );
                    return process.complete_bsd_ok(frame, 0);
                }
            }
        }
    }
    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let Some(entry) = table
        .entries
        .iter_mut()
        .rev()
        .find(|e| e.child_pid.is_none() && e.slave_host_fd >= 0)
    else {
        return process.complete_bsd_errno(frame, Errno::Enoent);
    };

    let child_pid = 2000u32.wrapping_add(entry.id);
    let shell_fd = unsafe { dup(entry.slave_host_fd) };
    if shell_fd < 0 {
        return process.complete_bsd_errno(frame, Errno::Emfile);
    }

    entry.child_pid = Some(child_pid);
    entry.pgrp = child_pid as i32;
    entry.child_exited.store(false, Ordering::Release);
    entry.child_kill.store(false, Ordering::Release);

    let tty_short = entry
        .name
        .strip_prefix("/dev/")
        .unwrap_or("ttys000")
        .to_string();
    let winsize = Arc::clone(&entry.winsize);
    let termios = Arc::clone(&entry.termios);
    let exited = Arc::clone(&entry.child_exited);
    let kill = Arc::clone(&entry.child_kill);
    drop(table);

    if pid_ptr != 0 {
        if let Some(copy_out) = process.copy_out {
            let raw = (child_pid as i32).to_le_bytes();
            if unsafe { copy_out(process.host_context, pid_ptr, raw.as_ptr(), raw.len()) } != 0 {
                unsafe {
                    close(shell_fd);
                }
                return process.complete_bsd_errno(frame, Errno::Efault);
            }
        }
    }

    let _ = std::thread::Builder::new()
        .name(format!("hm-ios-pty-{child_pid}"))
        .spawn(move || {
            run_ios_shell(shell_fd, child_pid, &tty_short, winsize, termios, &kill);
            exited.store(true, Ordering::Release);
            unsafe {
                close(shell_fd);
            }
        });

    process.complete_bsd_ok(frame, 0)
}

#[cfg(not(unix))]
pub(crate) fn posix_spawn(process: &Process, frame: &mut TrapFrame) -> bool {
    process.complete_bsd_errno(frame, Errno::Enosys)
}

pub(crate) fn wait4(process: &Process, frame: &mut TrapFrame) -> bool {
    let target_pid = frame.arguments[0] as i32;
    let status_ptr = frame.arguments[1];
    let options = frame.arguments[2] as u32;

    let mut table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    let mut found_any = false;
    for entry in table.entries.iter_mut() {
        let Some(cpid) = entry.child_pid else {
            continue;
        };
        if target_pid > 0 && target_pid as u32 != cpid {
            continue;
        }
        found_any = true;
        if entry.child_exited.load(Ordering::Acquire) {
            entry.child_pid = None;
            if status_ptr != 0 {
                if let Some(copy_out) = process.copy_out {
                    let zero = 0i32.to_le_bytes();
                    let _ = unsafe {
                        copy_out(process.host_context, status_ptr, zero.as_ptr(), zero.len())
                    };
                }
            }
            return process.complete_bsd_ok(frame, u64::from(cpid));
        }
    }
    if found_any && (options & WNOHANG) != 0 {
        return process.complete_bsd_ok(frame, 0);
    }
    process.complete_bsd_errno(frame, Errno::Echild)
}

pub(crate) fn kill(process: &Process, frame: &mut TrapFrame) -> bool {
    let pid = frame.arguments[0] as i32;
    let sig = frame.arguments[1] as i32;
    let target = pid.unsigned_abs();
    let table = process.pty.inner.lock().unwrap_or_else(|e| e.into_inner());
    for entry in &table.entries {
        if entry.child_pid == Some(target) {
            if entry.child_exited.load(Ordering::Acquire) {
                return process.complete_bsd_errno(frame, Errno::Esrch);
            }
            if matches!(sig, 1 | 2 | 9 | 15) {
                entry.child_kill.store(true, Ordering::Release);
            }
            return process.complete_bsd_ok(frame, 0);
        }
    }
    if target == process.pid || process.mach_hub.is_process_live(target) {
        return process.complete_bsd_ok(frame, 0);
    }
    process.complete_bsd_errno(frame, Errno::Esrch)
}

// ============================================================================
// Authentic iOS Darwin Virtual Filesystem & Interactive Zsh-Style Shell
// ============================================================================

#[cfg(unix)]
fn write_all_fd(fd: i32, mut data: &[u8]) -> bool {
    while !data.is_empty() {
        let n = unsafe { write(fd, data.as_ptr(), data.len()) };
        if n <= 0 {
            return false;
        }
        data = &data[n as usize..];
    }
    true
}

#[cfg(unix)]
fn write_crlf(fd: i32, text: &str) -> bool {
    let mut out = Vec::with_capacity(text.len() + 16);
    for b in text.bytes() {
        if b == b'\n' {
            out.push(b'\r');
        }
        out.push(b);
    }
    write_all_fd(fd, &out)
}

#[cfg(unix)]
fn format_darwin_login_time() -> String {
    let secs = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0);
    // Civil date from Unix epoch (UTC+8 fallback or UTC)
    let days = secs.div_euclid(86400);
    let sod = secs.rem_euclid(86400);
    let hh = sod / 3600;
    let mm = (sod % 3600) / 60;
    let ss = sod % 60;
    let wday = ((days + 4).rem_euclid(7)) as usize;
    let wdays = ["Sun", "Mon", "Tue", "Wed", "Thu", "Fri", "Sat"];
    // Howard Hinnant's civil_from_days
    let z = days + 719468;
    let era = if z >= 0 { z } else { z - 146096 } / 146097;
    let doe = (z - era * 146097) as u64;
    let yoe = (doe - doe / 1460 + doe / 36524 - doe / 146096) / 365;
    let doy = doe - (365 * yoe + yoe / 4 - yoe / 100);
    let mp = (5 * doy + 2) / 153;
    let d = doy - (153 * mp + 2) / 5 + 1;
    let m = if mp < 10 { mp + 3 } else { mp - 9 } as usize;
    let months = [
        "Jan", "Feb", "Mar", "Apr", "May", "Jun", "Jul", "Aug", "Sep", "Oct", "Nov", "Dec",
    ];
    format!(
        "{} {} {:2} {:02}:{:02}:{:02}",
        wdays[wday],
        months[(m - 1).min(11)],
        d,
        hh,
        mm,
        ss
    )
}

#[cfg(unix)]
struct DarwinFs {
    data_root: PathBuf,
    sysroot: PathBuf,
}

#[cfg(unix)]
impl DarwinFs {
    fn detect() -> Self {
        let data_root = if Path::new("/data/storage/el2/base/files").is_dir() {
            PathBuf::from("/data/storage/el2/base/files")
        } else {
            std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/tmp"))
        };
        let ios_root_cfg = super::vpm_proc::ios_root();
        let sysroot = if !ios_root_cfg.is_empty() && Path::new(&ios_root_cfg).is_dir() {
            PathBuf::from(ios_root_cfg)
        } else {
            let ios_root = data_root.join("ios-root");
            let legacy = data_root.join("sysroot");
            if ios_root.is_dir() {
                ios_root
            } else if legacy.is_dir() {
                legacy
            } else {
                data_root.clone()
            }
        };
        Self { data_root, sysroot }
    }

    fn normalize_virtual(cwd: &str, input: &str, home: &str) -> String {
        let expanded = if input == "~" {
            home.to_string()
        } else if let Some(rest) = input.strip_prefix("~/") {
            format!("{home}/{rest}")
        } else if input.starts_with('/') {
            input.to_string()
        } else if cwd == "/" {
            format!("/{input}")
        } else {
            format!("{cwd}/{input}")
        };
        let mut stack: Vec<String> = Vec::new();
        for comp in Path::new(&expanded).components() {
            match comp {
                Component::RootDir => stack.clear(),
                Component::CurDir => {}
                Component::ParentDir => {
                    stack.pop();
                }
                Component::Normal(seg) => stack.push(seg.to_string_lossy().into_owned()),
                Component::Prefix(_) => {}
            }
        }
        if stack.is_empty() {
            "/".to_string()
        } else {
            format!("/{}", stack.join("/"))
        }
    }

    fn to_host(&self, vpath: &str) -> Option<PathBuf> {
        let p = vpath.strip_prefix("/private").unwrap_or(vpath);
        if p == "/var/mobile" {
            return Some(self.data_root.clone());
        }
        if let Some(rest) = p.strip_prefix("/var/mobile/") {
            return Some(self.data_root.join(rest));
        }
        if p == "/tmp" {
            let tmp = self.data_root.join("tmp");
            let _ = std::fs::create_dir_all(&tmp);
            return Some(tmp);
        }
        if let Some(rest) = p.strip_prefix("/tmp/") {
            let tmp = self.data_root.join("tmp");
            let _ = std::fs::create_dir_all(&tmp);
            return Some(tmp.join(rest));
        }
        if let Some(rest) = p.strip_prefix('/') {
            let candidate = self.sysroot.join(rest);
            if candidate.exists() {
                return Some(candidate);
            }
        }
        let direct = PathBuf::from(vpath);
        if direct.exists() {
            return Some(direct);
        }
        None
    }

    fn is_virtual_dir(&self, vpath: &str) -> bool {
        matches!(
            vpath,
            "/" | "/var"
                | "/private"
                | "/private/var"
                | "/var/mobile"
                | "/private/var/mobile"
                | "/dev"
                | "/tmp"
                | "/System"
                | "/usr"
                | "/Applications"
        ) || self.to_host(vpath).is_some_and(|p| p.is_dir())
    }

    fn list_virtual_dir(&self, vpath: &str) -> Result<Vec<(String, bool, u64)>, String> {
        let mut entries: BTreeMap<String, (bool, u64)> = BTreeMap::new();
        match vpath {
            "/" => {
                for name in ["Applications", "Library", "System", "dev", "private", "tmp", "usr", "var"] {
                    entries.insert(name.into(), (true, 64));
                }
            }
            "/var" | "/private/var" => {
                entries.insert("mobile".into(), (true, 64));
                entries.insert("tmp".into(), (true, 64));
            }
            "/private" => {
                entries.insert("var".into(), (true, 64));
                entries.insert("tmp".into(), (true, 64));
            }
            "/dev" => {
                for name in ["null", "ptmx", "random", "ttys000", "urandom", "zero"] {
                    entries.insert(name.into(), (false, 0));
                }
            }
            _ => {}
        }
        if let Some(host) = self.to_host(vpath) {
            if host.is_dir() {
                if let Ok(rd) = std::fs::read_dir(&host) {
                    for ent in rd.flatten() {
                        let name = ent.file_name().to_string_lossy().into_owned();
                        if name == ".hm_sys" {
                            continue;
                        }
                        let meta = ent.metadata().ok();
                        let is_dir = meta.as_ref().map(|m| m.is_dir()).unwrap_or(false);
                        let len = meta.as_ref().map(|m| m.len()).unwrap_or(0);
                        entries.insert(name, (is_dir, len));
                    }
                }
            } else if entries.is_empty() {
                return Err(format!("Not a directory: {vpath}"));
            }
        } else if entries.is_empty() {
            return Err(format!("No such file or directory: {vpath}"));
        }
        Ok(entries
            .into_iter()
            .map(|(k, (is_dir, len))| (k, is_dir, len))
            .collect())
    }
}

#[cfg(unix)]
struct ShellState {
    fs: DarwinFs,
    cwd: String,
    home: String,
    tty_short: String,
    pid: u32,
    winsize: Arc<Mutex<[u16; 4]>>,
    termios: Arc<Mutex<[u8; DARWIN_TERMIOS_SIZE]>>,
    env: BTreeMap<String, String>,
    history: Vec<String>,
    last_status: i32,
}

#[cfg(unix)]
impl ShellState {
    fn prompt_display_dir(&self) -> String {
        if self.cwd == self.home {
            "~".to_string()
        } else if let Some(rest) = self.cwd.strip_prefix(&format!("{}/", self.home)) {
            format!("~/{rest}")
        } else {
            self.cwd.clone()
        }
    }

    fn format_prompt(&self) -> String {
        let dir = self.prompt_display_dir();
        // OSC 0 window/tab title + classic iOS Darwin zsh prompt: `iPhone:~ mobile% `
        format!("\x1b]0;iPhone: {dir}\x07\x1b[1;32miPhone\x1b[0m:\x1b[1;34m{dir}\x1b[0m mobile% ")
    }

    fn echo_enabled(&self) -> bool {
        let t = self.termios.lock().unwrap_or_else(|e| e.into_inner());
        let lflag = u64::from_le_bytes(t[24..32].try_into().unwrap());
        (lflag & 0x0008) != 0 // Darwin ECHO = 0x8
    }

    fn redraw_line(&self, fd: i32, buf: &[u8], cursor: usize) -> bool {
        let prompt = self.format_prompt();
        let mut seq = Vec::with_capacity(prompt.len() + buf.len() + 32);
        seq.extend_from_slice(b"\r\x1b[K");
        seq.extend_from_slice(prompt.as_bytes());
        seq.extend_from_slice(buf);
        let tail = buf.len().saturating_sub(cursor);
        if tail > 0 {
            seq.extend_from_slice(format!("\x1b[{tail}D").as_bytes());
        }
        write_all_fd(fd, &seq)
    }

    fn tab_complete(&self, line: &mut Vec<u8>, cursor: &mut usize) -> Option<String> {
        let prefix_str = String::from_utf8_lossy(&line[..*cursor]).to_string();
        let token_start = prefix_str
            .rfind(|c: char| c.is_whitespace())
            .map(|i| i + 1)
            .unwrap_or(0);
        let token = &prefix_str[token_start..];
        let is_first_word = prefix_str[..token_start].trim().is_empty();

        let mut matches: Vec<String> = Vec::new();
        if is_first_word && !token.contains('/') {
            const BUILTINS: &[&str] = &[
                "basename", "cat", "cd", "clear", "cp", "date", "df", "dirname", "display",
                "echo", "env", "exit", "export", "false", "file", "find", "grep", "head", "help",
                "hexdump", "hidutil", "history", "hostname", "id", "kill", "killall", "launchctl",
                "logout", "ls", "mkdir", "mv", "ports", "printf", "ps", "pwd", "reset", "rm",
                "seq", "stat", "stty", "sw_vers", "sysctl", "tail", "touch", "true", "uiopen",
                "uname", "unset", "uptime", "vma", "wc", "which", "whoami", "xpc",
            ];
            for &b in BUILTINS {
                if b.starts_with(token) {
                    matches.push(b.to_string());
                }
            }
        } else {
            let (dir_part, leaf_prefix) = match token.rfind('/') {
                Some(idx) => (&token[..=idx], &token[idx + 1..]),
                None => ("", token),
            };
            let search_vdir = if dir_part.is_empty() {
                self.cwd.clone()
            } else {
                DarwinFs::normalize_virtual(&self.cwd, dir_part, &self.home)
            };
            if let Ok(entries) = self.fs.list_virtual_dir(&search_vdir) {
                for (name, is_dir, _) in entries {
                    if name.starts_with(leaf_prefix) {
                        let suffix = if is_dir { "/" } else { "" };
                        matches.push(format!("{dir_part}{name}{suffix}"));
                    }
                }
            }
        }

        if matches.is_empty() {
            return None;
        }
        if matches.len() == 1 {
            let completed = &matches[0];
            let rest = completed.strip_prefix(token).unwrap_or("");
            if !rest.is_empty() {
                let mut add = rest.as_bytes().to_vec();
                if !completed.ends_with('/') && is_first_word {
                    add.push(b' ');
                }
                line.splice(*cursor..*cursor, add.iter().copied());
                *cursor += add.len();
            }
            return None;
        }
        Some(matches.join("  "))
    }
}

#[cfg(unix)]
fn run_ios_shell(
    fd: i32,
    pid: u32,
    tty_short: &str,
    winsize: Arc<Mutex<[u16; 4]>>,
    termios: Arc<Mutex<[u8; DARWIN_TERMIOS_SIZE]>>,
    kill: &AtomicBool,
) {
    let fs = DarwinFs::detect();
    let home = "/var/mobile".to_string();
    let mut env = BTreeMap::new();
    env.insert("USER".into(), "mobile".into());
    env.insert("LOGNAME".into(), "mobile".into());
    env.insert("HOME".into(), home.clone());
    env.insert("PWD".into(), home.clone());
    env.insert("SHELL".into(), "/bin/zsh".into());
    env.insert("TERM".into(), "xterm-256color".into());
    env.insert("LANG".into(), "en_US.UTF-8".into());
    env.insert("LC_ALL".into(), "en_US.UTF-8".into());
    env.insert(
        "PATH".into(),
        "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
    );

    let mut st = ShellState {
        fs,
        cwd: home.clone(),
        home,
        tty_short: tty_short.to_string(),
        pid,
        winsize,
        termios,
        env,
        history: Vec::new(),
        last_status: 0,
    };

    // Authentic iOS `login` banner: `Last login: Tue Dec  8 19:36:47 on ttys000`
    let banner = format!("Last login: {} on {}\n", format_darwin_login_time(), st.tty_short);
    if !write_crlf(fd, &banner) {
        return;
    }
    if !write_all_fd(fd, st.format_prompt().as_bytes()) {
        return;
    }

    let mut line = Vec::<u8>::new();
    let mut cursor = 0usize;
    let mut hist_idx: Option<usize> = None;
    let mut esc_state = 0u8; // 0=normal, 1=ESC, 2=CSI ('[')
    let mut buf = [0u8; 256];
    let mut pfd = PollFd {
        fd,
        events: POLLIN,
        revents: 0,
    };

    while !kill.load(Ordering::Acquire) {
        pfd.revents = 0;
        let ready = unsafe { poll(&mut pfd as *mut PollFd, 1, 50) };
        if ready < 0 {
            break;
        }
        if ready == 0 {
            continue;
        }
        let n = unsafe { read(fd, buf.as_mut_ptr(), buf.len()) };
        if n <= 0 {
            break;
        }
        for &b in &buf[..n as usize] {
            if esc_state == 1 {
                if b == b'[' {
                    esc_state = 2;
                } else {
                    esc_state = 0;
                }
                continue;
            }
            if esc_state == 2 {
                esc_state = 0;
                match b {
                    b'A' => {
                        // Up arrow: previous history
                        if !st.history.is_empty() {
                            let next = match hist_idx {
                                None => st.history.len() - 1,
                                Some(0) => 0,
                                Some(i) => i - 1,
                            };
                            hist_idx = Some(next);
                            line = st.history[next].as_bytes().to_vec();
                            cursor = line.len();
                            if !st.redraw_line(fd, &line, cursor) {
                                return;
                            }
                        }
                    }
                    b'B' => {
                        // Down arrow: next history
                        if let Some(i) = hist_idx {
                            if i + 1 < st.history.len() {
                                hist_idx = Some(i + 1);
                                line = st.history[i + 1].as_bytes().to_vec();
                            } else {
                                hist_idx = None;
                                line.clear();
                            }
                            cursor = line.len();
                            if !st.redraw_line(fd, &line, cursor) {
                                return;
                            }
                        }
                    }
                    b'C' => {
                        // Right arrow
                        if cursor < line.len() {
                            cursor += 1;
                            if !write_all_fd(fd, b"\x1b[C") {
                                return;
                            }
                        }
                    }
                    b'D' => {
                        // Left arrow
                        if cursor > 0 {
                            cursor -= 1;
                            if !write_all_fd(fd, b"\x1b[D") {
                                return;
                            }
                        }
                    }
                    b'H' => {
                        cursor = 0;
                        if !st.redraw_line(fd, &line, cursor) {
                            return;
                        }
                    }
                    b'F' => {
                        cursor = line.len();
                        if !st.redraw_line(fd, &line, cursor) {
                            return;
                        }
                    }
                    _ => {}
                }
                continue;
            }

            match b {
                0x1b => {
                    esc_state = 1;
                }
                b'\r' | b'\n' => {
                    if !write_all_fd(fd, b"\r\n") {
                        return;
                    }
                    let cmd = String::from_utf8_lossy(&line).trim().to_string();
                    line.clear();
                    cursor = 0;
                    hist_idx = None;
                    if !cmd.is_empty() {
                        if st.history.last().map(|s| s.as_str()) != Some(cmd.as_str()) {
                            st.history.push(cmd.clone());
                            if st.history.len() > 200 {
                                st.history.remove(0);
                            }
                        }
                        if !run_command_line(fd, &cmd, &mut st) {
                            return;
                        }
                    }
                    if !write_all_fd(fd, st.format_prompt().as_bytes()) {
                        return;
                    }
                }
                b'\t' => {
                    if let Some(options) = st.tab_complete(&mut line, &mut cursor) {
                        let _ = write_crlf(fd, &format!("\n{options}\n"));
                    }
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x7f | 0x08 => {
                    if cursor > 0 {
                        cursor -= 1;
                        line.remove(cursor);
                        if st.echo_enabled() && !st.redraw_line(fd, &line, cursor) {
                            return;
                        }
                    }
                }
                0x01 => {
                    // Ctrl+A
                    cursor = 0;
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x05 => {
                    // Ctrl+E
                    cursor = line.len();
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x0b => {
                    // Ctrl+K
                    line.truncate(cursor);
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x15 => {
                    // Ctrl+U
                    line.drain(..cursor);
                    cursor = 0;
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x17 => {
                    // Ctrl+W: delete previous word
                    while cursor > 0 && line[cursor - 1].is_ascii_whitespace() {
                        cursor -= 1;
                        line.remove(cursor);
                    }
                    while cursor > 0 && !line[cursor - 1].is_ascii_whitespace() {
                        cursor -= 1;
                        line.remove(cursor);
                    }
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x03 => {
                    // Ctrl+C
                    line.clear();
                    cursor = 0;
                    hist_idx = None;
                    st.last_status = 130;
                    if !write_all_fd(fd, b"^C\r\n") {
                        return;
                    }
                    if !write_all_fd(fd, st.format_prompt().as_bytes()) {
                        return;
                    }
                }
                0x04 => {
                    // Ctrl+D on empty line
                    if line.is_empty() {
                        let _ = write_crlf(fd, "logout\n\n[Process completed]\n");
                        return;
                    }
                }
                0x0c => {
                    // Ctrl+L
                    if !write_all_fd(fd, b"\x1b[2J\x1b[H") {
                        return;
                    }
                    if !st.redraw_line(fd, &line, cursor) {
                        return;
                    }
                }
                0x20..=0x7e => {
                    line.insert(cursor, b);
                    cursor += 1;
                    if st.echo_enabled() {
                        if cursor == line.len() {
                            if !write_all_fd(fd, &[b]) {
                                return;
                            }
                        } else if !st.redraw_line(fd, &line, cursor) {
                            return;
                        }
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(unix)]
fn expand_vars(s: &str, st: &ShellState) -> String {
    let mut out = String::with_capacity(s.len());
    let bytes = s.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i] == b'$' && i + 1 < bytes.len() {
            if bytes[i + 1] == b'?' {
                out.push_str(&st.last_status.to_string());
                i += 2;
                continue;
            }
            if bytes[i + 1] == b'$' {
                out.push_str(&st.pid.to_string());
                i += 2;
                continue;
            }
            let start = i + 1;
            let mut end = start;
            while end < bytes.len() && (bytes[end].is_ascii_alphanumeric() || bytes[end] == b'_') {
                end += 1;
            }
            if end > start {
                let key = &s[start..end];
                if let Some(val) = st.env.get(key) {
                    out.push_str(val);
                }
                i = end;
                continue;
            }
        }
        out.push(bytes[i] as char);
        i += 1;
    }
    out
}

#[cfg(unix)]
fn split_shell_words(input: &str, st: &ShellState) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let mut in_single = false;
    let mut in_double = false;
    let mut chars = input.chars().peekable();
    while let Some(c) = chars.next() {
        if in_single {
            if c == '\'' {
                in_single = false;
            } else {
                cur.push(c);
            }
            continue;
        }
        if in_double {
            if c == '"' {
                in_double = false;
            } else if c == '\\' {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            } else {
                cur.push(c);
            }
            continue;
        }
        match c {
            '\'' => in_single = true,
            '"' => in_double = true,
            '\\' => {
                if let Some(next) = chars.next() {
                    cur.push(next);
                }
            }
            c if c.is_whitespace() => {
                if !cur.is_empty() {
                    words.push(expand_vars(&cur, st));
                    cur.clear();
                }
            }
            _ => cur.push(c),
        }
    }
    if !cur.is_empty() {
        words.push(expand_vars(&cur, st));
    }
    words
}

/// Split a command line on `;` and `&&`, then run each pipeline (`|`) and optional `>`/`>>` redirect.
#[cfg(unix)]
fn run_command_line(fd: i32, line: &str, st: &mut ShellState) -> bool {
    for semi_seg in line.split(';') {
        let and_parts: Vec<&str> = semi_seg.split("&&").collect();
        for part in and_parts {
            let trimmed = part.trim();
            if trimmed.is_empty() {
                continue;
            }
            let (alive, out) = run_pipeline(trimmed, st);
            if !out.is_empty() {
                let _ = write_crlf(fd, &out);
            }
            if !alive {
                return false;
            }
            if st.last_status != 0 {
                break;
            }
        }
    }
    true
}

#[cfg(unix)]
fn run_pipeline(pipeline: &str, st: &mut ShellState) -> (bool, String) {
    // Handle trailing `>> file` or `> file` redirection on the final stage.
    let mut redir_append = false;
    let mut redir_target: Option<String> = None;
    let pipe_str = if let Some(idx) = pipeline.rfind(">>") {
        redir_append = true;
        redir_target = Some(pipeline[idx + 2..].trim().to_string());
        pipeline[..idx].trim()
    } else if let Some(idx) = pipeline.rfind('>') {
        redir_target = Some(pipeline[idx + 1..].trim().to_string());
        pipeline[..idx].trim()
    } else {
        pipeline
    };

    let stages: Vec<&str> = pipe_str.split('|').map(|s| s.trim()).collect();
    let mut stdin_buf = String::new();
    for stage in stages {
        let args = split_shell_words(stage, st);
        if args.is_empty() {
            continue;
        }
        let (alive, out) = run_single_command(&args, &stdin_buf, st);
        if !alive {
            return (false, out);
        }
        stdin_buf = out;
    }

    if let Some(target_raw) = redir_target {
        let vpath = DarwinFs::normalize_virtual(&st.cwd, &target_raw, &st.home);
        let host = st.fs.to_host(&vpath).unwrap_or_else(|| {
            let rel = vpath
                .strip_prefix("/var/mobile/")
                .unwrap_or(vpath.trim_start_matches('/'));
            st.fs.data_root.join(rel)
        });
        let res = if redir_append {
            use std::io::Write as _;
            std::fs::OpenOptions::new()
                .create(true)
                .append(true)
                .open(&host)
                .and_then(|mut f| f.write_all(stdin_buf.as_bytes()))
        } else {
            std::fs::write(&host, stdin_buf.as_bytes())
        };
        if let Err(e) = res {
            st.last_status = 1;
            return (true, format!("zsh: {e}: {target_raw}\n"));
        }
        return (true, String::new());
    }

    (true, stdin_buf)
}

#[cfg(unix)]
fn run_single_command(args: &[String], stdin_buf: &str, st: &mut ShellState) -> (bool, String) {
    let cmd = args[0].as_str();
    st.last_status = 0;

    match cmd {
        "exit" | "logout" => (false, "logout\n\n[Process completed]\n".to_string()),
        "true" => (true, String::new()),
        "false" => {
            st.last_status = 1;
            (true, String::new())
        }
        "clear" | "reset" => (true, "\x1b[2J\x1b[H".to_string()),
        "help" => (
            true,
            "Darwin/iOS shell built-ins:\n  \
             ls, cd, pwd, cat, head, tail, grep, wc, find, stat, file, hexdump,\n  \
             echo, printf, env, export, unset, which, history, clear, stty,\n  \
             sw_vers, uname, sysctl, id, whoami, hostname, date, uptime, ps, df,\n  \
             mkdir, touch, cp, mv, rm, seq, basename, dirname, exit\n"
                .to_string(),
        ),
        "pwd" => (true, format!("{}\n", st.cwd)),
        "whoami" => (true, "mobile\n".to_string()),
        "hostname" => (true, "iPhone\n".to_string()),
        "id" => (
            true,
            "uid=501(mobile) gid=501(mobile) groups=501(mobile),250(_analyticsusers),299(systemusers)\n"
                .to_string(),
        ),
        "sw_vers" => {
            if args.iter().any(|a| a == "-productName") {
                (true, "iPhone OS\n".to_string())
            } else if args.iter().any(|a| a == "-productVersion") {
                (true, "27.0\n".to_string())
            } else if args.iter().any(|a| a == "-buildVersion") {
                (true, "24A437\n".to_string())
            } else {
                (
                    true,
                    "ProductName:\t\tiPhone OS\nProductVersion:\t\t27.0\nBuildVersion:\t\t24A437\n"
                        .to_string(),
                )
            }
        }
        "uname" => {
            let flags: String = args[1..]
                .iter()
                .filter(|a| a.starts_with('-'))
                .cloned()
                .collect();
            let out = if flags.contains('a') {
                "Darwin iPhone 27.0.0 Darwin Kernel Version 27.0.0: Thu Sep 10 13:05:00 PDT 2026; root:xnu-11417.0.0~1/RELEASE_ARM64_T8130 iPhone17,1\n"
            } else if flags.contains('m') {
                "iPhone17,1\n"
            } else if flags.contains('p') {
                "arm\n"
            } else if flags.contains('r') {
                "27.0.0\n"
            } else if flags.contains('n') {
                "iPhone\n"
            } else {
                "Darwin\n"
            };
            (true, out.to_string())
        }
        "sysctl" => {
            let table: &[(&str, &str)] = &[
                ("kern.ostype", "Darwin"),
                ("kern.osrelease", "27.0.0"),
                ("kern.osversion", "24A437"),
                ("kern.hostname", "iPhone"),
                ("hw.machine", "iPhone17,1"),
                ("hw.model", "D93AP"),
                ("hw.ncpu", "8"),
                ("hw.activecpu", "8"),
                ("hw.pagesize", "16384"),
                ("hw.memsize", "8589934592"),
            ];
            let quiet = args.iter().any(|a| a == "-n");
            let queries: Vec<&str> = args[1..]
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(|s| s.as_str())
                .collect();
            let mut out = String::new();
            if queries.is_empty() {
                for (k, v) in table {
                    out.push_str(&format!("{k}: {v}\n"));
                }
            } else {
                for q in queries {
                    if let Some((_, v)) = table.iter().find(|(k, _)| *k == q) {
                        if quiet {
                            out.push_str(&format!("{v}\n"));
                        } else {
                            out.push_str(&format!("{q}: {v}\n"));
                        }
                    } else {
                        st.last_status = 1;
                        out.push_str(&format!("sysctl: unknown oid '{q}'\n"));
                    }
                }
            }
            (true, out)
        }
        "stty" => {
            let ws = *st.winsize.lock().unwrap_or_else(|e| e.into_inner());
            if args.get(1).map(|s| s.as_str()) == Some("size") {
                (true, format!("{} {}\n", ws[0], ws[1]))
            } else {
                (
                    true,
                    format!(
                        "speed 38400 baud; {} rows; {} columns;\nlflags: icanon isig iexten echo echoe echok\n",
                        ws[0], ws[1]
                    ),
                )
            }
        }
        "date" => (true, format!("{} UTC 2026\n", format_darwin_login_time())),
        "uptime" => (true, "19:36  up 1 day,  4:12, 1 user, load averages: 1.12 1.05 0.98\n".to_string()),
        "ps" => {
            let show_all = args.iter().skip(1).any(|a| a.contains('a') || a.contains('x') || a.contains('e'));
            let procs = super::vpm_proc::snapshot_processes();
            if procs.is_empty() {
                (
                    true,
                    format!(
                        "  PID TTY           TIME CMD\n    1 ??         0:12.40 /sbin/launchd\n   64 ??         0:08.15 /System/Library/CoreServices/SpringBoard.app/SpringBoard\n {:4} {:<8}   0:00.04 -zsh\n",
                        st.pid, st.tty_short
                    ),
                )
            } else {
                let mut out = format!("{:>5} {:>5} {:>4} {:<6} {}\n", "PID", "PPID", "UID", "STAT", "CMD");
                for p in &procs {
                    if p.exited && !show_all {
                        continue;
                    }
                    let stat = if p.exited {
                        format!("Z({})", p.exit_status)
                    } else if p.suspend_count > 0 {
                        "T".to_string()
                    } else {
                        "R".to_string()
                    };
                    out.push_str(&format!(
                        "{:>5} {:>5} {:>4} {:<6} {}\n",
                        p.pid, p.ppid, p.cred.euid, stat, p.executable
                    ));
                }
                out.push_str(&format!(
                    "{:>5} {:>5} {:>4} {:<6} -zsh ({})\n",
                    st.pid, 1, 501, "S+", st.tty_short
                ));
                (true, out)
            }
        }
        "launchctl" => {
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("list");
            let filter = args.get(2).map(|s| s.as_str());
            let out = match sub {
                "list" | "services" | "print" => crate::mach_hub::format_services_report(filter),
                "storms" | "absent" => crate::mach_hub::format_storms_report(),
                "pending" => crate::mach_hub::format_ports_report(None),
                _ => "usage: launchctl <list|services|storms|pending> [filter]\n".to_string(),
            };
            (true, out)
        }
        "ports" | "xpc" => {
            let pid_filter = args.get(1).and_then(|s| s.parse::<u32>().ok());
            (true, crate::mach_hub::format_ports_report(pid_filter))
        }
        "kill" => {
            let mut sig = 15i32;
            let mut target_pid: Option<u32> = None;
            for a in &args[1..] {
                if let Some(rest) = a.strip_prefix('-') {
                    if let Ok(n) = rest.parse::<i32>() {
                        sig = n;
                    } else if rest.eq_ignore_ascii_case("KILL") {
                        sig = 9;
                    } else if rest.eq_ignore_ascii_case("TERM") {
                        sig = 15;
                    }
                } else if let Ok(p) = a.parse::<u32>() {
                    target_pid = Some(p);
                }
            }
            match target_pid {
                Some(pid) => match super::vpm_proc::kill_guest_process(pid, sig) {
                    Ok(()) => (true, format!("sent signal {sig} to pid {pid}\n")),
                    Err(e) => {
                        st.last_status = 1;
                        (true, format!("kill: {e}\n"))
                    }
                },
                None => {
                    st.last_status = 1;
                    (true, "usage: kill [-9|-15] <pid>\n".to_string())
                }
            }
        }
        "killall" => {
            let mut sig = 15i32;
            let mut names: Vec<&str> = Vec::new();
            for a in &args[1..] {
                if let Some(rest) = a.strip_prefix('-') {
                    if let Ok(n) = rest.parse::<i32>() {
                        sig = n;
                    } else if rest.eq_ignore_ascii_case("KILL") {
                        sig = 9;
                    }
                } else {
                    names.push(a.as_str());
                }
            }
            if names.is_empty() {
                st.last_status = 1;
                (true, "usage: killall [-9] <name>\n".to_string())
            } else {
                let procs = super::vpm_proc::snapshot_processes();
                let mut out = String::new();
                let mut matched = 0usize;
                for p in &procs {
                    if p.exited || p.pid <= 1 {
                        continue;
                    }
                    let leaf = p.executable.rsplit('/').next().unwrap_or(&p.executable);
                    if names.iter().any(|n| leaf.eq_ignore_ascii_case(n)) {
                        match super::vpm_proc::kill_guest_process(p.pid, sig) {
                            Ok(()) => {
                                matched += 1;
                                out.push_str(&format!("killed {} (pid {})\n", leaf, p.pid));
                            }
                            Err(e) => out.push_str(&format!("killall: {e}\n")),
                        }
                    }
                }
                if matched == 0 {
                    st.last_status = 1;
                    out.push_str(&format!("No matching processes belonging to you were found\n"));
                }
                (true, out)
            }
        }
        "hidutil" => {
            let send_touch = |finger: u32, phase: u32, x: f32, y: f32| {
                #[cfg(target_env = "ohos")]
                {
                    extern "C" {
                        fn hm_ios_simulator_touch_c(
                            finger: u32,
                            phase: u32,
                            norm_x: f32,
                            norm_y: f32,
                            time_ns: u64,
                        );
                    }
                    unsafe {
                        hm_ios_simulator_touch_c(finger, phase, x, y, 0);
                    }
                }
                #[cfg(not(target_env = "ohos"))]
                {
                    super::iokit_sim::inject_hid_touch(finger, phase, x, y, 0);
                }
            };
            let now_ns = || {
                std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_nanos() as u64)
                    .unwrap_or(0)
            };
            let sub = args.get(1).map(|s| s.as_str()).unwrap_or("");
            match sub {
                "home" => {
                    // iPhone17,1 uses the FaceID bottom-edge Home indicator swipe.
                    let steps = 18u64;
                    send_touch(0, 0, 0.5, 0.99);
                    for s in 1..steps {
                        std::thread::sleep(std::time::Duration::from_millis(8));
                        let t = s as f32 / steps as f32;
                        send_touch(0, 1, 0.5, 0.99 - 0.34 * t);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(8));
                    send_touch(0, 2, 0.5, 0.65);
                    (true, "hidutil: home swipe (0.500,0.990) -> (0.500,0.650)\n".to_string())
                }
                "lock" | "power" | "volup" | "voldown" => {
                    let usage: u32 = match sub {
                        "lock" | "power" => 0x30,
                        "volup" => 0xE9,
                        "voldown" => 0xEA,
                        _ => 0x40,
                    };
                    super::iokit_sim::inject_hid_button(0x0C, usage, true, now_ns());
                    std::thread::sleep(std::time::Duration::from_millis(60));
                    super::iokit_sim::inject_hid_button(0x0C, usage, false, now_ns());
                    (true, format!("hidutil: pressed {sub} (0x0c/0x{usage:02x})\n"))
                }
                "tap" if args.len() >= 4 => {
                    let x = args[2].parse::<f32>().unwrap_or(-1.0);
                    let y = args[3].parse::<f32>().unwrap_or(-1.0);
                    if x < 0.0 || y < 0.0 {
                        st.last_status = 1;
                        (true, "usage: hidutil tap <x> <y> (normalized 0..1 or pixels)\n".to_string())
                    } else {
                        let dm = super::iokit_sim::render_display_metrics();
                        let (w, h) = (dm.native_width, dm.native_height);
                        let nx = if x > 1.0 { (x / w.max(1) as f32).clamp(0.0, 1.0) } else { x };
                        let ny = if y > 1.0 { (y / h.max(1) as f32).clamp(0.0, 1.0) } else { y };
                        send_touch(0, 0, nx, ny);
                        std::thread::sleep(std::time::Duration::from_millis(50));
                        send_touch(0, 2, nx, ny);
                        (true, format!("hidutil: tap ({nx:.3}, {ny:.3})\n"))
                    }
                }
                "swipe" if args.len() >= 6 => {
                    let x1 = args[2].parse::<f32>().unwrap_or(0.5);
                    let y1 = args[3].parse::<f32>().unwrap_or(0.5);
                    let x2 = args[4].parse::<f32>().unwrap_or(0.5);
                    let y2 = args[5].parse::<f32>().unwrap_or(0.5);
                    let dur_ms = args.get(6).and_then(|s| s.parse::<u64>().ok()).unwrap_or(200).clamp(40, 2000);
                    let dm = super::iokit_sim::render_display_metrics();
                    let (w, h) = (dm.native_width, dm.native_height);
                    let norm = |v: f32, max: u32| if v > 1.0 { (v / max.max(1) as f32).clamp(0.0, 1.0) } else { v.clamp(0.0, 1.0) };
                    let (nx1, ny1, nx2, ny2) = (norm(x1, w), norm(y1, h), norm(x2, w), norm(y2, h));
                    let steps = (dur_ms / 8).clamp(4, 150);
                    send_touch(0, 0, nx1, ny1);
                    for s in 1..steps {
                        std::thread::sleep(std::time::Duration::from_millis(dur_ms / steps));
                        let t = s as f32 / steps as f32;
                        send_touch(0, 1, nx1 + (nx2 - nx1) * t, ny1 + (ny2 - ny1) * t);
                    }
                    std::thread::sleep(std::time::Duration::from_millis(dur_ms / steps));
                    send_touch(0, 2, nx2, ny2);
                    (true, format!("hidutil: swipe ({nx1:.3},{ny1:.3}) -> ({nx2:.3},{ny2:.3}) {dur_ms}ms\n"))
                }
                _ => {
                    st.last_status = 1;
                    (true, "usage: hidutil <home|lock|volup|voldown|tap x y|swipe x1 y1 x2 y2 [ms]>\n".to_string())
                }
            }
        }
        "uiopen" => {
            let list_only = args.iter().any(|a| a == "--list" || a == "-l");
            if list_only || args.len() < 2 {
                let root = super::vpm_proc::ios_root();
                let apps = crate::ios_apps::scan_ios_root_apps(Path::new(&root), None);
                let mut out = format!("{:<38} {}\n", "BUNDLE_ID", "NAME");
                for app in &apps {
                    out.push_str(&format!("{:<38} {}\n", app.bundle_id, app.name));
                }
                out.push_str(&format!("Total: {} apps\n", apps.len()));
                (true, out)
            } else {
                let target = args
                    .iter()
                    .skip(1)
                    .find(|a| !a.starts_with('-'))
                    .map(|s| s.as_str())
                    .unwrap_or("");
                if target.is_empty() {
                    st.last_status = 1;
                    (true, "usage: uiopen [--list | -b <bundle-id>]\n".to_string())
                } else {
                    let root = super::vpm_proc::ios_root();
                    let apps = crate::ios_apps::scan_ios_root_apps(Path::new(&root), None);
                    if let Some(app) = apps.iter().find(|a| {
                        a.bundle_id.eq_ignore_ascii_case(target)
                            || a.name.eq_ignore_ascii_case(target)
                    }) {
                        (
                            true,
                            format!(
                                "uiopen: found {} ({}) at {}\n",
                                app.bundle_id, app.name, app.app_path
                            ),
                        )
                    } else {
                        st.last_status = 1;
                        (true, format!("uiopen: app not found: {target}\n"))
                    }
                }
            }
        }
        "vma" => {
            match std::fs::read_to_string("/proc/self/maps") {
                Ok(maps) => {
                    let mut total = 0usize;
                    let mut by_kind: BTreeMap<String, usize> = BTreeMap::new();
                    for line in maps.lines() {
                        total += 1;
                        let label = line
                            .split_whitespace()
                            .nth(5)
                            .map(|p| {
                                if p.starts_with('/') {
                                    p.rsplit('/').next().unwrap_or(p).to_string()
                                } else {
                                    p.to_string()
                                }
                            })
                            .unwrap_or_else(|| "[anon]".to_string());
                        *by_kind.entry(label).or_insert(0) += 1;
                    }
                    let mut top: Vec<(String, usize)> = by_kind.into_iter().collect();
                    top.sort_by(|a, b| b.1.cmp(&a.1));
                    let mut out = format!("Total host VMAs: {total} (Linux limit ~65530)\n");
                    for (name, cnt) in top.iter().take(15) {
                        out.push_str(&format!("  {:>6}  {}\n", cnt, name));
                    }
                    (true, out)
                }
                Err(e) => {
                    st.last_status = 1;
                    (true, format!("vma: cannot read /proc/self/maps: {e}\n"))
                }
            }
        }
        "display" => {
            let procs = super::vpm_proc::snapshot_processes();
            let live_procs = procs.iter().filter(|p| !p.exited).count();
            let mem = super::sysctl::host_memory_pressure_snapshot();
            let ios_root = super::vpm_proc::ios_root();
            (
                true,
                format!(
                    "ios_root:       {}\nlive_procs:     {}\nhost_vmas:      {} / 65530\nmem_avail_mb:   {} / {}\nmemorystatus:   {}% (pressure={})\ntty_port:       127.0.0.1:{}\n",
                    ios_root,
                    live_procs,
                    mem.vma_count,
                    mem.mem_avail_kb / 1024,
                    mem.mem_total_kb / 1024,
                    mem.memorystatus_level,
                    mem.pressure_level,
                    IOS_TTY_SERVER_PORT
                ),
            )
        }
        "df" => (
            true,
            "Filesystem     Size   Used  Avail Capacity  Mounted on\n/dev/disk0s1s1 256Gi   98Gi  158Gi    39%   /\n/dev/disk0s1s2 256Gi   98Gi  158Gi    39%   /private/var\n"
                .to_string(),
        ),
        "history" => {
            let mut out = String::new();
            for (i, h) in st.history.iter().enumerate() {
                out.push_str(&format!("{:5}  {h}\n", i + 1));
            }
            (true, out)
        }
        "echo" => {
            let no_nl = args.get(1).map(|s| s.as_str()) == Some("-n");
            let start = if no_nl { 2 } else { 1 };
            let mut s = args[start..].join(" ");
            if !no_nl {
                s.push('\n');
            }
            (true, s)
        }
        "printf" => {
            let s = args.get(1).cloned().unwrap_or_default().replace("\\n", "\n").replace("\\t", "\t");
            (true, s)
        }
        "env" => {
            let mut out = String::new();
            for (k, v) in &st.env {
                out.push_str(&format!("{k}={v}\n"));
            }
            (true, out)
        }
        "export" => {
            for arg in &args[1..] {
                if let Some((k, v)) = arg.split_once('=') {
                    st.env.insert(k.to_string(), v.to_string());
                }
            }
            (true, String::new())
        }
        "unset" => {
            for arg in &args[1..] {
                st.env.remove(arg);
            }
            (true, String::new())
        }
        "which" => {
            let mut out = String::new();
            for arg in &args[1..] {
                if matches!(
                    arg.as_str(),
                    "zsh" | "sh" | "ls" | "cd" | "pwd" | "cat" | "grep" | "uname" | "sw_vers" | "sysctl" | "ps" | "id" | "env"
                ) {
                    out.push_str(&format!("/usr/bin/{arg}\n"));
                } else {
                    st.last_status = 1;
                    out.push_str(&format!("{arg} not found\n"));
                }
            }
            (true, out)
        }
        "basename" => {
            let p = args.get(1).map(|s| s.as_str()).unwrap_or("");
            let name = Path::new(p)
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            (true, format!("{name}\n"))
        }
        "dirname" => {
            let p = args.get(1).map(|s| s.as_str()).unwrap_or("");
            let parent = Path::new(p)
                .parent()
                .map(|n| n.display().to_string())
                .filter(|s| !s.is_empty())
                .unwrap_or_else(|| ".".to_string());
            (true, format!("{parent}\n"))
        }
        "seq" => {
            let nums: Vec<i64> = args[1..].iter().filter_map(|s| s.parse().ok()).collect();
            let (start, end) = match nums.as_slice() {
                [n] => (1, *n),
                [a, b] => (*a, *b),
                _ => (1, 0),
            };
            let mut out = String::new();
            for v in start..=end.min(start + 10_000) {
                out.push_str(&format!("{v}\n"));
            }
            (true, out)
        }
        "cd" => {
            let raw = args.get(1).map(|s| s.as_str()).unwrap_or("~");
            let vpath = DarwinFs::normalize_virtual(&st.cwd, raw, &st.home);
            if st.fs.is_virtual_dir(&vpath) {
                st.cwd = vpath.clone();
                st.env.insert("PWD".into(), vpath);
                (true, String::new())
            } else {
                st.last_status = 1;
                (true, format!("cd: no such file or directory: {raw}\n"))
            }
        }
        "ls" => {
            let mut long = false;
            let mut all = false;
            let mut human = false;
            let mut targets = Vec::new();
            for a in &args[1..] {
                if a.starts_with('-') && a.len() > 1 && !a.starts_with("--") {
                    if a.contains('l') {
                        long = true;
                    }
                    if a.contains('a') {
                        all = true;
                    }
                    if a.contains('h') {
                        human = true;
                    }
                } else if !a.starts_with("--") {
                    targets.push(a.as_str());
                }
            }
            let target = targets.first().copied().unwrap_or(".");
            let vpath = DarwinFs::normalize_virtual(&st.cwd, target, &st.home);
            match st.fs.list_virtual_dir(&vpath) {
                Ok(entries) => {
                    let mut out = String::new();
                    for (name, is_dir, len) in entries {
                        if !all && name.starts_with('.') {
                            continue;
                        }
                        if long {
                            let mode = if is_dir { "drwxr-xr-x" } else { "-rw-r--r--" };
                            let size_str = if human && len >= 1024 * 1024 {
                                format!("{:>5.1}M", len as f64 / (1024.0 * 1024.0))
                            } else if human && len >= 1024 {
                                format!("{:>5.1}K", len as f64 / 1024.0)
                            } else {
                                format!("{:>6}", len)
                            };
                            if is_dir {
                                out.push_str(&format!(
                                    "{mode}  1 mobile  staff {size_str} Dec  8 19:36 \x1b[1;34m{name}\x1b[0m\n"
                                ));
                            } else {
                                out.push_str(&format!(
                                    "{mode}  1 mobile  staff {size_str} Dec  8 19:36 {name}\n"
                                ));
                            }
                        } else if is_dir {
                            out.push_str(&format!("\x1b[1;34m{name}\x1b[0m  "));
                        } else {
                            out.push_str(&format!("{name}  "));
                        }
                    }
                    if !long && !out.is_empty() {
                        out.push('\n');
                    }
                    (true, out)
                }
                Err(e) => {
                    st.last_status = 1;
                    (true, format!("ls: {e}\n"))
                }
            }
        }
        "cat" => {
            if args.len() == 1 {
                return (true, stdin_buf.to_string());
            }
            let mut out = String::new();
            for a in &args[1..] {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
                match st.fs.to_host(&vpath).and_then(|p| std::fs::read(p).ok()) {
                    Some(bytes) => {
                        let s = String::from_utf8_lossy(&bytes);
                        out.push_str(&s);
                        if !s.ends_with('\n') {
                            out.push('\n');
                        }
                    }
                    None => {
                        st.last_status = 1;
                        out.push_str(&format!("cat: {a}: No such file or directory\n"));
                    }
                }
            }
            (true, out)
        }
        "head" | "tail" => {
            let mut n = 10usize;
            let mut file_arg = None;
            let mut i = 1;
            while i < args.len() {
                if args[i] == "-n" && i + 1 < args.len() {
                    n = args[i + 1].parse().unwrap_or(10);
                    i += 2;
                } else if let Some(rest) = args[i].strip_prefix('-') {
                    if let Ok(v) = rest.parse::<usize>() {
                        n = v;
                    }
                    i += 1;
                } else {
                    file_arg = Some(args[i].as_str());
                    i += 1;
                }
            }
            let content = if let Some(f) = file_arg {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, f, &st.home);
                match st.fs.to_host(&vpath).and_then(|p| std::fs::read(p).ok()) {
                    Some(b) => String::from_utf8_lossy(&b).into_owned(),
                    None => {
                        st.last_status = 1;
                        return (true, format!("{cmd}: {f}: No such file or directory\n"));
                    }
                }
            } else {
                stdin_buf.to_string()
            };
            let lines: Vec<&str> = content.lines().collect();
            let slice = if cmd == "head" {
                &lines[..n.min(lines.len())]
            } else {
                &lines[lines.len().saturating_sub(n)..]
            };
            let mut out = slice.join("\n");
            if !out.is_empty() {
                out.push('\n');
            }
            (true, out)
        }
        "grep" => {
            let ignore_case = args.iter().any(|a| a == "-i");
            let positional: Vec<&str> = args[1..]
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(|s| s.as_str())
                .collect();
            let Some(&pattern) = positional.first() else {
                st.last_status = 2;
                return (true, "usage: grep [-i] pattern [file]\n".to_string());
            };
            let content = if let Some(&f) = positional.get(1) {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, f, &st.home);
                match st.fs.to_host(&vpath).and_then(|p| std::fs::read(p).ok()) {
                    Some(b) => String::from_utf8_lossy(&b).into_owned(),
                    None => {
                        st.last_status = 2;
                        return (true, format!("grep: {f}: No such file or directory\n"));
                    }
                }
            } else {
                stdin_buf.to_string()
            };
            let pat_lc = pattern.to_ascii_lowercase();
            let mut out = String::new();
            for ln in content.lines() {
                let hit = if ignore_case {
                    ln.to_ascii_lowercase().contains(&pat_lc)
                } else {
                    ln.contains(pattern)
                };
                if hit {
                    out.push_str(ln);
                    out.push('\n');
                }
            }
            if out.is_empty() {
                st.last_status = 1;
            }
            (true, out)
        }
        "wc" => {
            let content = if let Some(f) = args.iter().skip(1).find(|a| !a.starts_with('-')) {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, f, &st.home);
                match st.fs.to_host(&vpath).and_then(|p| std::fs::read(p).ok()) {
                    Some(b) => String::from_utf8_lossy(&b).into_owned(),
                    None => {
                        st.last_status = 1;
                        return (true, format!("wc: {f}: No such file or directory\n"));
                    }
                }
            } else {
                stdin_buf.to_string()
            };
            let lines = content.lines().count();
            let words = content.split_whitespace().count();
            let bytes = content.len();
            (true, format!("{lines:8}{words:8}{bytes:8}\n"))
        }
        "mkdir" => {
            for a in args[1..].iter().filter(|a| !a.starts_with('-')) {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
                let rel = vpath
                    .strip_prefix("/var/mobile/")
                    .unwrap_or(vpath.trim_start_matches('/'));
                let host = st.fs.data_root.join(rel);
                if let Err(e) = std::fs::create_dir_all(&host) {
                    st.last_status = 1;
                    return (true, format!("mkdir: {a}: {e}\n"));
                }
            }
            (true, String::new())
        }
        "touch" => {
            for a in args[1..].iter().filter(|a| !a.starts_with('-')) {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
                let rel = vpath
                    .strip_prefix("/var/mobile/")
                    .unwrap_or(vpath.trim_start_matches('/'));
                let host = st.fs.data_root.join(rel);
                if let Err(e) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&host)
                {
                    st.last_status = 1;
                    return (true, format!("touch: {a}: {e}\n"));
                }
            }
            (true, String::new())
        }
        "rm" => {
            for a in args[1..].iter().filter(|a| !a.starts_with('-')) {
                let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
                let Some(host) = st.fs.to_host(&vpath) else {
                    st.last_status = 1;
                    return (true, format!("rm: {a}: No such file or directory\n"));
                };
                let res = if host.is_dir() {
                    std::fs::remove_dir_all(&host)
                } else {
                    std::fs::remove_file(&host)
                };
                if let Err(e) = res {
                    st.last_status = 1;
                    return (true, format!("rm: {a}: {e}\n"));
                }
            }
            (true, String::new())
        }
        "cp" | "mv" => {
            let pos: Vec<&str> = args[1..]
                .iter()
                .filter(|a| !a.starts_with('-'))
                .map(|s| s.as_str())
                .collect();
            if pos.len() < 2 {
                st.last_status = 1;
                return (true, format!("usage: {cmd} source target\n"));
            }
            let src_v = DarwinFs::normalize_virtual(&st.cwd, pos[0], &st.home);
            let dst_v = DarwinFs::normalize_virtual(&st.cwd, pos[1], &st.home);
            let Some(src_h) = st.fs.to_host(&src_v) else {
                st.last_status = 1;
                return (true, format!("{cmd}: {}: No such file or directory\n", pos[0]));
            };
            let dst_rel = dst_v
                .strip_prefix("/var/mobile/")
                .unwrap_or(dst_v.trim_start_matches('/'));
            let dst_h = st.fs.data_root.join(dst_rel);
            let res = if cmd == "cp" {
                std::fs::copy(&src_h, &dst_h).map(|_| ())
            } else {
                std::fs::rename(&src_h, &dst_h)
            };
            if let Err(e) = res {
                st.last_status = 1;
                return (true, format!("{cmd}: {e}\n"));
            }
            (true, String::new())
        }
        "stat" => {
            let Some(a) = args.get(1) else {
                st.last_status = 1;
                return (true, "usage: stat file\n".to_string());
            };
            let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
            match st.fs.to_host(&vpath).and_then(|p| std::fs::metadata(p).ok()) {
                Some(m) => (
                    true,
                    format!(
                        "  File: {vpath}\n  Size: {}\tType: {}\n",
                        m.len(),
                        if m.is_dir() { "directory" } else { "regular file" }
                    ),
                ),
                None => {
                    st.last_status = 1;
                    (true, format!("stat: {a}: No such file or directory\n"))
                }
            }
        }
        "file" => {
            let Some(a) = args.get(1) else {
                st.last_status = 1;
                return (true, "usage: file path\n".to_string());
            };
            let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
            let Some(host) = st.fs.to_host(&vpath) else {
                st.last_status = 1;
                return (true, format!("{a}: cannot open (No such file or directory)\n"));
            };
            if host.is_dir() {
                return (true, format!("{a}: directory\n"));
            }
            let bytes = std::fs::read(&host).unwrap_or_default();
            let kind = if bytes.starts_with(&[0xcf, 0xfa, 0xed, 0xfe]) {
                "Mach-O 64-bit arm64"
            } else if bytes.starts_with(b"\x89PNG\r\n\x1a\n") {
                "PNG image data"
            } else if bytes.starts_with(b"bplist00") {
                "Apple binary property list"
            } else if bytes.starts_with(b"ttcf") || bytes.starts_with(&[0, 1, 0, 0]) {
                "TrueType font data"
            } else if bytes.iter().all(|&b| b.is_ascii()) {
                "ASCII text"
            } else {
                "data"
            };
            (true, format!("{a}: {kind}\n"))
        }
        "hexdump" => {
            let Some(a) = args.iter().skip(1).find(|a| !a.starts_with('-')) else {
                st.last_status = 1;
                return (true, "usage: hexdump file\n".to_string());
            };
            let vpath = DarwinFs::normalize_virtual(&st.cwd, a, &st.home);
            let Some(bytes) = st.fs.to_host(&vpath).and_then(|p| std::fs::read(p).ok()) else {
                st.last_status = 1;
                return (true, format!("hexdump: {a}: No such file or directory\n"));
            };
            let mut out = String::new();
            for (row, chunk) in bytes.iter().take(256).collect::<Vec<_>>().chunks(16).enumerate() {
                out.push_str(&format!("{:08x}  ", row * 16));
                for (i, &&b) in chunk.iter().enumerate() {
                    out.push_str(&format!("{b:02x} "));
                    if i == 7 {
                        out.push(' ');
                    }
                }
                out.push('\n');
            }
            (true, out)
        }
        "find" => {
            let root_arg = args.get(1).map(|s| s.as_str()).unwrap_or(".");
            let vroot = DarwinFs::normalize_virtual(&st.cwd, root_arg, &st.home);
            let mut out = String::new();
            let mut stack = vec![(vroot, 0usize)];
            let mut limit = 200usize;
            while let Some((cur, depth)) = stack.pop() {
                out.push_str(&format!("{cur}\n"));
                limit = limit.saturating_sub(1);
                if limit == 0 || depth >= 3 {
                    continue;
                }
                if let Ok(entries) = st.fs.list_virtual_dir(&cur) {
                    for (name, is_dir, _) in entries.into_iter().rev() {
                        let child = if cur == "/" {
                            format!("/{name}")
                        } else {
                            format!("{cur}/{name}")
                        };
                        if is_dir {
                            stack.push((child, depth + 1));
                        } else if limit > 0 {
                            out.push_str(&format!("{child}\n"));
                            limit = limit.saturating_sub(1);
                        }
                    }
                }
            }
            (true, out)
        }
        other => {
            // Optional fallback to host /system/bin/sh for commands outside built-ins
            let shell_bin = if Path::new("/system/bin/sh").is_file() {
                "/system/bin/sh"
            } else {
                "/bin/sh"
            };
            let host_cwd = st.fs.to_host(&st.cwd).unwrap_or_else(|| st.fs.data_root.clone());
            match std::process::Command::new(shell_bin)
                .arg("-c")
                .arg(args.join(" "))
                .current_dir(host_cwd)
                .output()
            {
                Ok(out) => {
                    st.last_status = out.status.code().unwrap_or(1);
                    let mut combined = String::from_utf8_lossy(&out.stdout).into_owned();
                    combined.push_str(&String::from_utf8_lossy(&out.stderr));
                    (true, combined)
                }
                Err(_) => {
                    st.last_status = 127;
                    (true, format!("zsh: command not found: {other}\n"))
                }
            }
        }
    }
}

/// Loopback TCP port exposing the iOS Darwin TTY & remote command shell inside
/// `fun.oboard.harmonios`. Forward with `hdc fport tcp:<local> tcp:48492` or
/// connect via `harmonios shell`.
pub const IOS_TTY_SERVER_PORT: u16 = 48492;

#[cfg(unix)]
pub(crate) fn start_ios_tty_server() -> bool {
    use std::net::TcpListener;
    use std::sync::OnceLock;
    static STARTED: OnceLock<bool> = OnceLock::new();
    *STARTED.get_or_init(|| {
        let addr = format!("127.0.0.1:{IOS_TTY_SERVER_PORT}");
        let Ok(listener) = TcpListener::bind(&addr) else {
            return false;
        };
        let spawned = std::thread::Builder::new()
            .name("hm-ios-tty-server".into())
            .spawn(move || {
                static NEXT_TTY_SESSION: std::sync::atomic::AtomicU32 =
                    std::sync::atomic::AtomicU32::new(100);
                for incoming in listener.incoming() {
                    let Ok(stream) = incoming else {
                        continue;
                    };
                    let sid = NEXT_TTY_SESSION.fetch_add(1, Ordering::Relaxed);
                    let _ = std::thread::Builder::new()
                        .name(format!("hm-ios-tty-{sid}"))
                        .spawn(move || handle_tcp_tty_client(stream, sid));
                }
            })
            .is_ok();
        spawned
    })
}

#[cfg(unix)]
fn handle_tcp_tty_client(mut stream: std::net::TcpStream, sid: u32) {
    use std::io::{Read, Write};
    use std::os::unix::io::AsRawFd;

    let _ = stream.set_nodelay(true);
    let _ = stream.set_read_timeout(Some(std::time::Duration::from_secs(2)));

    // Read optional 1-line handshake: `EXEC <cmd>\n` or `TTY <cols> <rows>\n`.
    let mut header = Vec::with_capacity(128);
    let mut byte = [0u8; 1];
    let mut got_newline = false;
    while header.len() < 4096 {
        match stream.read(&mut byte) {
            Ok(0) => return,
            Ok(_) => {
                if byte[0] == b'\n' {
                    got_newline = true;
                    break;
                }
                if byte[0] != b'\r' {
                    header.push(byte[0]);
                }
            }
            Err(_) => break,
        }
    }
    let _ = stream.set_read_timeout(None);

    let line = if got_newline {
        String::from_utf8_lossy(&header).into_owned()
    } else {
        String::new()
    };

    if let Some(cmd) = line.strip_prefix("EXEC ") {
        let fs = DarwinFs::detect();
        let home = "/var/mobile".to_string();
        let mut env = BTreeMap::new();
        env.insert("USER".into(), "mobile".into());
        env.insert("LOGNAME".into(), "mobile".into());
        env.insert("HOME".into(), home.clone());
        env.insert("PWD".into(), home.clone());
        env.insert("SHELL".into(), "/bin/zsh".into());
        env.insert("TERM".into(), "xterm-256color".into());
        env.insert(
            "PATH".into(),
            "/usr/local/sbin:/usr/local/bin:/usr/sbin:/usr/bin:/sbin:/bin".into(),
        );
        let mut st = ShellState {
            fs,
            cwd: home.clone(),
            home,
            tty_short: format!("ttys{:03}", sid % 1000),
            pid: 9000 + (sid % 1000),
            winsize: Arc::new(Mutex::new([24, 80, 0, 0])),
            termios: Arc::new(Mutex::new(default_darwin_termios())),
            env,
            history: Vec::new(),
            last_status: 0,
        };
        for semi_seg in cmd.split(';') {
            for part in semi_seg.split("&&") {
                let trimmed = part.trim();
                if trimmed.is_empty() {
                    continue;
                }
                let (alive, out) = run_pipeline(trimmed, &mut st);
                if !out.is_empty() {
                    let _ = stream.write_all(out.as_bytes());
                }
                if !alive || st.last_status != 0 {
                    break;
                }
            }
        }
        let _ = stream.flush();
        let _ = stream.shutdown(std::net::Shutdown::Write);
        return;
    }

    let mut cols: u16 = 80;
    let mut rows: u16 = 24;
    if let Some(rest) = line.strip_prefix("TTY ") {
        let mut parts = rest.split_whitespace();
        if let Some(c) = parts.next().and_then(|s| s.parse::<u16>().ok()) {
            cols = c.clamp(20, 500);
        }
        if let Some(r) = parts.next().and_then(|s| s.parse::<u16>().ok()) {
            rows = r.clamp(5, 200);
        }
    }

    let raw_fd = stream.as_raw_fd();
    let tty_short = format!("ttys{:03}", sid % 1000);
    let winsize = Arc::new(Mutex::new([rows, cols, 0, 0]));
    let termios = Arc::new(Mutex::new(default_darwin_termios()));
    let kill = AtomicBool::new(false);
    run_ios_shell(raw_fd, 9000 + (sid % 1000), &tty_short, winsize, termios, &kill);
}

#[cfg(all(test, unix))]
mod tests {
    use super::*;
    use std::ffi::c_void;

    unsafe extern "C" fn test_copy_in(
        _ctx: *const c_void,
        src: u64,
        dst: *mut u8,
        len: usize,
    ) -> u32 {
        std::ptr::copy_nonoverlapping(src as *const u8, dst, len);
        0
    }

    unsafe extern "C" fn test_copy_out(
        _ctx: *const c_void,
        dst: u64,
        src: *const u8,
        len: usize,
    ) -> u32 {
        std::ptr::copy_nonoverlapping(src, dst as *mut u8, len);
        0
    }

    #[test]
    fn virtual_pty_open_ioctl_and_ios_shell_roundtrip() {
        let mut process = Process::new(1000, 1, 1);
        process.copy_in = Some(test_copy_in);
        process.copy_out = Some(test_copy_out);

        let master = open_ptmx(&process).expect("open_ptmx");
        let mut name_buf = [0u8; 128];
        let mut frame = TrapFrame {
            number: 54,
            arguments: [
                u64::from(master),
                u64::from(TIOCPTYGNAME),
                name_buf.as_mut_ptr() as u64,
                0,
                0,
                0,
                0,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert!(ioctl(&process, &mut frame));
        assert_eq!(frame.nzcv, 0);
        let name_end = name_buf.iter().position(|&b| b == 0).unwrap();
        assert_eq!(&name_buf[..name_end], b"/dev/ttys000");

        let slave = open_slave(&process, &name_buf[..name_end]).expect("open_slave");
        assert_ne!(master, slave);

        // Set & get window size
        let ws_in: [u16; 4] = [40, 100, 0, 0];
        let mut frame_sw = TrapFrame {
            number: 54,
            arguments: [
                u64::from(master),
                u64::from(TIOCSWINSZ),
                ws_in.as_ptr() as u64,
                0,
                0,
                0,
                0,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert!(ioctl(&process, &mut frame_sw));
        let mut ws_out = [0u16; 4];
        let mut frame_gw = TrapFrame {
            number: 54,
            arguments: [
                u64::from(slave),
                u64::from(TIOCGWINSZ),
                ws_out.as_mut_ptr() as u64,
                0,
                0,
                0,
                0,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert!(ioctl(&process, &mut frame_gw));
        assert_eq!(ws_out, ws_in);

        // Spawn iOS shell
        let mut child_pid = 0i32;
        let mut frame_sp = TrapFrame {
            number: 244,
            arguments: [&mut child_pid as *mut i32 as u64, 0, 0, 0, 0, 0, 0, 0],
            result: [0; 2],
            nzcv: 0,
        };
        assert!(posix_spawn(&process, &mut frame_sp));
        assert_eq!(frame_sp.nzcv, 0);
        assert!(child_pid >= 2000);

        let master_host = process.files.host(master).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = write_all_fd(
            master_host,
            b"sw_vers -productName\rstty size\recho ios_ok | grep ios_ok\rexit\r",
        );
        std::thread::sleep(std::time::Duration::from_millis(160));
        let mut collected = vec![0u8; 8192];
        let n = unsafe { read(master_host, collected.as_mut_ptr(), collected.len()) };
        assert!(n > 0);
        let text = String::from_utf8_lossy(&collected[..n as usize]);
        assert!(text.contains("Last login:"), "iOS login banner missing: {text}");
        assert!(text.contains("mobile% "), "iOS zsh prompt missing: {text}");
        assert!(text.contains("iPhone OS"), "sw_vers output missing: {text}");
        assert!(text.contains("40 100"), "stty size mismatch: {text}");
        assert!(text.contains("ios_ok"), "pipe output missing: {text}");

        // wait4 should reap the exited child
        let mut status = -1i32;
        let mut frame_w = TrapFrame {
            number: 7,
            arguments: [
                child_pid as u64,
                &mut status as *mut i32 as u64,
                u64::from(WNOHANG),
                0,
                0,
                0,
                0,
                0,
            ],
            result: [0; 2],
            nzcv: 0,
        };
        assert!(wait4(&process, &mut frame_w));
        assert_eq!(frame_w.result[0], child_pid as u64);
        assert_eq!(status, 0);

        on_close(&process, master);
    }
}

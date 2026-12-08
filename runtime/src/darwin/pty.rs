//! Userspace virtual PTY (`openpty` / `/dev/ptmx` / `/dev/ttysNNN`), `ioctl`
//! (`TIOC*`), and `posix_spawn` / `wait4` / `kill` interactive shell bridge.
//!
//! HarmonyOS application sandboxes deny access to `/dev/ptmx` via SELinux,
//! and multi-threaded host processes cannot safely `fork()`. Backing each
//! Darwin PTY with a host `AF_UNIX` `SOCK_STREAM` socketpair gives guests a
//! real bidirectional descriptor compatible with `read`, `write`, `fcntl`,
//! `poll`, `select`, and `kevent`/`DispatchSourceRead`, while running an
//! interactive terminal shell thread attached to the slave end.

use super::abi::Errno;
use super::{Process, TrapFrame};
use std::collections::BTreeMap;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};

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
    winsize: [u16; 4], // row, col, xpixel, ypixel
    termios: [u8; DARWIN_TERMIOS_SIZE],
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
    t[32] = 0x04; // VEOF
    t[35] = 0x7f; // VERASE
    t[40] = 0x03; // VINTR
    t[41] = 0x1c; // VQUIT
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
    // st_uid (u32 @ 16): SANDBOX_UID = 2000
    out[16..20].copy_from_slice(&2000u32.to_le_bytes());
    // st_gid (u32 @ 20): tty group = 4
    out[20..24].copy_from_slice(&4u32.to_le_bytes());
    // st_rdev (u32 @ 24): major 16, minor id
    out[24..28].copy_from_slice(&((16u32 << 24) | id).to_le_bytes());
}

pub(crate) fn stat_tty_path(process: &Process, path: &[u8], out: &mut [u8; 144]) -> bool {
    if is_ptmx_path(path) {
        fill_darwin_tty_stat(0, out);
        return true;
    }
    if !is_slave_tty_path(path) {
        return false;
    }
    let normalized = path.strip_prefix(b"/private").unwrap_or(path);
    let Ok(target_name) = std::str::from_utf8(normalized) else {
        return false;
    };
    let table = process.pty.inner.lock().unwrap();
    if let Some(entry) = table.entries.iter().find(|e| e.name == target_name) {
        fill_darwin_tty_stat(entry.id, out);
        return true;
    }
    false
}

pub(crate) fn stat_tty_fd(process: &Process, guest_fd: u32, out: &mut [u8; 144]) -> bool {
    let table = process.pty.inner.lock().unwrap();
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
    let table = process.pty.inner.lock().unwrap();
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
    let mut table = process.pty.inner.lock().unwrap();
    let id = table.next_id;
    table.next_id = table.next_id.wrapping_add(1);
    table.entries.push(PtyEntry {
        id,
        name: format!("/dev/ttys{:03}", id),
        master_guest_fd,
        master_host_fd: sv[0],
        slave_host_fd: sv[1],
        slave_guest_fds: Vec::new(),
        winsize: [24, 80, 0, 0],
        termios: default_darwin_termios(),
        pgrp: process.pid as i32,
        child_pid: None,
        child_exited: Arc::new(AtomicBool::new(false)),
        child_kill: Arc::new(AtomicBool::new(false)),
    });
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
    let mut table = process.pty.inner.lock().unwrap();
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
    let mut table = process.pty.inner.lock().unwrap();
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

    // Non-TTY FIONBIO / FIONREAD can apply to sockets or PTYs.
    if req == FIONBIO {
        return process.complete_bsd_ok(frame, 0);
    }
    if req == FIONREAD {
        if let Some(copy_out) = process.copy_out {
            let zero = 0i32.to_le_bytes();
            let _ = unsafe { copy_out(process.host_context, arg, zero.as_ptr(), zero.len()) };
        }
        return process.complete_bsd_ok(frame, 0);
    }

    let mut table = process.pty.inner.lock().unwrap();
    let Some(entry) = find_entry_mut(&mut table, fd) else {
        // Non-PTY descriptors (e.g. stdout/stderr isatty()) must receive ENOTTY.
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
            let mut raw = [0u8; 8];
            for (i, &v) in entry.winsize.iter().enumerate() {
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
            for i in 0..4 {
                entry.winsize[i] = u16::from_le_bytes([raw[i * 2], raw[i * 2 + 1]]);
            }
            process.complete_bsd_ok(frame, 0)
        }
        TIOCGETA => {
            let Some(copy_out) = process.copy_out else {
                return process.complete_bsd_errno(frame, Errno::Efault);
            };
            if unsafe {
                copy_out(
                    process.host_context,
                    arg,
                    entry.termios.as_ptr(),
                    entry.termios.len(),
                )
            } != 0
            {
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
            entry.termios = raw;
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
    let mut table = process.pty.inner.lock().unwrap();
    // Pick the most recently opened PTY that does not yet have an active child.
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
        .name(format!("hm-pty-shell-{child_pid}"))
        .spawn(move || {
            run_builtin_shell(shell_fd, &kill);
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

    let mut table = process.pty.inner.lock().unwrap();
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
    let table = process.pty.inner.lock().unwrap();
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
    if target == process.pid {
        return process.complete_bsd_ok(frame, 0);
    }
    process.complete_bsd_errno(frame, Errno::Esrch)
}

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
fn initial_shell_dir() -> PathBuf {
    for candidate in [
        "/data/storage/el2/base/files",
        "/var/mobile",
        ".",
    ] {
        let p = Path::new(candidate);
        if p.is_dir() {
            return p.to_path_buf();
        }
    }
    std::env::current_dir().unwrap_or_else(|_| PathBuf::from("/"))
}

#[cfg(unix)]
fn format_prompt(cwd: &Path, home: &Path) -> String {
    let display = if let Ok(rel) = cwd.strip_prefix(home) {
        if rel.as_os_str().is_empty() {
            "~".to_string()
        } else {
            format!("~/{}", rel.display())
        }
    } else {
        cwd.display().to_string()
    };
    format!("\x1b[1;32mmobile@harmonios\x1b[0m:\x1b[1;34m{display}\x1b[0m$ ")
}

#[cfg(unix)]
fn run_builtin_shell(fd: i32, kill: &AtomicBool) {
    let home = initial_shell_dir();
    let mut cwd = home.clone();
    let mut env_vars: BTreeMap<String, String> = BTreeMap::from([
        ("USER".into(), "mobile".into()),
        ("HOME".into(), home.display().to_string()),
        ("TERM".into(), "xterm-256color".into()),
        ("SHELL".into(), "/bin/sh".into()),
        ("LANG".into(), "en_US.UTF-8".into()),
    ]);

    let banner = "\x1b[1;36mHarmonios Shell\x1b[0m (iOS Terminal PTY)\nType 'help' for available commands.\n";
    if !write_crlf(fd, banner) {
        return;
    }
    if !write_all_fd(fd, format_prompt(&cwd, &home).as_bytes()) {
        return;
    }

    let mut line = Vec::<u8>::new();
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
            match b {
                b'\r' | b'\n' => {
                    if !write_all_fd(fd, b"\r\n") {
                        return;
                    }
                    let cmd = String::from_utf8_lossy(&line).trim().to_string();
                    line.clear();
                    if !cmd.is_empty() {
                        if !execute_shell_command(fd, &cmd, &mut cwd, &home, &mut env_vars) {
                            return;
                        }
                    }
                    if !write_all_fd(fd, format_prompt(&cwd, &home).as_bytes()) {
                        return;
                    }
                }
                0x7f | 0x08 => {
                    if line.pop().is_some() && !write_all_fd(fd, b"\x08 \x08") {
                        return;
                    }
                }
                0x03 => {
                    // Ctrl+C
                    line.clear();
                    if !write_all_fd(fd, b"^C\r\n") {
                        return;
                    }
                    if !write_all_fd(fd, format_prompt(&cwd, &home).as_bytes()) {
                        return;
                    }
                }
                0x04 => {
                    // Ctrl+D on empty line exits
                    if line.is_empty() {
                        let _ = write_crlf(fd, "logout\n");
                        return;
                    }
                }
                0x0c => {
                    // Ctrl+L clears screen
                    if !write_all_fd(fd, b"\x1b[2J\x1b[H") {
                        return;
                    }
                    if !write_all_fd(fd, format_prompt(&cwd, &home).as_bytes()) {
                        return;
                    }
                    if !write_all_fd(fd, &line) {
                        return;
                    }
                }
                0x20..=0x7e => {
                    line.push(b);
                    if !write_all_fd(fd, &[b]) {
                        return;
                    }
                }
                _ => {}
            }
        }
    }
}

#[cfg(unix)]
fn execute_shell_command(
    fd: i32,
    cmd_line: &str,
    cwd: &mut PathBuf,
    home: &Path,
    env_vars: &mut BTreeMap<String, String>,
) -> bool {
    let parts: Vec<&str> = cmd_line.split_whitespace().collect();
    if parts.is_empty() {
        return true;
    }
    match parts[0] {
        "exit" | "logout" => {
            let _ = write_crlf(fd, "logout\n");
            return false;
        }
        "help" => {
            let _ = write_crlf(
                fd,
                "Built-in commands:\n  help, pwd, cd, ls, cat, echo, uname, id, whoami, hostname, env, mkdir, touch, rm, clear, exit\n",
            );
        }
        "clear" => {
            let _ = write_all_fd(fd, b"\x1b[2J\x1b[H");
        }
        "pwd" => {
            let _ = write_crlf(fd, &format!("{}\n", cwd.display()));
        }
        "whoami" => {
            let _ = write_crlf(fd, "mobile\n");
        }
        "hostname" => {
            let _ = write_crlf(fd, "harmonios\n");
        }
        "id" => {
            let _ = write_crlf(fd, "uid=2000(mobile) gid=20(staff) groups=20(staff)\n");
        }
        "uname" => {
            let all = parts.iter().any(|&a| a == "-a");
            let out = if all {
                "Darwin harmonios 27.0.0 Darwin Kernel Version 27.0.0 arm64\n"
            } else {
                "Darwin\n"
            };
            let _ = write_crlf(fd, out);
        }
        "echo" => {
            let msg = if parts.len() > 1 {
                parts[1..].join(" ")
            } else {
                String::new()
            };
            let _ = write_crlf(fd, &format!("{msg}\n"));
        }
        "env" => {
            for (k, v) in env_vars.iter() {
                let _ = write_crlf(fd, &format!("{k}={v}\n"));
            }
        }
        "cd" => {
            let target = match parts.get(1).copied() {
                None | Some("~") => home.to_path_buf(),
                Some(p) if p.starts_with('/') => PathBuf::from(p),
                Some(p) => cwd.join(p),
            };
            match std::fs::canonicalize(&target) {
                Ok(real) if real.is_dir() => *cwd = real,
                Ok(_) => {
                    let _ = write_crlf(fd, &format!("cd: not a directory: {}\n", target.display()));
                }
                Err(e) => {
                    let _ = write_crlf(fd, &format!("cd: {}: {e}\n", target.display()));
                }
            }
        }
        "ls" => {
            let target = parts
                .iter()
                .skip(1)
                .find(|a| !a.starts_with('-'))
                .map(|p| {
                    if p.starts_with('/') {
                        PathBuf::from(p)
                    } else {
                        cwd.join(p)
                    }
                })
                .unwrap_or_else(|| cwd.clone());
            match std::fs::read_dir(&target) {
                Ok(entries) => {
                    let mut names: Vec<(String, bool)> = entries
                        .flatten()
                        .map(|e| {
                            let is_dir = e.file_type().map(|t| t.is_dir()).unwrap_or(false);
                            (e.file_name().to_string_lossy().into_owned(), is_dir)
                        })
                        .collect();
                    names.sort_by(|a, b| a.0.cmp(&b.0));
                    for (name, is_dir) in names {
                        if is_dir {
                            let _ = write_crlf(fd, &format!("\x1b[1;34m{name}/\x1b[0m\n"));
                        } else {
                            let _ = write_crlf(fd, &format!("{name}\n"));
                        }
                    }
                }
                Err(e) => {
                    let _ = write_crlf(fd, &format!("ls: {}: {e}\n", target.display()));
                }
            }
        }
        "cat" => {
            if let Some(arg) = parts.get(1) {
                let target = if arg.starts_with('/') {
                    PathBuf::from(arg)
                } else {
                    cwd.join(arg)
                };
                match std::fs::read(&target) {
                    Ok(bytes) => {
                        let s = String::from_utf8_lossy(&bytes);
                        let _ = write_crlf(fd, &s);
                        if !s.ends_with('\n') {
                            let _ = write_crlf(fd, "\n");
                        }
                    }
                    Err(e) => {
                        let _ = write_crlf(fd, &format!("cat: {}: {e}\n", target.display()));
                    }
                }
            }
        }
        "mkdir" => {
            if let Some(arg) = parts.get(1) {
                let target = if arg.starts_with('/') {
                    PathBuf::from(arg)
                } else {
                    cwd.join(arg)
                };
                if let Err(e) = std::fs::create_dir_all(&target) {
                    let _ = write_crlf(fd, &format!("mkdir: {}: {e}\n", target.display()));
                }
            }
        }
        "touch" => {
            if let Some(arg) = parts.get(1) {
                let target = if arg.starts_with('/') {
                    PathBuf::from(arg)
                } else {
                    cwd.join(arg)
                };
                if let Err(e) = std::fs::OpenOptions::new()
                    .create(true)
                    .append(true)
                    .open(&target)
                {
                    let _ = write_crlf(fd, &format!("touch: {}: {e}\n", target.display()));
                }
            }
        }
        "rm" => {
            if let Some(arg) = parts.iter().skip(1).find(|a| !a.starts_with('-')) {
                let target = if arg.starts_with('/') {
                    PathBuf::from(arg)
                } else {
                    cwd.join(arg)
                };
                let res = if target.is_dir() {
                    std::fs::remove_dir_all(&target)
                } else {
                    std::fs::remove_file(&target)
                };
                if let Err(e) = res {
                    let _ = write_crlf(fd, &format!("rm: {}: {e}\n", target.display()));
                }
            }
        }
        other => {
            // Try running via native /system/bin/sh or /bin/sh if sandbox allows.
            let shell_bin = if Path::new("/system/bin/sh").is_file() {
                "/system/bin/sh"
            } else {
                "/bin/sh"
            };
            match std::process::Command::new(shell_bin)
                .arg("-c")
                .arg(cmd_line)
                .current_dir(&*cwd)
                .output()
            {
                Ok(out) => {
                    if !out.stdout.is_empty() {
                        let _ = write_crlf(fd, &String::from_utf8_lossy(&out.stdout));
                    }
                    if !out.stderr.is_empty() {
                        let _ = write_crlf(fd, &String::from_utf8_lossy(&out.stderr));
                    }
                }
                Err(_) => {
                    let _ = write_crlf(fd, &format!("sh: {other}: command not found\n"));
                }
            }
        }
    }
    true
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
    fn virtual_pty_open_ioctl_and_shell_roundtrip() {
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

        // Spawn interactive shell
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

        // Read welcome banner + run `echo hello` + `exit`
        let master_host = process.files.host(master).unwrap();
        std::thread::sleep(std::time::Duration::from_millis(80));
        let _ = write_all_fd(master_host, b"echo hello_pty\rexit\r");
        std::thread::sleep(std::time::Duration::from_millis(120));
        let mut collected = vec![0u8; 4096];
        let n = unsafe { read(master_host, collected.as_mut_ptr(), collected.len()) };
        assert!(n > 0);
        let text = String::from_utf8_lossy(&collected[..n as usize]);
        assert!(text.contains("Harmonios Shell"), "banner missing: {text}");
        assert!(text.contains("hello_pty"), "echo output missing: {text}");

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

//! The macOS host backend: everything `harmonios_runtime` needs from a host.
//!
//! The Rust runtime is a Darwin kernel model, not a program. It asks its host
//! for guest memory access, a clock, console output, descriptors and a way to map
//! memory. On HarmonyOS that host is `native/platform/*.cpp`; here it is this
//! module. It stays deliberately thin: no guest policy and no fallbacks that
//! could make a broken run look alive.
//!
//! Guest memory access goes through `signals::check`, which refuses any address
//! outside a published guest region. That is the same rule as the device's
//! `hm_guest_copy_in`/`copy_out`, and it is what turns a wild guest pointer into
//! a Darwin `EFAULT` instead of an unexplained host crash.

use crate::signals;
use harmonios_runtime::darwin::{
    hm_process_create, hm_process_destroy, hm_process_set_clock, hm_process_set_console,
    hm_process_set_display, hm_process_set_file_io, hm_process_set_file_mutation,
    hm_process_set_file_stat, hm_process_set_files, hm_process_set_getentropy,
    hm_process_set_memory, hm_process_set_vm_deallocate, hm_process_set_vm_map,
    hm_process_set_vm_protect, Process,
};
use std::ffi::c_void;
use std::fs::{File, OpenOptions};
use std::io::Write;
use std::os::fd::AsRawFd;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

/// Guest display geometry. iOS points, taken from the tested device session so
/// `UIScreen`/safe-area arithmetic has the same inputs as on the phone.
const DISPLAY_WIDTH: u32 = 1272;
const DISPLAY_HEIGHT: u32 = 2860;
const DISPLAY_SCALE: f32 = 3.5;

pub struct Config {
    pub log: Option<PathBuf>,
    pub max_traps: u64,
    pub echo_console: bool,
}

/// Process-wide state the C callbacks can reach. There is exactly one emulator
/// run per host process, which is what lets a signal handler read it without a
/// lock; `Backend` owns the data and clears these on drop.
struct Globals {
    console: Mutex<Vec<u8>>,
    log: Mutex<Option<File>>,
    echo_console: bool,
    console_bytes: AtomicU64,
    /// Guest descriptor → host descriptor map for `fstat(fd)`-style calls is
    /// owned by the runtime's VFS table, so nothing is mirrored here.
    _reserved: (),
}

static GLOBALS: OnceLock<Globals> = OnceLock::new();

pub struct Backend {
    process: *mut Process,
    trap_count: AtomicU64,
}

impl Backend {
    pub fn new(config: Config) -> Result<Self, String> {
        let log = match &config.log {
            Some(path) => {
                if let Some(parent) = path.parent() {
                    if !parent.as_os_str().is_empty() {
                        std::fs::create_dir_all(parent)
                            .map_err(|e| format!("create log dir: {e}"))?;
                    }
                }
                Some(
                    File::create(path).map_err(|e| format!("create {}: {e}", path.display()))?,
                )
            }
            None => None,
        };
        GLOBALS.get_or_init(|| Globals {
            console: Mutex::new(Vec::new()),
            log: Mutex::new(None),
            echo_console: config.echo_console,
            console_bytes: AtomicU64::new(0),
            _reserved: (),
        });
        // A second run in the same process would silently share state, so
        // refuse instead of pretending the previous console belongs to it.
        {
            let globals = GLOBALS.get().expect("globals initialised");
            if let Ok(mut slot) = globals.log.lock() {
                if slot.is_some() {
                    return Err("only one emulator run per process".into());
                }
                *slot = log;
            }
            if let Ok(mut console) = globals.console.lock() {
                console.clear();
            }
            globals.console_bytes.store(0, Ordering::Relaxed);
        }

        let process = hm_process_create(std::process::id(), 1, 1);
        if process.is_null() {
            return Err("hm_process_create returned null".into());
        }
        unsafe {
            hm_process_set_memory(process, Some(copy_in), Some(copy_out), 0);
            // `host_context` comes from vm_protect; every other callback gets
            // exactly this pointer, so it must be a stable address.
            hm_process_set_vm_protect(process, None, std::ptr::null());
            hm_process_set_clock(process, Some(clock));
            hm_process_set_console(process, Some(console));
            hm_process_set_getentropy(process, Some(entropy));
            hm_process_set_display(
                process,
                DISPLAY_WIDTH,
                DISPLAY_HEIGHT,
                DISPLAY_SCALE,
                DISPLAY_SCALE,
            );
            hm_process_set_files(process, Some(open), Some(close), Some(duplicate));
            hm_process_set_file_io(process, Some(read), Some(seek));
            hm_process_set_file_mutation(process, Some(write), Some(mutate), Some(sync));
            hm_process_set_file_stat(process, Some(stat));
            hm_process_set_vm_map(process, Some(vm_map));
            hm_process_set_vm_deallocate(process, Some(vm_deallocate));
        }
        Ok(Self {
            process,
            trap_count: AtomicU64::new(0),
        })
    }

    pub fn process(&self) -> *mut Process {
        self.process
    }

    pub fn trap_count(&self) -> u64 {
        self.trap_count.load(Ordering::Relaxed)
    }

    pub fn note_traps(&self, count: u64) {
        self.trap_count.store(count, Ordering::Relaxed);
    }

    pub fn write_log(&self, line: &str) {
        let Some(globals) = GLOBALS.get() else { return };
        let Ok(mut slot) = globals.log.lock() else { return };
        if let Some(file) = slot.as_mut() {
            let _ = writeln!(file, "{line}");
        }
    }

    pub fn console_text(&self) -> String {
        let Some(globals) = GLOBALS.get() else {
            return String::new();
        };
        let bytes = globals
            .console
            .lock()
            .map(|console| console.clone())
            .unwrap_or_default();
        String::from_utf8_lossy(&bytes).into_owned()
    }

    pub fn console_bytes(&self) -> u64 {
        GLOBALS
            .get()
            .map_or(0, |globals| globals.console_bytes.load(Ordering::Relaxed))
    }

    pub fn flush_report(&self, report: &serde_json::Value) {
        self.write_log(&report.to_string());
    }
}

impl Drop for Backend {
    fn drop(&mut self) {
        unsafe { hm_process_destroy(self.process) };
        if let Some(globals) = GLOBALS.get() {
            if let Ok(mut slot) = globals.log.lock() {
                *slot = None;
            }
        }
    }
}

unsafe extern "C" fn copy_in(
    _context: *const c_void,
    address: u64,
    output: *mut u8,
    size: usize,
) -> u32 {
    match unsafe { signals::check(address, size as u64, false) } {
        Ok(source) => {
            unsafe { std::ptr::copy_nonoverlapping(source, output, size) };
            0
        }
        Err(error) => error,
    }
}

unsafe extern "C" fn copy_out(
    _context: *const c_void,
    address: u64,
    input: *const u8,
    size: usize,
) -> u32 {
    match unsafe { signals::check(address, size as u64, true) } {
        Ok(target) => {
            unsafe { std::ptr::copy_nonoverlapping(input, target, size) };
            0
        }
        Err(error) => error,
    }
}

unsafe extern "C" fn clock(_context: *const c_void, kind: u32, out: *mut u64) -> u32 {
    if out.is_null() {
        return 14;
    }
    // Kind 2 is wall-clock; 0 and 1 are both monotonic. The runtime's mach
    // timebase is 1:1 nanoseconds, so no conversion is applied.
    let id = if kind == 2 {
        libc::CLOCK_REALTIME
    } else {
        libc::CLOCK_MONOTONIC
    };
    let mut value: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(id, &mut value) } != 0 {
        return 5;
    }
    unsafe { out.write(value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64) };
    0
}

unsafe extern "C" fn console(
    _context: *const c_void,
    _descriptor: u32,
    bytes: *const u8,
    size: usize,
) {
    if bytes.is_null() || size == 0 {
        return;
    }
    // The runtime copies guest bytes into its own buffer before calling, so
    // this is host memory and may be read directly.
    let slice = unsafe { std::slice::from_raw_parts(bytes, size) };
    let Some(globals) = GLOBALS.get() else { return };
    if let Ok(mut buffer) = globals.console.lock() {
        // Bounded: a runaway guest must not turn the harness into a memory hog.
        if buffer.len() < 8 * 1024 * 1024 {
            buffer.extend_from_slice(slice);
        }
    }
    globals.console_bytes.fetch_add(size as u64, Ordering::Relaxed);
    if globals.echo_console {
        let _ = std::io::stderr().write_all(slice);
    }
}

unsafe extern "C" fn entropy(_context: *const c_void, address: u64, size: u64) -> u32 {
    if size == 0 {
        return 0;
    }
    let Ok(target) = (unsafe { signals::check(address, size, true) }) else {
        return 14;
    };
    unsafe { libc::arc4random_buf(target as *mut c_void, size as usize) };
    0
}

// ---- descriptors -------------------------------------------------------
//
// Host descriptors are owned by the runtime's guest descriptor table; these
// callbacks only perform the operation. Flags arrive already validated.

unsafe extern "C" fn open(
    _context: *const c_void,
    parent: i32,
    path: *const u8,
    length: usize,
    flags: u32,
    mode: u32,
    descriptor: *mut i32,
) -> u32 {
    if path.is_null() || descriptor.is_null() || length == 0 || length >= 1024 {
        return 22;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, length) };
    if bytes.contains(&0) {
        return 22;
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let mut options = OpenOptions::new();
    match flags & 3 {
        0 => {
            options.read(true);
        }
        1 => {
            options.write(true);
        }
        2 => {
            options.read(true).write(true);
        }
        _ => return 22,
    }
    if flags & 0x0200 != 0 {
        options.create(true);
    }
    if flags & 0x0400 != 0 {
        options.truncate(true);
    }
    if flags & 0x0004 != 0 {
        use std::os::unix::fs::OpenOptionsExt;
        options.custom_flags(libc::O_NONBLOCK);
    }
    // Relative opens are resolved by the runtime against the guest's own
    // directory descriptor before they reach this callback.
    let _ = (parent, mode);
    match options.open(Path::new(&text)) {
        Ok(file) => {
            let fd = file.as_raw_fd();
            // The runtime's table owns the descriptor from here on and closes
            // it through `close`; forgetting the `File` avoids a double close.
            std::mem::forget(file);
            unsafe { descriptor.write(fd) };
            0
        }
        Err(error) => darwin_error(&error),
    }
}

unsafe extern "C" fn close(_context: *const c_void, descriptor: i32) -> u32 {
    if unsafe { libc::close(descriptor) } == 0 {
        0
    } else {
        darwin_errno()
    }
}

unsafe extern "C" fn duplicate(_context: *const c_void, descriptor: i32, output: *mut i32) -> u32 {
    if output.is_null() {
        return 22;
    }
    let copy = unsafe { libc::dup(descriptor) };
    if copy < 0 {
        return darwin_errno();
    }
    unsafe { output.write(copy) };
    0
}

unsafe extern "C" fn read(
    _context: *const c_void,
    descriptor: i32,
    output: *mut u8,
    size: usize,
    offset: i64,
    count: *mut usize,
) -> u32 {
    if count.is_null() || (output.is_null() && size != 0) {
        return 22;
    }
    let result = unsafe {
        if offset < 0 {
            libc::read(descriptor, output as *mut c_void, size)
        } else {
            libc::pread(descriptor, output as *mut c_void, size, offset)
        }
    };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { count.write(result as usize) };
    0
}

unsafe extern "C" fn write(
    _context: *const c_void,
    descriptor: i32,
    input: *const u8,
    size: usize,
    offset: i64,
    count: *mut usize,
) -> u32 {
    if count.is_null() || (input.is_null() && size != 0) {
        return 22;
    }
    let result = unsafe {
        if offset < 0 {
            libc::write(descriptor, input as *const c_void, size)
        } else {
            libc::pwrite(descriptor, input as *const c_void, size, offset)
        }
    };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { count.write(result as usize) };
    0
}

unsafe extern "C" fn seek(
    _context: *const c_void,
    descriptor: i32,
    offset: i64,
    whence: u32,
    out: *mut i64,
) -> u32 {
    if out.is_null() {
        return 22;
    }
    let result = unsafe { libc::lseek(descriptor, offset, whence as i32) };
    if result < 0 {
        return darwin_errno();
    }
    unsafe { out.write(result) };
    0
}

unsafe extern "C" fn sync(_context: *const c_void, descriptor: i32) -> u32 {
    if unsafe { libc::fsync(descriptor) } == 0 {
        0
    } else {
        darwin_errno()
    }
}

unsafe extern "C" fn mutate(
    _context: *const c_void,
    operation: u32,
    from: *const u8,
    from_size: usize,
    to: *const u8,
    to_size: usize,
    argument: u32,
) -> u32 {
    let path = |pointer: *const u8, size: usize| -> Option<PathBuf> {
        if size == 0 || size >= 1024 || pointer.is_null() {
            return None;
        }
        let bytes = unsafe { std::slice::from_raw_parts(pointer, size) };
        if bytes.contains(&0) {
            return None;
        }
        Some(PathBuf::from(String::from_utf8_lossy(bytes).into_owned()))
    };
    let Some(source) = path(from, from_size) else {
        return 22;
    };
    let _ = argument;
    match operation {
        10 => std::fs::remove_file(&source).map_or_else(|e| darwin_error(&e), |()| 0),
        128 => {
            let Some(destination) = path(to, to_size) else {
                return 22;
            };
            std::fs::rename(&source, &destination).map_or_else(|e| darwin_error(&e), |()| 0)
        }
        136 => std::fs::create_dir(&source).map_or_else(|e| darwin_error(&e), |()| 0),
        // Anything the harness has not implemented reports ENOTSUP rather than
        // a fake success; a guest that needs it will fail visibly.
        _ => 45,
    }
}

unsafe extern "C" fn stat(
    _context: *const c_void,
    parent: i32,
    path: *const u8,
    length: usize,
    flags: u32,
    output: *mut u8,
    output_size: usize,
) -> u32 {
    if output.is_null() || output_size < 144 {
        return 14;
    }
    if flags != 0 {
        return 22;
    }
    if length == 0 || path.is_null() {
        if parent < 0 {
            return 9;
        }
        let mut info: libc::stat = unsafe { std::mem::zeroed() };
        if unsafe { libc::fstat(parent, &mut info) } != 0 {
            return darwin_errno();
        }
        fill_darwin_stat(&info, output);
        return 0;
    }
    if length >= 1024 {
        return 63;
    }
    let bytes = unsafe { std::slice::from_raw_parts(path, length) };
    if bytes.contains(&0) {
        return 22;
    }
    let text = String::from_utf8_lossy(bytes).into_owned();
    let Ok(c_path) = std::ffi::CString::new(text) else {
        return 22;
    };
    let mut info: libc::stat = unsafe { std::mem::zeroed() };
    // lstat, not stat: the device mount does not follow links.
    if unsafe { libc::lstat(c_path.as_ptr(), &mut info) } != 0 {
        return darwin_errno();
    }
    fill_darwin_stat(&info, output);
    0
}

unsafe extern "C" fn vm_map(
    _context: *const c_void,
    address: *mut u64,
    size: u64,
    mask: u64,
    flags: u32,
    protection: u32,
) -> u32 {
    if address.is_null() || size == 0 {
        return 22;
    }
    let _ = mask;
    let mut options = libc::MAP_PRIVATE | libc::MAP_ANONYMOUS;
    if unsafe { *address } != 0 && flags & 1 != 0 {
        options |= libc::MAP_FIXED;
    }
    let result = unsafe {
        libc::mmap(
            *address as *mut c_void,
            size as usize,
            host_protection(protection),
            options,
            -1,
            0,
        )
    };
    if result == libc::MAP_FAILED {
        return darwin_errno();
    }
    unsafe { address.write(result as u64) };
    0
}

unsafe extern "C" fn vm_deallocate(_context: *const c_void, address: u64, size: u64) -> u32 {
    if libc::munmap(address as *mut c_void, size as usize) == 0 {
        0
    } else {
        darwin_errno()
    }
}

fn host_protection(darwin: u32) -> i32 {
    let mut protection = 0;
    if darwin & 1 != 0 {
        protection |= libc::PROT_READ;
    }
    if darwin & 2 != 0 {
        protection |= libc::PROT_WRITE;
    }
    if darwin & 4 != 0 {
        protection |= libc::PROT_EXEC;
    }
    protection
}

fn fill_darwin_stat(info: &libc::stat, output: *mut u8) {
    // Darwin `stat64` is 144 bytes; field for field the same layout as
    // `FillDarwinStat` in native/platform/guest_files.cpp.
    let store = |at: usize, bytes: &[u8]| unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output.add(at), bytes.len())
    };
    unsafe { std::ptr::write_bytes(output, 0, 144) };
    store(0, &(info.st_dev as u32).to_le_bytes());
    store(4, &(info.st_mode as u16).to_le_bytes());
    store(6, &(info.st_nlink as u16).to_le_bytes());
    store(8, &(info.st_ino as u64).to_le_bytes());
    store(16, &(info.st_uid as u32).to_le_bytes());
    store(20, &(info.st_gid as u32).to_le_bytes());
    store(24, &(info.st_rdev as u32).to_le_bytes());
    store(32, &(info.st_atime as i64).to_le_bytes());
    store(48, &(info.st_mtime as i64).to_le_bytes());
    store(64, &(info.st_ctime as i64).to_le_bytes());
    store(80, &(info.st_ctime as i64).to_le_bytes());
    store(96, &(info.st_size as i64).to_le_bytes());
    store(104, &(info.st_blocks as i64).to_le_bytes());
    store(112, &(info.st_blksize as i32).to_le_bytes());
}

fn darwin_errno() -> u32 {
    darwin_error(&std::io::Error::last_os_error())
}

/// Translate a host errno into the positive Darwin errno the guest expects.
/// macOS host values match for this set, but the mapping stays explicit so the
/// callback contract does not depend on that coincidence.
fn darwin_error(error: &std::io::Error) -> u32 {
    let Some(code) = error.raw_os_error() else {
        return 5;
    };
    match code {
        0 => 0,
        libc::EPERM => 1,
        libc::ENOENT => 2,
        libc::EINTR => 4,
        libc::EIO => 5,
        libc::EBADF => 9,
        libc::ENOMEM => 12,
        libc::EACCES => 13,
        libc::EFAULT => 14,
        libc::EEXIST => 17,
        libc::EXDEV => 18,
        libc::ENOTDIR => 20,
        libc::EISDIR => 21,
        libc::EINVAL => 22,
        libc::ENFILE => 23,
        libc::EMFILE => 24,
        libc::ENOSPC => 28,
        libc::ESPIPE => 29,
        libc::EROFS => 30,
        libc::EPIPE => 32,
        libc::EAGAIN => 35,
        libc::EINPROGRESS => 36,
        libc::ENOTSOCK => 38,
        libc::EMSGSIZE => 40,
        libc::EPROTONOSUPPORT => 43,
        libc::EAFNOSUPPORT => 47,
        libc::EADDRINUSE => 48,
        libc::EADDRNOTAVAIL => 49,
        libc::ENETDOWN => 50,
        libc::ENETUNREACH => 51,
        libc::ECONNABORTED => 53,
        libc::ECONNRESET => 54,
        libc::ENOBUFS => 55,
        libc::EISCONN => 56,
        libc::ENOTCONN => 57,
        libc::ETIMEDOUT => 60,
        libc::ECONNREFUSED => 61,
        libc::ELOOP => 62,
        libc::ENAMETOOLONG => 63,
        other => other as u32,
    }
}

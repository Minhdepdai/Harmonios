//! Darwin BSD/Mach syscall router with sandbox path confinement.
//!
//! Dispatches core BSD and Mach syscalls (`getpid`, `getppid`, `getuid`,
//! `geteuid`, `getgid`, `mach_absolute_time`, `ulock_wait`, `ulock_wake`,
//! `kqueue`, `kevent`, `open`, `close`, `read`, `write`, `stat`, `access`)
//! and exports `hm_lite_dispatch_syscall` for C/assembly trampolines.

use crate::kqueue::{Kevent, KqueueEngine};
use crate::ulock::UlockTable;
use lite_services::SandboxPaths;
use std::collections::HashMap;
use std::ffi::CStr;
use std::fs::{self, File, OpenOptions};
use std::io::{Read, Write};
use std::os::raw::c_char;
use std::path::{Component, Path, PathBuf};
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant, UNIX_EPOCH};

/// Standard BSD syscall numbers on Darwin.
pub const SYS_READ: u32 = 3;
pub const SYS_WRITE: u32 = 4;
pub const SYS_OPEN: u32 = 5;
pub const SYS_CLOSE: u32 = 6;
pub const SYS_GETPID: u32 = 20;
pub const SYS_GETUID: u32 = 24;
pub const SYS_GETEUID: u32 = 25;
pub const SYS_ACCESS: u32 = 33;
pub const SYS_GETPPID: u32 = 39;
pub const SYS_GETGID: u32 = 47;
pub const SYS_STAT: u32 = 188;
pub const SYS_LSTAT: u32 = 190;
pub const SYS_STAT64: u32 = 338;
pub const SYS_LSTAT64: u32 = 340;
pub const SYS_KQUEUE: u32 = 362;
pub const SYS_KEVENT: u32 = 363;
pub const SYS_KEVENT64: u32 = 369;
pub const SYS_ULOCK_WAIT: u32 = 515;
pub const SYS_ULOCK_WAKE: u32 = 516;

/// Mach `mach_absolute_time` trap number (`-3` in XNU Mach trap table).
pub const MACH_ABSOLUTE_TIME_TRAP: i32 = -3;
/// Unsigned / high-bit-tagged `mach_absolute_time` dispatch identifier.
pub const SYS_MACH_ABSOLUTE_TIME: u32 = 0x1000_0003;

/// POSIX `open` flags (Darwin values).
pub const O_RDONLY: i32 = 0x0000;
pub const O_WRONLY: i32 = 0x0001;
pub const O_RDWR: i32 = 0x0002;
pub const O_APPEND: i32 = 0x0008;
pub const O_CREAT: i32 = 0x0200;
pub const O_TRUNC: i32 = 0x0400;

/// POSIX `access` mode bits.
pub const ACCESS_F_OK: i32 = 0;
pub const ACCESS_X_OK: i32 = 1;
pub const ACCESS_W_OK: i32 = 2;
pub const ACCESS_R_OK: i32 = 4;

/// Common Darwin errno values.
pub const ENOENT: i32 = 2;
pub const EBADF: i32 = 9;
pub const EACCES: i32 = 13;
pub const EFAULT: i32 = 14;
pub const EINVAL: i32 = 22;
pub const ENOSYS: i32 = 78;
pub const ETIMEDOUT: i32 = 60;

/// Portable stat output buffer populated by `SYS_STAT` / `SYS_STAT64`.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct DarwinStat {
    pub st_mode: u32,
    pub st_uid: u32,
    pub st_gid: u32,
    pub st_size: i64,
    pub st_mtime_sec: i64,
    pub is_dir: u8,
}

#[repr(C)]
#[derive(Debug, Clone, Copy)]
pub struct DarwinTimespec {
    pub tv_sec: i64,
    pub tv_nsec: i64,
}

/// Central Darwin BSD/Mach syscall router backed by [`UlockTable`],
/// [`KqueueEngine`], and [`SandboxPaths`].
pub struct DarwinSyscallRouter {
    ulocks: Arc<UlockTable>,
    kqueues: Arc<KqueueEngine>,
    sandbox: SandboxPaths,
    start_instant: Instant,
    pid: u32,
    ppid: u32,
    uid: u32,
    euid: u32,
    gid: u32,
    next_fd: AtomicI32,
    files: Mutex<HashMap<i32, File>>,
}

impl DarwinSyscallRouter {
    /// Creates a new [`DarwinSyscallRouter`] confined to `sandbox`.
    pub fn new(sandbox: SandboxPaths) -> Self {
        Self {
            ulocks: Arc::new(UlockTable::new()),
            kqueues: Arc::new(KqueueEngine::new()),
            sandbox,
            start_instant: Instant::now(),
            pid: std::process::id(),
            ppid: 1,
            uid: 501,
            euid: 501,
            gid: 20,
            next_fd: AtomicI32::new(256),
            files: Mutex::new(HashMap::new()),
        }
    }

    /// Creates a router with custom [`UlockTable`] and [`KqueueEngine`] instances.
    pub fn with_engines(
        sandbox: SandboxPaths,
        ulocks: Arc<UlockTable>,
        kqueues: Arc<KqueueEngine>,
    ) -> Self {
        Self {
            ulocks,
            kqueues,
            sandbox,
            start_instant: Instant::now(),
            pid: std::process::id(),
            ppid: 1,
            uid: 501,
            euid: 501,
            gid: 20,
            next_fd: AtomicI32::new(256),
            files: Mutex::new(HashMap::new()),
        }
    }

    /// Returns a reference to the ulock table.
    pub fn ulocks(&self) -> &Arc<UlockTable> {
        &self.ulocks
    }

    /// Returns a reference to the kqueue engine.
    pub fn kqueues(&self) -> &Arc<KqueueEngine> {
        &self.kqueues
    }

    /// Returns the sandbox layout.
    pub fn sandbox(&self) -> &SandboxPaths {
        &self.sandbox
    }

    /// Returns monotonic nanoseconds since an arbitrary boot/router epoch
    /// (`mach_absolute_time` using `CLOCK_MONOTONIC` on Linux/Unix).
    pub fn mach_absolute_time(&self) -> u64 {
        #[cfg(target_os = "linux")]
        {
            let mut ts = DarwinTimespec {
                tv_sec: 0,
                tv_nsec: 0,
            };
            const CLOCK_MONOTONIC: i32 = 1;
            extern "C" {
                fn clock_gettime(clk_id: i32, tp: *mut DarwinTimespec) -> i32;
            }
            if unsafe { clock_gettime(CLOCK_MONOTONIC, &mut ts) } == 0 {
                return (ts.tv_sec.max(0) as u64)
                    .saturating_mul(1_000_000_000)
                    .saturating_add(ts.tv_nsec.max(0) as u64);
            }
        }
        self.start_instant.elapsed().as_nanos() as u64
    }

    /// Resolves and confines `raw_path` inside [`SandboxPaths::root`].
    ///
    /// Rejects path traversal (`..` escaping `root`), NUL bytes, and arbitrary
    /// host absolute paths outside the sandbox. Virtual `/var/mobile/...` and
    /// `/tmp/...` paths are mapped into `sandbox.root` and `sandbox.tmp`.
    pub fn resolve_confined_path(&self, raw_path: &str) -> Result<PathBuf, i32> {
        if raw_path.is_empty() {
            return Err(ENOENT);
        }
        if raw_path.as_bytes().contains(&0) {
            return Err(EINVAL);
        }

        let norm_root = lexical_normalize(&self.sandbox.root);
        let norm_tmp = lexical_normalize(&self.sandbox.tmp);
        let input_path = Path::new(raw_path);

        let candidate = if let Some(rel) = strip_any_prefix(
            raw_path,
            &[
                "/private/var/mobile/",
                "/var/mobile/",
                "/private/var/mobile",
                "/var/mobile",
            ],
        ) {
            lexical_normalize(&norm_root.join(rel))
        } else if let Some(rel) =
            strip_any_prefix(raw_path, &["/private/tmp/", "/tmp/", "/private/tmp", "/tmp"])
        {
            lexical_normalize(&norm_tmp.join(rel))
        } else if input_path.is_absolute() || input_path.has_root() || raw_path.starts_with('/') {
            let norm_in = lexical_normalize(input_path);
            if norm_in.starts_with(&norm_root) {
                norm_in
            } else {
                return Err(EACCES);
            }
        } else {
            lexical_normalize(&norm_root.join(input_path))
        };

        if !candidate.starts_with(&norm_root) {
            return Err(EACCES);
        }

        // If the target or its parent already exists on disk, verify canonicalization
        // does not escape via symlinks.
        if let Ok(canon_root) = fs::canonicalize(&norm_root) {
            if candidate.exists() {
                let canon_target = fs::canonicalize(&candidate).map_err(|_| EACCES)?;
                if !canon_target.starts_with(&canon_root) {
                    return Err(EACCES);
                }
            } else if let Some(parent) = candidate.parent() {
                if parent.exists() {
                    let canon_parent = fs::canonicalize(parent).map_err(|_| EACCES)?;
                    if !canon_parent.starts_with(&canon_root) {
                        return Err(EACCES);
                    }
                }
            }
        }

        Ok(candidate)
    }

    /// Confined `open` syscall.
    pub fn sys_open(&self, path: &str, flags: i32) -> Result<i32, i32> {
        let resolved = self.resolve_confined_path(path)?;
        let access_mode = flags & 0x3;
        let read = access_mode == O_RDONLY || access_mode == O_RDWR;
        let write = access_mode == O_WRONLY || access_mode == O_RDWR;
        let create = (flags & O_CREAT) != 0;
        let trunc = (flags & O_TRUNC) != 0;
        let append = (flags & O_APPEND) != 0;

        if create {
            if let Some(parent) = resolved.parent() {
                let _ = fs::create_dir_all(parent);
            }
        }

        let file = OpenOptions::new()
            .read(read)
            .write(write || append)
            .create(create)
            .truncate(trunc && (write || append))
            .append(append)
            .open(&resolved)
            .map_err(io_err_to_errno)?;

        let fd = self.next_fd.fetch_add(1, Ordering::Relaxed);
        self.files.lock().unwrap().insert(fd, file);
        Ok(fd)
    }

    /// Confined `close` syscall (handles both file descriptors and kqueues).
    pub fn sys_close(&self, fd: i32) -> Result<(), i32> {
        if self.files.lock().unwrap().remove(&fd).is_some() {
            return Ok(());
        }
        if self.kqueues.contains_kqueue(fd) {
            return self.kqueues.close_kqueue(fd);
        }
        Err(EBADF)
    }

    /// Reads from an open sandbox file descriptor.
    pub fn sys_read(&self, fd: i32, buf: &mut [u8]) -> Result<usize, i32> {
        let mut files = self.files.lock().unwrap();
        let file = files.get_mut(&fd).ok_or(EBADF)?;
        file.read(buf).map_err(io_err_to_errno)
    }

    /// Writes to an open sandbox file descriptor.
    pub fn sys_write(&self, fd: i32, buf: &[u8]) -> Result<usize, i32> {
        let mut files = self.files.lock().unwrap();
        let file = files.get_mut(&fd).ok_or(EBADF)?;
        file.write(buf).map_err(io_err_to_errno)
    }

    /// Confined `stat` syscall.
    pub fn sys_stat(&self, path: &str) -> Result<DarwinStat, i32> {
        let resolved = self.resolve_confined_path(path)?;
        let meta = fs::metadata(&resolved).map_err(io_err_to_errno)?;
        let mtime_sec = meta
            .modified()
            .ok()
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let is_dir = meta.is_dir();
        let readonly = meta.permissions().readonly();
        let mode = if is_dir {
            0o040_755
        } else if readonly {
            0o100_444
        } else {
            0o100_644
        };

        Ok(DarwinStat {
            st_mode: mode,
            st_uid: self.uid,
            st_gid: self.gid,
            st_size: meta.len() as i64,
            st_mtime_sec: mtime_sec,
            is_dir: u8::from(is_dir),
        })
    }

    /// Confined `access` syscall.
    pub fn sys_access(&self, path: &str, mode: i32) -> Result<(), i32> {
        let resolved = self.resolve_confined_path(path)?;
        let meta = fs::metadata(&resolved).map_err(io_err_to_errno)?;
        if mode == ACCESS_F_OK || (mode & ACCESS_R_OK) != 0 || (mode & ACCESS_X_OK) != 0 {
            // Readable/executable check passes if metadata exists inside sandbox.
        }
        if (mode & ACCESS_W_OK) != 0 && meta.permissions().readonly() {
            return Err(EACCES);
        }
        Ok(())
    }

    /// Dispatches a Darwin BSD/Mach syscall by number and raw `u64` arguments.
    ///
    /// Returns `>= 0` on success or `-errno` on failure.
    pub fn dispatch(&self, sysno: u32, args: &[u64]) -> i64 {
        let arg = |idx: usize| -> u64 { args.get(idx).copied().unwrap_or(0) };

        if sysno == (MACH_ABSOLUTE_TIME_TRAP as u32) || sysno == SYS_MACH_ABSOLUTE_TIME {
            return self.mach_absolute_time() as i64;
        }

        match sysno {
            SYS_GETPID => i64::from(self.pid),
            SYS_GETPPID => i64::from(self.ppid),
            SYS_GETUID => i64::from(self.uid),
            SYS_GETEUID => i64::from(self.euid),
            SYS_GETGID => i64::from(self.gid),

            SYS_ULOCK_WAIT => {
                let op = arg(0) as u32;
                let addr = arg(1) as usize;
                let val = arg(2);
                let timeout_us = arg(3) as u32;
                match unsafe { self.ulocks.ulock_wait(op, addr, val, timeout_us) } {
                    Ok(n) => i64::from(n),
                    Err(e) => -i64::from(e),
                }
            }
            SYS_ULOCK_WAKE => {
                let op = arg(0) as u32;
                let addr = arg(1) as usize;
                let wake_val = arg(2);
                match self.ulocks.ulock_wake(op, addr, wake_val) {
                    Ok(n) => i64::from(n),
                    Err(e) => -i64::from(e),
                }
            }

            SYS_KQUEUE => i64::from(self.kqueues.create_kqueue()),
            SYS_KEVENT | SYS_KEVENT64 => {
                let kq = arg(0) as i32;
                let changelist_ptr = arg(1) as *const Kevent;
                let nchanges = arg(2) as usize;
                let eventlist_ptr = arg(3) as *mut Kevent;
                let nevents = arg(4) as usize;
                let timeout_ptr = arg(5) as *const DarwinTimespec;

                let changes = if nchanges == 0 {
                    &[]
                } else if changelist_ptr.is_null() {
                    return -i64::from(EFAULT);
                } else {
                    unsafe { std::slice::from_raw_parts(changelist_ptr, nchanges) }
                };

                if nevents > 0 && eventlist_ptr.is_null() {
                    return -i64::from(EFAULT);
                }

                let timeout = if timeout_ptr.is_null() {
                    None
                } else {
                    let ts = unsafe { *timeout_ptr };
                    if ts.tv_sec < 0 || ts.tv_nsec < 0 || ts.tv_nsec >= 1_000_000_000 {
                        return -i64::from(EINVAL);
                    }
                    Some(Duration::new(ts.tv_sec as u64, ts.tv_nsec as u32))
                };

                match self.kqueues.kevent(kq, changes, nevents, timeout) {
                    Ok(events) => {
                        let count = events.len().min(nevents);
                        if count > 0 {
                            unsafe {
                                std::ptr::copy_nonoverlapping(
                                    events.as_ptr(),
                                    eventlist_ptr,
                                    count,
                                );
                            }
                        }
                        count as i64
                    }
                    Err(e) => -i64::from(e),
                }
            }

            SYS_OPEN => {
                let Some(path) = (unsafe { read_c_str(arg(0) as *const c_char) }) else {
                    return -i64::from(EFAULT);
                };
                let flags = arg(1) as i32;
                match self.sys_open(&path, flags) {
                    Ok(fd) => i64::from(fd),
                    Err(e) => -i64::from(e),
                }
            }
            SYS_CLOSE => match self.sys_close(arg(0) as i32) {
                Ok(()) => 0,
                Err(e) => -i64::from(e),
            },
            SYS_READ => {
                let fd = arg(0) as i32;
                let ptr = arg(1) as *mut u8;
                let len = arg(2) as usize;
                if len > 0 && ptr.is_null() {
                    return -i64::from(EFAULT);
                }
                let buf = if len == 0 {
                    &mut []
                } else {
                    unsafe { std::slice::from_raw_parts_mut(ptr, len) }
                };
                match self.sys_read(fd, buf) {
                    Ok(n) => n as i64,
                    Err(e) => -i64::from(e),
                }
            }
            SYS_WRITE => {
                let fd = arg(0) as i32;
                let ptr = arg(1) as *const u8;
                let len = arg(2) as usize;
                if len > 0 && ptr.is_null() {
                    return -i64::from(EFAULT);
                }
                let buf = if len == 0 {
                    &[]
                } else {
                    unsafe { std::slice::from_raw_parts(ptr, len) }
                };
                match self.sys_write(fd, buf) {
                    Ok(n) => n as i64,
                    Err(e) => -i64::from(e),
                }
            }
            SYS_STAT | SYS_LSTAT | SYS_STAT64 | SYS_LSTAT64 => {
                let Some(path) = (unsafe { read_c_str(arg(0) as *const c_char) }) else {
                    return -i64::from(EFAULT);
                };
                let out_ptr = arg(1) as *mut DarwinStat;
                if out_ptr.is_null() {
                    return -i64::from(EFAULT);
                }
                match self.sys_stat(&path) {
                    Ok(st) => {
                        unsafe { *out_ptr = st };
                        0
                    }
                    Err(e) => -i64::from(e),
                }
            }
            SYS_ACCESS => {
                let Some(path) = (unsafe { read_c_str(arg(0) as *const c_char) }) else {
                    return -i64::from(EFAULT);
                };
                let mode = arg(1) as i32;
                match self.sys_access(&path, mode) {
                    Ok(()) => 0,
                    Err(e) => -i64::from(e),
                }
            }

            _ => -i64::from(ENOSYS),
        }
    }
}

/// C ABI entry point for dispatching Darwin syscalls from guest/trampoline code.
///
/// # Safety
///
/// `router` must point to a valid [`DarwinSyscallRouter`] and `args` (if `argc > 0`)
/// must point to an array of at least `argc` `u64` values.
#[no_mangle]
pub unsafe extern "C" fn hm_lite_dispatch_syscall(
    router: *mut DarwinSyscallRouter,
    sysno: u32,
    args: *const u64,
    argc: usize,
) -> i64 {
    if router.is_null() {
        return -i64::from(EFAULT);
    }
    let slice = if argc == 0 {
        &[]
    } else if args.is_null() {
        return -i64::from(EFAULT);
    } else {
        std::slice::from_raw_parts(args, argc)
    };
    (&*router).dispatch(sysno, slice)
}

unsafe fn read_c_str(ptr: *const c_char) -> Option<String> {
    if ptr.is_null() {
        return None;
    }
    CStr::from_ptr(ptr).to_str().ok().map(str::to_owned)
}

fn strip_any_prefix<'a>(raw: &'a str, prefixes: &[&str]) -> Option<&'a str> {
    for p in prefixes {
        if let Some(rest) = raw.strip_prefix(p) {
            return Some(rest);
        }
    }
    None
}

fn lexical_normalize(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            Component::CurDir => {}
            Component::ParentDir => {
                if !matches!(
                    out.components().next_back(),
                    Some(Component::RootDir | Component::Prefix(_)) | None
                ) {
                    out.pop();
                }
            }
            other => out.push(other.as_os_str()),
        }
    }
    out
}

fn io_err_to_errno(err: std::io::Error) -> i32 {
    match err.kind() {
        std::io::ErrorKind::NotFound => ENOENT,
        std::io::ErrorKind::PermissionDenied => EACCES,
        std::io::ErrorKind::InvalidInput => EINVAL,
        _ => err.raw_os_error().unwrap_or(EINVAL),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::kqueue::{EVFILT_USER, EV_ADD, NOTE_TRIGGER};
    use crate::ulock::{UL_COMPARE_AND_WAIT, ULF_WAKE_ALL};
    use std::ffi::CString;
    use std::sync::atomic::AtomicU32;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn temp_router(tag: &str) -> (DarwinSyscallRouter, PathBuf) {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let base = std::env::temp_dir().join(format!(
            "harmonios_lite_darwin_test_{tag}_{}_{}",
            std::process::id(),
            nanos
        ));
        let sandbox = SandboxPaths::new(&base, "com.example.DarwinTest");
        sandbox.ensure_dirs().unwrap();
        let router = DarwinSyscallRouter::with_engines(
            sandbox,
            Arc::new(UlockTable::new_portable()),
            Arc::new(KqueueEngine::new()),
        );
        (router, base)
    }

    #[test]
    fn identity_and_monotonic_time_syscalls() {
        let (router, base) = temp_router("identity");
        assert_eq!(router.dispatch(SYS_GETPID, &[]), i64::from(std::process::id()));
        assert_eq!(router.dispatch(SYS_GETPPID, &[]), 1);
        assert_eq!(router.dispatch(SYS_GETUID, &[]), 501);
        assert_eq!(router.dispatch(SYS_GETEUID, &[]), 501);
        assert_eq!(router.dispatch(SYS_GETGID, &[]), 20);

        let t1 = router.dispatch(MACH_ABSOLUTE_TIME_TRAP as u32, &[]);
        std::thread::sleep(Duration::from_millis(2));
        let t2 = router.dispatch(SYS_MACH_ABSOLUTE_TIME, &[]);
        assert!(t1 >= 0);
        assert!(t2 > t1);

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn c_abi_dispatch_handles_null_and_valid_calls() {
        unsafe {
            assert_eq!(
                hm_lite_dispatch_syscall(std::ptr::null_mut(), SYS_GETPID, std::ptr::null(), 0),
                -i64::from(EFAULT)
            );
        }

        let (mut router, base) = temp_router("c_abi");
        let args = [0u64; 1];
        let uid = unsafe {
            hm_lite_dispatch_syscall(&mut router as *mut _, SYS_GETUID, args.as_ptr(), 0)
        };
        assert_eq!(uid, 501);

        let unknown = unsafe {
            hm_lite_dispatch_syscall(&mut router as *mut _, 9999, args.as_ptr(), 1)
        };
        assert_eq!(unknown, -i64::from(ENOSYS));

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn path_confinement_blocks_escape_and_allows_sandbox_files() {
        let (mut router, base) = temp_router("sandbox_io");

        // Escape attempts must fail with EACCES
        assert_eq!(router.resolve_confined_path("/etc/passwd"), Err(EACCES));
        assert_eq!(
            router.resolve_confined_path("../../../etc/passwd"),
            Err(EACCES)
        );
        assert_eq!(
            router.resolve_confined_path("/var/mobile/../../etc/shadow"),
            Err(EACCES)
        );

        // Relative and virtual /var/mobile paths resolve inside sandbox root
        let c_rel = CString::new("Documents/hello.txt").unwrap();
        let open_args = [
            c_rel.as_ptr() as usize as u64,
            (O_RDWR | O_CREAT | O_TRUNC) as u64,
            0o644,
        ];
        let fd = unsafe {
            hm_lite_dispatch_syscall(&mut router as *mut _, SYS_OPEN, open_args.as_ptr(), 3)
        };
        assert!(fd >= 256);

        let payload = b"hello darwin";
        let write_args = [fd as u64, payload.as_ptr() as usize as u64, payload.len() as u64];
        let written = router.dispatch(SYS_WRITE, &write_args);
        assert_eq!(written, payload.len() as i64);
        assert_eq!(router.dispatch(SYS_CLOSE, &[fd as u64]), 0);

        // Verify stat & access on /var/mobile/Documents/hello.txt
        let c_virt = CString::new("/var/mobile/Documents/hello.txt").unwrap();
        let mut st = DarwinStat::default();
        let stat_rc = router.dispatch(
            SYS_STAT,
            &[
                c_virt.as_ptr() as usize as u64,
                (&mut st as *mut DarwinStat) as usize as u64,
            ],
        );
        assert_eq!(stat_rc, 0);
        assert_eq!(st.st_size, payload.len() as i64);
        assert_eq!(st.is_dir, 0);

        let acc_rc = router.dispatch(
            SYS_ACCESS,
            &[c_virt.as_ptr() as usize as u64, ACCESS_R_OK as u64],
        );
        assert_eq!(acc_rc, 0);

        // Read back through SYS_OPEN + SYS_READ
        let ro_fd = router.dispatch(
            SYS_OPEN,
            &[c_virt.as_ptr() as usize as u64, O_RDONLY as u64, 0],
        );
        assert!(ro_fd >= 256);
        let mut read_buf = [0u8; 32];
        let n = router.dispatch(
            SYS_READ,
            &[
                ro_fd as u64,
                read_buf.as_mut_ptr() as usize as u64,
                read_buf.len() as u64,
            ],
        );
        assert_eq!(n, payload.len() as i64);
        assert_eq!(&read_buf[..payload.len()], payload);
        assert_eq!(router.dispatch(SYS_CLOSE, &[ro_fd as u64]), 0);

        let _ = fs::remove_dir_all(base);
    }

    #[test]
    fn syscall_router_dispatches_kqueue_and_ulock() {
        let (router, base) = temp_router("kq_ulock");

        let kq = router.dispatch(SYS_KQUEUE, &[]);
        assert!(kq > 0);

        let change = Kevent {
            ident: 42,
            filter: EVFILT_USER,
            flags: EV_ADD,
            fflags: NOTE_TRIGGER,
            data: 0,
            udata: 0x1234,
        };
        let mut out = [Kevent::default(); 4];
        let ts = DarwinTimespec {
            tv_sec: 0,
            tv_nsec: 10_000_000,
        };
        let n = router.dispatch(
            SYS_KEVENT,
            &[
                kq as u64,
                (&change as *const Kevent) as usize as u64,
                1,
                out.as_mut_ptr() as usize as u64,
                4,
                (&ts as *const DarwinTimespec) as usize as u64,
            ],
        );
        assert_eq!(n, 1);
        assert_eq!(out[0].ident, 42);
        assert_eq!(out[0].udata, 0x1234);
        assert_eq!(router.dispatch(SYS_CLOSE, &[kq as u64]), 0);

        // ulock_wait immediate mismatch + ulock_wake ENOENT
        let lock_word = AtomicU32::new(5);
        let addr = (&lock_word as *const AtomicU32) as usize as u64;
        let wait_rc = router.dispatch(SYS_ULOCK_WAIT, &[u64::from(UL_COMPARE_AND_WAIT), addr, 4, 0]);
        assert_eq!(wait_rc, 0);

        let wake_rc = router.dispatch(
            SYS_ULOCK_WAKE,
            &[u64::from(UL_COMPARE_AND_WAIT | ULF_WAKE_ALL), addr, 0],
        );
        assert_eq!(wake_rc, -i64::from(ENOENT));

        let _ = fs::remove_dir_all(base);
    }
}

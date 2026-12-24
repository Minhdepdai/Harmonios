//! Shared POSIX/ARM64 guest-hosting layer for Harmonios.
//!
//! Both the HarmonyOS device host and desktop backends (such as `tools/emulator`
//! on macOS arm64) run guest code against the same `harmonios_runtime` Darwin
//! kernel model. Putting the reusable hosting pieces here avoids duplicating
//! Mach-O loading, instruction bridging, PAC stripping, guest-memory validation,
//! trap-site accounting, and POSIX callback adapters across host binaries.

pub mod cache;
pub mod erofs;
pub mod framebuffer;
pub mod hub_relay;
pub mod image;
pub mod memory;
pub mod posix;
pub mod process_model;
pub mod session;
pub mod supervisor;
pub mod trap;

pub use cache::{CacheDataPackHeader, CacheInfo, DataMapping, LoadedSharedCache};
pub use erofs::{ErofsDirent, ErofsImage, ErofsInode};
pub use framebuffer::{Framebuffer, MirrorServer};
pub use hub_relay::{
    HubRelayClient, HubRelayServer, HubRequest, HubResponse, RelayedMachMsg, SurfaceDescriptor,
};
pub use image::{Image, MappedSegment, Rewrite};
pub use memory::{RegionTable, PAGE_SIZE};
pub use process_model::{InProcessHost, IpcTransport, ProcessHost, SubprocessHost};
pub use session::{DeviceProfile, EmulatorSession, SessionSnapshot};
pub use supervisor::{
    run_multi_process, ExecutionMode, MultiProcessConfig, ServiceReport, ServiceSpec,
    SupervisorReport,
};
pub use trap::{Site, Stop, TrapTable};

/// `brk #0x484d` — the marker the runtime probe recognises as a bridged `svc`.
pub const BRK_SVC: u32 = 0xd429_09a0;
/// Prefix of the `mrs xN, tpidrro_el0` hooks; the register sits in bits 5..10.
pub const BRK_TLS_PREFIX: u32 = 0xd429_4000;
/// Prefix of `hlt #N` diagnostics the cache packer can insert.
pub const BRK_DIAG_PREFIX: u32 = 0xd440_0000;
/// `brk #0xb001` — `__os_unfair_lock` corruption abort in libsystem_platform.
pub const BRK_UNFAIR_LOCK: u32 = 0xd436_0020;

/// Rewrite a single ARM64 instruction that cannot execute directly in a guest
/// hosted inside a foreign process (`svc #0x80`, `mrs xN, tpidrro_el0`,
/// `mrs xN, tpidr_el0`). Returns the replacement word and a human-readable
/// reason when a rewrite is needed.
pub fn bridge_instruction(word: u32) -> Option<(u32, &'static str)> {
    if word == 0xd400_1001 {
        Some((BRK_SVC, "svc #0x80"))
    } else if word & !31 == 0xd53b_d060 {
        Some((BRK_TLS_PREFIX | ((word & 31) << 5), "mrs tpidrro_el0"))
    } else if word & !31 == 0xd53b_d040 {
        Some((0xd280_0000 | (word & 31), "mrs tpidr_el0"))
    } else if word & !31 == 0xd53e_f1a0 {
        // Apple TPRO / SPRR_PERM read: report disabled (0) for user-space host.
        Some((0xd280_0000 | (word & 31), "mrs tpro_perm"))
    } else if word & !31 == 0xd51e_f1a0 {
        // Apple TPRO / SPRR_PERM write: ignore when pages are host-managed RW.
        Some((0xd503_201f, "msr tpro_perm"))
    } else {
        None
    }
}

/// Map a PAC rewrite class string from `macho::pacstrip` into a stable static
/// vocabulary shared by host reports and packer manifests.
pub fn pac_class(class: &str) -> &'static str {
    match class {
        "PACIA" | "PACIB" | "PACDA" | "PACDB" | "AUTIA" | "AUTIB" | "AUTDA" | "AUTDB"
        | "PACIAZ" | "PACIBZ" | "PACDAZ" | "PACDBZ" | "AUTIAZ" | "AUTIBZ" | "AUTDAZ"
        | "AUTDBZ" => "pac",
        "PACIA1716" | "PACIB1716" | "AUTIA1716" | "AUTIB1716" | "PACIASP" | "PACIBSP"
        | "AUTIASP" | "AUTIBSP" | "PACIAZ1716" | "XPACLRI" | "XPACI" | "XPACD" => "pac-hint",
        "RETAA" | "RETAB" => "pac-ret",
        "BRAA" | "BRAAZ" | "BRAB" | "BRABZ" | "BLRAA" | "BLRAAZ" | "BLRAB" | "BLRABZ" => {
            "pac-branch"
        }
        "PACGA" => "pac-ga",
        "LDRAA" | "LDRAB" => "pac-load",
        _ => "pac",
    }
}

/// Convert Darwin VM protection bits (`VM_PROT_READ = 1`, `WRITE = 2`,
/// `EXECUTE = 4`) into POSIX `mmap`/`mprotect` protection flags.
pub fn host_protection(darwin: u32) -> i32 {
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

/// Return the calling thread's last OS error translated to a positive Darwin
/// errno.
pub fn darwin_errno() -> u32 {
    darwin_error(&std::io::Error::last_os_error())
}

/// Translate a host `std::io::Error` into the positive Darwin errno expected by
/// iOS guests. Matching on `libc::*` constants keeps this table correct on both
/// Darwin and Linux/HarmonyOS hosts.
pub fn darwin_error(error: &std::io::Error) -> u32 {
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

/// Write a 144-byte Darwin `stat64` record populated from a host `libc::stat`.
/// Matches `FillDarwinStat` in `native/platform/guest_files.cpp`.
///
/// # Safety
/// `output` must be valid for writes of at least 144 bytes.
pub unsafe fn fill_darwin_stat(info: &libc::stat, output: *mut u8) {
    let store = |at: usize, bytes: &[u8]| unsafe {
        std::ptr::copy_nonoverlapping(bytes.as_ptr(), output.add(at), bytes.len());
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

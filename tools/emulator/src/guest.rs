//! Entering and leaving guest code.
//!
//! The device path enters the guest with `hm_enter_guest_stack` from
//! `native/abi/guest_stack.S`: switch to the guest's stack, call the entry with
//! the guest's `mach_header` in `x0`, restore the host stack afterwards. The
//! same sequence is needed here, and it is the only assembly in the emulator.
//!
//! On return the guest's `x0` is the result. There is no dyld and no destructor
//! pass, so "returned" is a complete run: reporting anything else would invent
//! lifecycle the harness does not implement.

use crate::backend::Backend;
use crate::image::Image;
use crate::recover;
use crate::signals;
use std::ffi::c_void;
use std::sync::atomic::{AtomicU64, Ordering};

/// 16 MiB guest main stack, matching the device bootstrap order of magnitude.
const GUEST_STACK_SIZE: usize = 16 * 1024 * 1024;

static PROCESS: AtomicU64 = AtomicU64::new(0);

pub fn process() -> *mut harmonios_runtime::darwin::Process {
    PROCESS.load(Ordering::Acquire) as *mut harmonios_runtime::darwin::Process
}

pub fn set_process(process: *mut harmonios_runtime::darwin::Process) {
    PROCESS.store(process as u64, Ordering::Release);
}

/// The guest's thread-local storage base. `mrs xN, tpidrro_el0` is rewritten to
/// a trap; this value is what the rewrite answers with. A fixed, page-aligned
/// per-thread block is enough for the single guest thread a headless run has.
pub fn tsd_base() -> u64 {
    TSD.with(|value| *value)
}

thread_local! {
    static TSD: u64 = allocate_tsd();
}

fn allocate_tsd() -> u64 {
    // 64 KiB is one thread's worth of TSD pointers with room for the pthread
    // structure the guest may place above it.
    let size = 64 * 1024;
    let mapping = unsafe {
        libc::mmap(
            std::ptr::null_mut(),
            size,
            libc::PROT_READ | libc::PROT_WRITE,
            libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
            -1,
            0,
        )
    };
    if mapping == libc::MAP_FAILED {
        return 0;
    }
    // Publish it as guest memory so the runtime's copy_in/copy_out can reach
    // the guest's TLS variables through the same validation as everything else.
    let base = mapping as u64;
    crate::signals::register_region(base, base + size as u64, true);
    base
}

pub struct Outcome {
    pub status: Status,
    pub returned: Option<i64>,
    pub detail: String,
    pub elapsed: std::time::Duration,
}

#[derive(Clone, Copy, PartialEq, Eq)]
pub enum Status {
    Returned,
    Stopped,
}

impl Outcome {
    pub const RETURNED: Status = Status::Returned;

    pub fn status_label(&self) -> &'static str {
        match self.status {
            Status::Returned => "returned",
            Status::Stopped => "stopped",
        }
    }

    pub fn report(&self, image: &Image, backend: &Backend) -> serde_json::Value {
        let sites = signals::sites()
            .into_iter()
            .map(|site| {
                serde_json::json!({
                    "guestPc": format!("{:#x}", image.guest_address(site.guest_pc + image.base)),

                    "instruction": format!("{:#010x}", site.instruction),
                    "count": site.count,
                    "class": class_label(site.class),
                    "nanos": site.nanos,
                    "meanNanos": if site.count == 0 { 0 } else { site.nanos / site.count },
                })
            })
            .collect::<Vec<_>>();
        serde_json::json!({
            "schemaVersion": 1,
            "status": self.status_label(),
            "stop": signals::stop_label(),
            "stopPc": if signals::stop_pc() == 0 { serde_json::Value::Null }
                else { serde_json::Value::String(format!("{:#x}", image.guest_address(signals::stop_pc()))) },
            "stopDetail": signals::stop_detail().to_string(),
            "stopSignal": signals::stop_signal(),
            "returned": self.returned,
            "detail": self.detail,
            "elapsedMs": self.elapsed.as_millis() as u64,
            "traps": backend.trap_count(),
            "trapNanos": signals::sites().iter().map(|site| site.nanos).sum::<u64>(),
            "tlsTraps": signals::tls_trap_count(),
            "consoleBytes": backend.console_bytes(),
            "image": {
                "path": image.path.display().to_string(),
                "base": format!("{:#x}", image.base),
                "span": format!("{:#x}", image.span),
                "preferredBase": format!("{:#x}", image.preferred_base),
                "entry": format!("{:#x}", image.entry_address),
                "entryCommand": image.entry_command,
                "fileBytes": image.file_bytes,
                "fixups": image.fixups,
                "arm64e": image.arm64e,
                "pacStripped": image.pac_stripped,
                "segments": image.segments.iter().map(|segment| serde_json::json!({
                    "name": segment.name,
                    "start": format!("{:#x}", segment.start),
                    "end": format!("{:#x}", segment.end),
                    "writable": segment.writable,
                    "executable": segment.executable,
                })).collect::<Vec<_>>(),
                "rewrites": image.rewrites.iter().map(|rewrite| serde_json::json!({
                    "guestAddress": format!("{:#x}", image.guest_address(rewrite.address)),
                    "original": format!("{:#010x}", rewrite.original),
                    "replacement": format!("{:#010x}", rewrite.replacement),
                    "reason": rewrite.reason,
                })).collect::<Vec<_>>(),
            },
            "trapSites": sites,
            "console": backend.console_text(),
        })
    }
}

fn class_label(class: u8) -> &'static str {
    match class {
        1 => "syscall",
        2 => "tls",
        3 => "lock-abort",
        4 => "dispatch-refused",
        5 => "unhandled",
        _ => "unknown",
    }
}

pub fn run(image: &Image, backend: &Backend, max_traps: u64) -> Result<Outcome, String> {
    let _stack = signals::SignalStack::new()?;
    signals::reset(image, max_traps);
    signals::install()?;
    set_process(backend.process());
    // Attach this host thread so the runtime's per-thread Mach/TSD state is
    // available to the dispatcher, exactly as the device does for its root
    // thread.
    let port = unsafe {
        harmonios_runtime::darwin::hm_process_attach_thread(
            backend.process(),
            backend.process() as u64,
            tsd_base(),
        )
    };
    if port == 0 {
        return Err("attach the guest root thread".into());
    }

    let stack = GuestStack::new(GUEST_STACK_SIZE)?;
    // x0 carries the image's mach header, as the device entry contract expects.
    let header = image.base;
    let started = std::time::Instant::now();
    backend.write_log(&format!(
        "enter entry={:#x} stack={:#x} size={:#x} header={:#x}",
        image.entry_address,
        stack.top,
        GUEST_STACK_SIZE,
        header
    ));

    // Publish the recovery point before guest code can trap. A trap the harness
    // cannot answer jumps back here instead of killing the process, so the run
    // still produces a report with its console output and trap table.
    let recovered = unsafe { recover::protect() };
    let returned = if recovered == 0 {
        Some(unsafe { enter_guest(image.entry_address, stack.top, header) })
    } else {
        None
    };
    let elapsed = started.elapsed();
    unsafe {
        harmonios_runtime::darwin::hm_process_detach_thread(backend.process());
    }

    let stop = signals::stop();
    let outcome = match (stop, returned) {
        (signals::Stop::None, Some(value)) => Outcome {
            status: Status::Returned,
            returned: Some(value as i64),
            detail: String::new(),
            elapsed,
        },
        _ => Outcome {
            status: Status::Stopped,
            returned: None,
            detail: format!(
                "{} at guest pc {:#x}",
                signals::stop_label(),
                image.guest_address(signals::stop_pc())
            ),
            elapsed,
        },
    };
    backend.note_traps(signals::trap_count());
    Ok(outcome)
}

struct GuestStack {
    _mapping: *mut u8,
    top: u64,
    _size: usize,
}

impl GuestStack {
    fn new(size: usize) -> Result<Self, String> {
        let page = 0x4000usize;
        // One guard page below the stack so an overflow faults instead of
        // silently running into whatever the host mapped next.
        let total = size + page;
        let mapping = unsafe {
            libc::mmap(
                std::ptr::null_mut(),
                total,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            )
        };
        if mapping == libc::MAP_FAILED {
            return Err(format!(
                "guest stack: {}",
                std::io::Error::last_os_error()
            ));
        }
        let base = mapping as *mut u8;
        if unsafe { libc::mprotect(base as *mut c_void, page, libc::PROT_NONE) } != 0 {
            unsafe { libc::munmap(base as *mut c_void, total) };
            return Err("guard the guest stack".into());
        }
        let start = base as u64 + page as u64;
        let top = start + size as u64;
        crate::signals::register_region(start, top, true);
        Ok(Self {
            _mapping: base,
            top,
            _size: total,
        })
    }
}

impl Drop for GuestStack {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self._mapping as *mut c_void, self._size);
        }
    }
}

extern "C" {
    /// Save the host callee-saved registers, switch to `stack`, call `entry`
    /// with `header` in `x0`, restore, and return the guest's `x0`.
    fn hm_emulator_enter_guest(entry: u64, stack: u64, header: u64) -> u64;
}

unsafe fn enter_guest(entry: u64, stack: u64, header: u64) -> u64 {
    unsafe { hm_emulator_enter_guest(entry, stack, header) }
}

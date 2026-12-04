//! Trap routing: the macOS counterpart of `native/platform/execution_probe/signal.cpp`.
//!
//! On device the guest runs in the same process as the probe, so a `brk` lands in
//! `ProbeSignal`, which decodes the site and either handles it inline (TLS hooks)
//! or forwards an `HmDarwinTrap` to the Rust dispatcher. macOS gives us the same
//! primitive — `SIGTRAP` with a `ucontext_t` whose registers may be edited — so
//! this module is the same protocol with a smaller surface:
//!
//! * `brk #0x484d` → read `x0..x7` and `x16` into a `TrapFrame`, dispatch through
//!   `harmonios_runtime::darwin`, write `x0/x1/NZCV` back, resume at `pc + 4`.
//! * `brk #0x48xx` TLS hook → write the guest TSD base into the destination
//!   register and resume. The guest's real `TPIDRRO_EL0` is never touched.
//! * `brk #0xb001` lock abort → return to the caller, as the device path does.
//! * `hlt #N` diagnostic → record and stop; it is a packer diagnostic, not code.
//! * anything else, or a fault outside the image → record and stop the run.
//!
//! Everything lives in `statics`, because a signal handler may not allocate, lock
//! or unwind. The handler only edits registers and calls the Rust dispatcher,
//! which the runtime already guarantees is allocation-free.

use crate::image::{Image, BRK_DIAG_PREFIX, BRK_SVC, BRK_TLS_PREFIX, BRK_UNFAIR_LOCK};
use harmonios_runtime::darwin::{hm_darwin_dispatch, TrapFrame};
use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};

/// Darwin ARM64 `ucontext_t` as measured on macOS 27 / arm64.
/// `uc_mcontext` is a pointer at offset 48; the machine context starts with
/// `__es` (16 bytes) followed by `__ss` (`__darwin_arm_thread_state64`).
const UC_MCONTEXT_OFFSET: usize = 48;
const MCONTEXT_STATE_OFFSET: usize = 16;

#[repr(C)]
#[derive(Clone, Copy)]
struct ThreadState {
    x: [u64; 29],
    fp: u64,
    lr: u64,
    sp: u64,
    pc: u64,
    cpsr: u32,
    _flags: u32,
}

/// CPSR carry flag. Darwin syscalls report failure by setting it.
const CARRY: u32 = 1 << 29;

unsafe fn state_from(context: *mut c_void) -> Option<&'static mut ThreadState> {
    if context.is_null() {
        return None;
    }
    let mcontext = unsafe { *((context as *mut u8).add(UC_MCONTEXT_OFFSET) as *const *mut u8) };
    if mcontext.is_null() {
        return None;
    }
    Some(unsafe { &mut *(mcontext.add(MCONTEXT_STATE_OFFSET) as *mut ThreadState) })
}

#[derive(Clone, Copy, PartialEq, Eq)]
#[repr(u8)]
pub enum Stop {
    None = 0,
    Returned = 1,
    TrapLimit = 2,
    UnhandledTrap = 3,
    GuestFault = 4,
    Timeout = 5,
    DispatchRefused = 6,
}

impl Stop {
    fn label(self) -> &'static str {
        match self {
            Stop::None => "running",
            Stop::Returned => "returned",
            Stop::TrapLimit => "trap-limit",
            Stop::UnhandledTrap => "unhandled-trap",
            Stop::GuestFault => "guest-fault",
            Stop::Timeout => "timeout",
            Stop::DispatchRefused => "dispatch-refused",
        }
    }
}

/// One distinct trap site, so a storm collapses into a countable table.
#[derive(Clone, Copy)]
pub struct Site {
    pub guest_pc: u64,
    pub instruction: u32,
    pub count: u64,
    pub class: u8,
    /// Wall time spent inside the trap for this site, in nanoseconds. This is
    /// what a run on this host actually pays; it is the number the device
    /// frame-rate work has always been missing a cheap way to measure.
    pub nanos: u64,
}

const MAX_SITES: usize = 64;
const MAX_REGIONS: usize = 64;

pub struct Shared {
    image_base: AtomicU64,
    image_end: AtomicU64,
    traps: AtomicU64,
    tls_traps: AtomicU64,
    max_traps: AtomicU64,
    stop: AtomicU8,
    stop_pc: AtomicU64,
    stop_detail: AtomicU64,
    stop_signal: AtomicU32,
    finished: AtomicBool,
    // Guest memory regions: [start, end, writeable] in three parallel arrays.
    region_starts: [AtomicU64; MAX_REGIONS],
    region_ends: [AtomicU64; MAX_REGIONS],
    region_flags: [AtomicU64; MAX_REGIONS],
    region_count: AtomicU64,
    // Distinct trap sites, append-only, written from the guest thread only.
    site_pc: [AtomicU64; MAX_SITES],
    site_insn: [AtomicU32; MAX_SITES],
    site_count: [AtomicU64; MAX_SITES],
    site_class: [AtomicU8; MAX_SITES],
    site_nanos: [AtomicU64; MAX_SITES],
    site_len: AtomicU64,
}

impl Shared {
    const fn new() -> Self {
        Self {
            image_base: AtomicU64::new(0),
            image_end: AtomicU64::new(0),
            traps: AtomicU64::new(0),
            tls_traps: AtomicU64::new(0),
            max_traps: AtomicU64::new(0),
            stop: AtomicU8::new(Stop::None as u8),
            stop_pc: AtomicU64::new(0),
            stop_detail: AtomicU64::new(0),
            stop_signal: AtomicU32::new(0),
            finished: AtomicBool::new(false),
            region_starts: [const { AtomicU64::new(0) }; MAX_REGIONS],
            region_ends: [const { AtomicU64::new(0) }; MAX_REGIONS],
            region_flags: [const { AtomicU64::new(0) }; MAX_REGIONS],
            region_count: AtomicU64::new(0),
            site_pc: [const { AtomicU64::new(0) }; MAX_SITES],
            site_insn: [const { AtomicU32::new(0) }; MAX_SITES],
            site_count: [const { AtomicU64::new(0) }; MAX_SITES],
            site_class: [const { AtomicU8::new(0) }; MAX_SITES],
            site_nanos: [const { AtomicU64::new(0) }; MAX_SITES],
            site_len: AtomicU64::new(0),
        }
    }
}

static SHARED: Shared = Shared::new();

pub fn reset(image: &Image, max_traps: u64) {
    SHARED.max_traps.store(max_traps, Ordering::Relaxed);
    SHARED.image_base.store(image.base, Ordering::Relaxed);
    SHARED
        .image_end
        .store(image.base + image.span, Ordering::Relaxed);
    SHARED.traps.store(0, Ordering::Relaxed);
    SHARED.tls_traps.store(0, Ordering::Relaxed);
    SHARED.stop.store(Stop::None as u8, Ordering::Relaxed);
    SHARED.stop_pc.store(0, Ordering::Relaxed);
    SHARED.stop_detail.store(0, Ordering::Relaxed);
    SHARED.stop_signal.store(0, Ordering::Relaxed);
    SHARED.finished.store(false, Ordering::Relaxed);
    SHARED.region_count.store(0, Ordering::Relaxed);
    SHARED.site_len.store(0, Ordering::Relaxed);
    for segment in &image.segments {
        register_region(segment.start, segment.end, segment.writable);
    }
}

/// Publish one guest memory region. Called before the run and from inside the
/// trap handler (both on the guest thread), never concurrently.
pub fn register_region(start: u64, end: u64, writable: bool) {
    let index = SHARED.region_count.load(Ordering::Relaxed) as usize;
    if index >= MAX_REGIONS || end <= start {
        return;
    }
    SHARED.region_starts[index].store(start, Ordering::Relaxed);
    SHARED.region_ends[index].store(end, Ordering::Relaxed);
    SHARED.region_flags[index].store(u64::from(writable), Ordering::Relaxed);
    SHARED.region_count.store(index as u64 + 1, Ordering::Release);
}

/// Validate a guest access. Returns the host pointer when the access is allowed.
/// Mirrors the device's `hm_guest_copy_in` / `hm_guest_copy_out`, which refuse
/// every address outside a published region instead of trusting the guest.
pub unsafe fn check(address: u64, size: u64, write: bool) -> Result<*mut u8, u32> {
    if size == 0 {
        return Ok(address as *mut u8);
    }
    let Some(end) = address.checked_add(size) else {
        return Err(14); // EFAULT
    };
    let count = SHARED.region_count.load(Ordering::Acquire);
    for index in 0..count as usize {
        let start = SHARED.region_starts[index].load(Ordering::Relaxed);
        let region_end = SHARED.region_ends[index].load(Ordering::Relaxed);
        if address >= start && end <= region_end {
            if write && SHARED.region_flags[index].load(Ordering::Relaxed) == 0 {
                return Err(13); // EACCES: writing into a read-only guest mapping
            }
            return Ok(address as *mut u8);
        }
    }
    Err(14)
}

pub fn trap_count() -> u64 {
    SHARED.traps.load(Ordering::Relaxed)
}

pub fn tls_trap_count() -> u64 {
    SHARED.tls_traps.load(Ordering::Relaxed)
}

pub fn stop() -> Stop {
    match SHARED.stop.load(Ordering::Acquire) {
        1 => Stop::Returned,
        2 => Stop::TrapLimit,
        3 => Stop::UnhandledTrap,
        4 => Stop::GuestFault,
        5 => Stop::Timeout,
        6 => Stop::DispatchRefused,
        _ => Stop::None,
    }
}

pub fn stop_label() -> &'static str {
    stop().label()
}

pub fn stop_pc() -> u64 {
    SHARED.stop_pc.load(Ordering::Relaxed)
}

pub fn stop_detail() -> u64 {
    SHARED.stop_detail.load(Ordering::Relaxed)
}

pub fn stop_signal() -> u32 {
    SHARED.stop_signal.load(Ordering::Relaxed)
}

pub fn mark_finished(stop: Stop, pc: u64, detail: u64) {
    SHARED.stop.store(stop as u8, Ordering::Release);
    SHARED.stop_pc.store(pc, Ordering::Relaxed);
    SHARED.stop_detail.store(detail, Ordering::Relaxed);
    SHARED.finished.store(true, Ordering::Release);
}

pub fn mark_timeout() {
    if SHARED.finished.load(Ordering::Acquire) {
        return;
    }
    SHARED.stop.store(Stop::Timeout as u8, Ordering::Release);
}

pub fn sites() -> Vec<Site> {
    let len = SHARED.site_len.load(Ordering::Acquire) as usize;
    (0..len.min(MAX_SITES))
        .map(|index| Site {
            guest_pc: SHARED.site_pc[index].load(Ordering::Relaxed),
            instruction: SHARED.site_insn[index].load(Ordering::Relaxed),
            count: SHARED.site_count[index].load(Ordering::Relaxed),
            class: SHARED.site_class[index].load(Ordering::Relaxed),
            nanos: SHARED.site_nanos[index].load(Ordering::Relaxed),
        })
        .collect()
}

fn record_site(host_pc: u64, instruction: u32, class: u8, nanos: u64) {
    let base = SHARED.image_base.load(Ordering::Relaxed);
    let guest_pc = host_pc.wrapping_sub(base);
    let len = SHARED.site_len.load(Ordering::Relaxed) as usize;
    for index in 0..len.min(MAX_SITES) {
        if SHARED.site_pc[index].load(Ordering::Relaxed) == guest_pc {
            SHARED.site_count[index].fetch_add(1, Ordering::Relaxed);
            SHARED.site_nanos[index].fetch_add(nanos, Ordering::Relaxed);
            return;
        }
    }
    if len < MAX_SITES {
        SHARED.site_pc[len].store(guest_pc, Ordering::Relaxed);
        SHARED.site_insn[len].store(instruction, Ordering::Relaxed);
        SHARED.site_count[len].store(1, Ordering::Relaxed);
        SHARED.site_class[len].store(class, Ordering::Relaxed);
        SHARED.site_nanos[len].store(nanos, Ordering::Relaxed);
        SHARED.site_len.store(len as u64 + 1, Ordering::Release);
    }
}

/// Monotonic nanoseconds from the host, sampled inside the handler. Cheap
/// enough for the trap path (a vDSO-style read, no allocation), which is the
/// point: a measurement that changes the thing it measures is useless here.
fn now_nanos() -> u64 {
    let mut value: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut value) } != 0 {
        return 0;
    }
    value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64
}

extern "C" fn handler(signal: i32, _info: *mut c_void, context: *mut c_void) {
    let Some(state) = (unsafe { state_from(context) }) else {
        stop_here(Stop::GuestFault, 0, 0, signal, 0);
        return;
    };
    let pc = state.pc;
    let base = SHARED.image_base.load(Ordering::Relaxed);
    let end = SHARED.image_end.load(Ordering::Relaxed);
    let in_image = pc >= base && pc < end;

    if !matches!(signal, 5) {
        // A real fault, not a bridged trap. Only the image can be blamed; a
        // fault anywhere else is the harness and must not be swallowed.
        if in_image {
            stop_here(Stop::GuestFault, pc, 0, signal, 0);
        } else {
            re_raise(signal);
        }
        return;
    }
    if !in_image {
        stop_here(Stop::GuestFault, pc, 0, signal, 0);
        return;
    }

    let instruction = unsafe { (pc as *const u32).read_volatile() };
    let entered = now_nanos();
    let traps = SHARED.traps.fetch_add(1, Ordering::Relaxed) + 1;
    let limit = SHARED.max_traps.load(Ordering::Relaxed);
    if limit != 0 && traps > limit {
        stop_here(Stop::TrapLimit, pc, traps, signal, instruction);
        return;
    }

    // TLS hook: `brk #0x48xx` produced by rewriting `mrs xN, tpidrro_el0`.
    if instruction & !(31 << 5) == BRK_TLS_PREFIX {
        let register = ((instruction >> 5) & 31) as usize;
        if register != 31 {
            state.x[register] = crate::guest::tsd_base();
        }
        SHARED.tls_traps.fetch_add(1, Ordering::Relaxed);
        record_site(pc, instruction, 2, now_nanos().saturating_sub(entered));
        state.pc = pc + 4;
        return;
    }
    // Lock corruption abort: the device path returns to the caller instead of
    // aborting the guest. Keep that behaviour so a stray abort is visible as a
    // missing frame rather than a dead run.
    if instruction == BRK_UNFAIR_LOCK {
        record_site(pc, instruction, 3, now_nanos().saturating_sub(entered));
        state.pc = state.lr;
        return;
    }
    // Packer diagnostics must never execute; record and stop.
    if instruction & 0xffe0_001f == BRK_DIAG_PREFIX {
        stop_here(Stop::UnhandledTrap, pc, instruction.into(), signal, instruction);
        return;
    }
    if instruction != BRK_SVC {
        // A `brk` we did not insert: the guest trapped on purpose (assert,
        // __builtin_trap) or the packer emitted a site this harness does not
        // implement. Both are reported with the site, never skipped.
        stop_here(Stop::UnhandledTrap, pc, instruction.into(), signal, instruction);
        return;
    }

    let mut frame = TrapFrame {
        number: state.x[16] as i64,
        arguments: [
            state.x[0],
            state.x[1],
            state.x[2],
            state.x[3],
            state.x[4],
            state.x[5],
            state.x[6],
            state.x[7],
        ],
        result: [0, 0],
        nzcv: u64::from(state.cpsr),
    };
    // The Rust dispatcher is documented as allocation-free on this path; it
    // performs bounded host operations through the callbacks installed by the
    // backend. A refusal is reported as a failure rather than faked success.
    let process = crate::guest::process();
    let result = unsafe { hm_darwin_dispatch(process, &mut frame) };
    if result != 0 {
        record_site(pc, instruction, 4, now_nanos().saturating_sub(entered));
        let number = frame.number;
        stop_here(Stop::DispatchRefused, pc, number as u64, signal, instruction);
        return;
    }
    state.x[0] = frame.result[0];
    state.x[1] = frame.result[1];
    // Only the carry flag is meaningful for the Darwin return ABI.
    if frame.nzcv & 1 << 29 != 0 {
        state.cpsr |= CARRY;
    } else {
        state.cpsr &= !CARRY;
    }
    record_site(pc, instruction, 1, now_nanos().saturating_sub(entered));
    state.pc = pc + 4;
}

fn stop_here(stop: Stop, pc: u64, detail: u64, signal: i32, instruction: u32) {
    SHARED.stop.store(stop as u8, Ordering::Release);
    SHARED.stop_pc.store(pc, Ordering::Relaxed);
    SHARED.stop_detail.store(detail, Ordering::Relaxed);
    SHARED.stop_signal.store(signal as u32, Ordering::Relaxed);
    SHARED.finished.store(true, Ordering::Release);
    if instruction != 0 {
        record_site(pc, instruction, 5, 0);
    }
    // Leave guest code through the recovery point rather than `exit`: the run
    // still has to write a report, and the caller owns the outcome. This is the
    // same mechanism the device probe uses (`siglongjmp` in
    // native/platform/execution_probe/darwin_dispatch.cpp).
    unsafe { crate::recover::escape(pc) };
}

fn re_raise(signal: i32) {
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

/// Install the handlers. `SA_ONSTACK` uses the alternate stack the guest may
/// already own; the harness allocates its own so a guest stack overflow still
/// produces a report instead of a double fault.
pub fn install() -> Result<(), String> {
    let mut action: libc::sigaction = unsafe { std::mem::zeroed() };
    action.sa_sigaction = handler as *const () as usize;
    action.sa_flags = libc::SA_SIGINFO | libc::SA_ONSTACK | libc::SA_NODEFER;
    unsafe {
        libc::sigemptyset(&mut action.sa_mask);
    }
    for signal in [libc::SIGTRAP, libc::SIGSEGV, libc::SIGBUS, libc::SIGILL] {
        if unsafe { libc::sigaction(signal, &action, std::ptr::null_mut()) } != 0 {
            return Err(format!(
                "install handler for signal {signal}: {}",
                std::io::Error::last_os_error()
            ));
        }
    }
    Ok(())
}

/// A dedicated alternate signal stack, so a guest stack overflow is reportable.
pub struct SignalStack {
    mapping: *mut u8,
    size: usize,
}

impl SignalStack {
    pub fn new() -> Result<Self, String> {
        let size = 512 * 1024;
        unsafe {
            let mapping = libc::mmap(
                std::ptr::null_mut(),
                size,
                libc::PROT_READ | libc::PROT_WRITE,
                libc::MAP_PRIVATE | libc::MAP_ANONYMOUS,
                -1,
                0,
            );
            if mapping == libc::MAP_FAILED {
                return Err(format!(
                    "alternate signal stack: {}",
                    std::io::Error::last_os_error()
                ));
            }
            let stack = libc::stack_t {
                ss_sp: mapping,
                ss_size: size,
                ss_flags: 0,
            };
            if libc::sigaltstack(&stack, std::ptr::null_mut()) != 0 {
                libc::munmap(mapping, size);
                return Err(format!(
                    "sigaltstack: {}",
                    std::io::Error::last_os_error()
                ));
            }
            Ok(Self {
                mapping: mapping as *mut u8,
                size,
            })
        }
    }
}

impl Drop for SignalStack {
    fn drop(&mut self) {
        unsafe {
            libc::munmap(self.mapping as *mut c_void, self.size);
        }
    }
}

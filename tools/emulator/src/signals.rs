//! macOS ARM64 signal trampoline delegating region tracking and trap-site
//! accounting to `harmonios_runtime::host`.

use harmonios_runtime::darwin::{hm_darwin_dispatch, TrapFrame};
use harmonios_runtime::host::trap::now_nanos;
use harmonios_runtime::host::{
    Image, RegionTable, Site, Stop, TrapTable, BRK_DIAG_PREFIX, BRK_SVC, BRK_TLS_PREFIX,
    BRK_UNFAIR_LOCK,
};
use std::ffi::c_void;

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

static REGIONS: RegionTable = RegionTable::new();
static TRAPS: TrapTable = TrapTable::new();

pub use harmonios_runtime::host::Stop as TrapStop;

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

pub fn reset_range(base: u64, end: u64, max_traps: u64) {
    TRAPS.reset(base, end, max_traps);
    REGIONS.reset();
    REGIONS.register(base, end, true);
}

pub fn reset(image: &Image, max_traps: u64) {
    TRAPS.reset(image.base, image.base + image.span, max_traps);
    REGIONS.reset();
    for segment in &image.segments {
        REGIONS.register(segment.start, segment.end, segment.writable);
    }
}

pub fn register_region(start: u64, end: u64, writable: bool) {
    REGIONS.register(start, end, writable);
}

/// Validate a guest memory access against the shared `RegionTable`.
///
/// # Safety
/// Registered regions must remain live for the duration of the guest run.
pub unsafe fn check(address: u64, size: u64, write: bool) -> Result<*mut u8, u32> {
    unsafe { REGIONS.check(address, size, write) }
}

pub fn trap_count() -> u64 {
    TRAPS.trap_count()
}

pub fn tls_trap_count() -> u64 {
    TRAPS.tls_trap_count()
}

pub fn stop() -> Stop {
    TRAPS.stop()
}

pub fn stop_label() -> &'static str {
    TRAPS.stop().label()
}

pub fn stop_pc() -> u64 {
    TRAPS.stop_pc()
}

pub fn stop_detail() -> u64 {
    TRAPS.stop_detail()
}

pub fn stop_signal() -> u32 {
    TRAPS.stop_signal()
}

pub fn mark_finished(stop: Stop, pc: u64, detail: u64) {
    TRAPS.mark_finished(stop, pc, detail, 0);
}

pub fn mark_timeout() {
    TRAPS.mark_timeout();
}

pub fn sites() -> Vec<Site> {
    TRAPS.sites()
}

extern "C" fn handler(signal: i32, info: *mut c_void, context: *mut c_void) {
    let Some(state) = (unsafe { state_from(context) }) else {
        stop_here(Stop::GuestFault, 0, 0, signal, 0);
        return;
    };
    let pc = state.pc;
    let (base, end) = TRAPS.image_range();
    let in_image = pc >= base && pc < end;

    if !matches!(signal, 5) {
        let fault_addr = if !info.is_null() {
            // Darwin arm64 siginfo_t: si_addr is at offset 24
            unsafe { *((info as *const u8).add(24) as *const u64) }
        } else {
            0
        };
        if in_image {
            let insn = unsafe { (pc as *const u32).read_volatile() };
            if std::env::var_os("HM_PROBE_4CC664").is_some()
                && pc.wrapping_sub(base) == 0x4cc664
                && fault_addr == 0x20
            {
                eprintln!("PROBE skip 0x4cc664..0x4cc668 (prev==0)");
                state.pc = pc + 8;
                return;
            }
            if std::env::var_os("HM_TRACE_TRAPS").is_some() {
                eprintln!(
                    "FAULT sig={signal} pc=+{:#x} insn={insn:#010x} addr={fault_addr:#x} x0={:#x} x1={:#x} x8={:#x} x9={:#x} lr=+{:#x} sp={:#x} fp={:#x}",
                    pc.wrapping_sub(base),
                    state.x[0],
                    state.x[1],
                    state.x[8],
                    state.x[9],
                    state.lr.wrapping_sub(base),
                    state.sp,
                    state.fp,
                );
                let mut fp = state.fp;
                for depth in 0..8 {
                    if fp == 0 || (fp & 7) != 0 {
                        break;
                    }
                    let saved_fp = unsafe { (fp as *const u64).read_volatile() };
                    let saved_lr = unsafe { ((fp + 8) as *const u64).read_volatile() };
                    if saved_lr == 0 {
                        break;
                    }
                    eprintln!(
                        "  bt[{depth}]: {saved_lr:#x} (cache+{:#x})",
                        saved_lr.wrapping_sub(base)
                    );
                    if saved_fp <= fp {
                        break;
                    }
                    fp = saved_fp;
                }
            }
            stop_here(Stop::GuestFault, pc, fault_addr, signal, insn);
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
    // Fast-path: check vm_protect for cache pages if needed, or count trap.
    let entered = now_nanos();
    let (traps, limit) = TRAPS.next_trap();
    if limit != 0 && traps > limit {
        stop_here(Stop::TrapLimit, pc, traps, signal, instruction);
        return;
    }

    if instruction & !(31 << 5) == BRK_TLS_PREFIX {
        let register = ((instruction >> 5) & 31) as usize;
        if register != 31 {
            let process = crate::guest::process();
            let runtime_tsd = if !process.is_null() {
                unsafe { harmonios_runtime::darwin::hm_process_tsd_base(process) }
            } else {
                0
            };
            state.x[register] = if runtime_tsd != 0 {
                runtime_tsd
            } else {
                crate::guest::tsd_base()
            };
        }
        TRAPS.inc_tls_trap();
        TRAPS.record_site(pc, instruction, 2, now_nanos().saturating_sub(entered));
        state.pc = pc + 4;
        return;
    }
    if instruction == BRK_UNFAIR_LOCK {
        TRAPS.record_site(pc, instruction, 3, now_nanos().saturating_sub(entered));
        state.pc = state.lr;
        return;
    }
    if instruction & 0xffe0_001f == BRK_DIAG_PREFIX {
        stop_here(Stop::UnhandledTrap, pc, instruction.into(), signal, instruction);
        return;
    }
    if instruction != BRK_SVC {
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
    let process = crate::guest::process();
    let result = unsafe { hm_darwin_dispatch(process, &mut frame) };
    if std::env::var_os("HM_TRACE_TRAPS").is_some() && traps <= 40 {
        let mm_slot = base.wrapping_add(0x6af50bc8);
        let mm_ptr = if mm_slot >= base && mm_slot + 8 <= end {
            unsafe { (mm_slot as *const u64).read_volatile() }
        } else {
            0
        };
        let prev = if mm_ptr >= base && mm_ptr + 0x50 <= end {
            unsafe { ((mm_ptr + 0x48) as *const u64).read_volatile() }
        } else {
            0
        };
        eprintln!(
            "trap #{traps}: pc=+{:#x} lr=+{:#x} sys={} x0={:#x} -> rc={result} r0={:#x} c={} mm={mm_ptr:#x} prev={prev:#x}",
            pc.wrapping_sub(base),
            state.lr.wrapping_sub(base),
            frame.number,
            state.x[0],
            frame.result[0],
            (frame.nzcv >> 29) & 1,
        );
    }
    if result != 0 {
        // Like native/platform/execution_probe/darwin_dispatch.cpp, write the
        // errno/carry result (e.g. ENOSYS) back and resume so dyld can probe
        // optional syscalls without terminating the run.
        TRAPS.record_site(pc, instruction, 4, now_nanos().saturating_sub(entered));
        state.x[0] = frame.result[0];
        state.x[1] = frame.result[1];
        if frame.nzcv & 1 << 29 != 0 {
            state.cpsr |= CARRY;
        } else {
            state.cpsr &= !CARRY;
        }
        state.pc = pc + 4;
        return;
    }
    state.x[0] = frame.result[0];
    state.x[1] = frame.result[1];
    if frame.nzcv & 1 << 29 != 0 {
        state.cpsr |= CARRY;
    } else {
        state.cpsr &= !CARRY;
    }
    TRAPS.record_site(pc, instruction, 1, now_nanos().saturating_sub(entered));
    state.pc = pc + 4;
}

fn stop_here(stop: Stop, pc: u64, detail: u64, signal: i32, instruction: u32) {
    TRAPS.mark_finished(stop, pc, detail, signal as u32);
    if instruction != 0 {
        TRAPS.record_site(pc, instruction, 5, 0);
    }
    unsafe { crate::recover::escape(pc) };
}

fn re_raise(signal: i32) {
    unsafe {
        libc::signal(signal, libc::SIG_DFL);
        libc::raise(signal);
    }
}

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

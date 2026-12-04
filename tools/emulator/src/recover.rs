//! Recovering control after a trap the harness cannot answer.
//!
//! A guest trap is a `SIGTRAP` delivered while the CPU is inside guest code. To
//! stop the run and still write a report, the handler must leave the signal
//! frame and return to the harness. `sigsetjmp`/`siglongjmp` is the mechanism
//! the device path already uses (`splitjmp` in
//! `native/platform/execution_probe/execute.cpp`), and it is async-signal-safe,
//! so the same approach applies here.
//!
//! The jump buffer lives at a fixed address in a `static`, because the handler
//! cannot be handed extra state. Only one guest thread runs at a time, so one
//! buffer is enough — the same assumption the device probe makes with
//! `activeProbe`.

use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};

/// `sigjmp_buf` on Darwin arm64 is `int[49]` (196 bytes) with 4-byte alignment.
/// It is over-sized here so a future header change cannot silently overflow it.
#[repr(C, align(16))]
pub struct JumpBuffer([u8; 256]);

extern "C" {
    fn sigsetjmp(buffer: *mut JumpBuffer, save_mask: i32) -> i32;
    fn siglongjmp(buffer: *mut JumpBuffer, value: i32) -> !;
}

static mut BUFFER: JumpBuffer = JumpBuffer([0; 256]);
static ARMED: AtomicBool = AtomicBool::new(false);
static JUMPED_PC: AtomicU64 = AtomicU64::new(0);

/// Publish the recovery point. Returns 0 on the initial call and non-zero when
/// a signal handler jumped back here. The caller decides what the value means;
/// this module only guarantees the jump target is valid.
///
/// # Safety
/// Must be called on the guest thread before entering guest code, and the caller
/// must not move the stack frame it is called from (it is the jump target).
pub unsafe fn protect() -> i32 {
    let buffer = &raw mut BUFFER;
    let value = unsafe { sigsetjmp(buffer, 1) };
    if value == 0 {
        ARMED.store(true, Ordering::Release);
    } else {
        ARMED.store(false, Ordering::Release);
    }
    value
}

/// Leave the signal handler and resume at the recovery point. Never returns.
///
/// # Safety
/// Only valid from a signal handler while a [`protect`] frame is live on the
/// guest thread's stack.
pub unsafe fn escape(pc: u64) -> ! {
    JUMPED_PC.store(pc, Ordering::Release);
    // `escape` must not be reached without a recovery point: jumping to an
    // uninitialised buffer would return to an arbitrary address.
    if !ARMED.load(Ordering::Acquire) {
        std::process::abort();
    }
    let buffer = &raw mut BUFFER;
    unsafe { siglongjmp(buffer, 1) }
}

pub fn jumped_pc() -> u64 {
    JUMPED_PC.load(Ordering::Acquire)
}

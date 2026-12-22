//! Unified guest execution semantics shared between Harmonios AOT trap
//! handlers and the ARM64 execution engine.
//!
//! Replaces `native/platform/execution/core/guest_semantics.cpp`.

use std::ffi::c_void;
use std::sync::atomic::{AtomicPtr, Ordering};

const USER_VA_MASK: u64 = 0x0000_ffff_ffff_ffff;

pub type SyscallHookFn = unsafe extern "C" fn(ctx: *mut c_void, session_context: *mut c_void) -> bool;

static SYSCALL_HOOK: AtomicPtr<c_void> = AtomicPtr::new(std::ptr::null_mut());

#[inline]
pub fn strip_user_pac(signed_addr: u64) -> u64 {
    if (signed_addr & (1u64 << 55)) == 0 {
        signed_addr & USER_VA_MASK
    } else {
        signed_addr
    }
}

#[no_mangle]
pub extern "C" fn hm_rust_strip_instruction_pac(signed_addr: u64) -> u64 {
    strip_user_pac(signed_addr)
}

#[no_mangle]
pub extern "C" fn hm_rust_strip_data_pac(signed_addr: u64) -> u64 {
    strip_user_pac(signed_addr)
}

#[no_mangle]
pub extern "C" fn hm_rust_set_syscall_hook(hook: Option<SyscallHookFn>) {
    let ptr = match hook {
        Some(f) => f as *mut c_void,
        None => std::ptr::null_mut(),
    };
    SYSCALL_HOOK.store(ptr, Ordering::Release);
}

/// # Safety
/// `ctx` and `session_context` are forwarded verbatim to the registered hook.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_dispatch_darwin_syscall(
    ctx: *mut c_void,
    session_context: *mut c_void,
) -> bool {
    let ptr = SYSCALL_HOOK.load(Ordering::Acquire);
    if ptr.is_null() {
        return false;
    }
    let hook: SyscallHookFn = std::mem::transmute(ptr);
    hook(ctx, session_context)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn strips_only_el0_pac_bits() {
        assert_eq!(strip_user_pac(0x0024_0001_2345_6789), 0x0000_0001_2345_6789);
        assert_eq!(strip_user_pac(0xffff_0001_2345_6789), 0xffff_0001_2345_6789);
        assert_eq!(strip_user_pac(0), 0);
    }
}

//! Minimal GCD (`dispatch_once_f`, `dispatch_get_main_queue`) primitives (WP6).

use std::ffi::c_void;
use std::sync::atomic::{AtomicUsize, Ordering};

#[repr(C)]
pub struct DispatchMainQueueStub {
    pub tag: u64,
}

static MAIN_QUEUE_STUB: DispatchMainQueueStub = DispatchMainQueueStub { tag: 0x4D41_494E };

/// Thread-safe `dispatch_once_f` implementation (0 = uninitialized, 1 = running, 2 = done).
#[no_mangle]
pub unsafe extern "C" fn hm_lite_dispatch_once_f(
    predicate: *mut AtomicUsize,
    context: *mut c_void,
    function: Option<unsafe extern "C" fn(*mut c_void)>,
) {
    if predicate.is_null() {
        return;
    }
    let pred = &*predicate;
    if pred.load(Ordering::Acquire) == 2 {
        return;
    }
    if pred
        .compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire)
        .is_ok()
    {
        if let Some(f) = function {
            f(context);
        }
        pred.store(2, Ordering::Release);
    } else {
        while pred.load(Ordering::Acquire) != 2 {
            std::hint::spin_loop();
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_lite_dispatch_get_main_queue() -> *const DispatchMainQueueStub {
    &MAIN_QUEUE_STUB as *const DispatchMainQueueStub
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicU32;

    static CALLS: AtomicU32 = AtomicU32::new(0);

    unsafe extern "C" fn init_once(ctx: *mut c_void) {
        let delta = ctx as usize as u32;
        CALLS.fetch_add(delta, Ordering::SeqCst);
    }

    #[test]
    fn dispatch_once_f_executes_exactly_once() {
        CALLS.store(0, Ordering::SeqCst);
        let mut pred = AtomicUsize::new(0);
        unsafe {
            hm_lite_dispatch_once_f(&mut pred, 7 as *mut c_void, Some(init_once));
            hm_lite_dispatch_once_f(&mut pred, 7 as *mut c_void, Some(init_once));
        }
        assert_eq!(CALLS.load(Ordering::SeqCst), 7);
        assert!(!hm_lite_dispatch_get_main_queue().is_null());
    }
}

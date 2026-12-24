//! Darwin `ulock_wait` / `ulock_wake` synchronization engine.
//!
//! Provides a portable `Mutex`/`Condvar` wait table for all platforms (including
//! unit tests on non-Linux hosts) and a `#[cfg(target_os = "linux")]` `SYS_futex`
//! fast path for 32-bit `UL_COMPARE_AND_WAIT` operations.

use std::collections::HashMap;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Mask extracting the ulock operation code from the `operation` argument.
pub const UL_OPCODE_MASK: u32 = 0x00ff;

/// Compare-and-wait on a 32-bit lock word.
pub const UL_COMPARE_AND_WAIT: u32 = 1;
/// Unfair lock wait/wake on a 32-bit lock word.
pub const UL_UNFAIR_LOCK: u32 = 2;
/// Shared compare-and-wait on a 32-bit lock word.
pub const UL_COMPARE_AND_WAIT_SHARED: u32 = 3;
/// Shared unfair lock wait/wake on a 64-bit lock word.
pub const UL_UNFAIR_LOCK64_SHARED: u32 = 4;
/// Compare-and-wait on a 64-bit lock word.
pub const UL_COMPARE_AND_WAIT64: u32 = 5;
/// Shared compare-and-wait on a 64-bit lock word.
pub const UL_COMPARE_AND_WAIT64_SHARED: u32 = 6;

/// Wake all threads waiting on the ulock address.
pub const ULF_WAKE_ALL: u32 = 0x0000_0100;
/// Wake a specific thread (treated as single wake in portable mode).
pub const ULF_WAKE_THREAD: u32 = 0x0000_0200;
/// Workqueue data contention hint.
pub const ULF_WAIT_WORKQ_DATA_CONTENTION: u32 = 0x0001_0000;
/// Cancellation point hint.
pub const ULF_WAIT_CANCEL_POINT: u32 = 0x0002_0000;
/// Return negative errno directly instead of setting thread-local errno.
pub const ULF_NO_ERRNO: u32 = 0x0100_0000;

const EFAULT: i32 = 14;
const EINVAL: i32 = 22;
const ENOENT: i32 = 2;
const ETIMEDOUT: i32 = 60;

#[derive(Default)]
struct WaitState {
    waiters: u32,
    wake_seq: u64,
    pending_single_wakes: u32,
}

struct WaitSlot {
    state: Mutex<WaitState>,
    cv: Condvar,
}

impl WaitSlot {
    fn new() -> Self {
        Self {
            state: Mutex::new(WaitState::default()),
            cv: Condvar::new(),
        }
    }
}

/// Thread-safe Darwin ulock wait/wake table.
///
/// Maps lock-word addresses (`usize`) to per-address wait slots backed by
/// `Mutex` + `Condvar`, with an optional `SYS_futex` fast path on Linux.
pub struct UlockTable {
    slots: Mutex<HashMap<usize, Arc<WaitSlot>>>,
    use_linux_futex: bool,
}

impl Default for UlockTable {
    fn default() -> Self {
        Self::new()
    }
}

impl UlockTable {
    /// Creates a new [`UlockTable`] with the Linux `SYS_futex` fast path enabled
    /// when running on `target_os = "linux"`.
    pub fn new() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            use_linux_futex: cfg!(target_os = "linux"),
        }
    }

    /// Creates a [`UlockTable`] that always uses the portable `Mutex`/`Condvar`
    /// implementation (useful for deterministic cross-platform testing).
    pub fn new_portable() -> Self {
        Self {
            slots: Mutex::new(HashMap::new()),
            use_linux_futex: false,
        }
    }

    /// Returns `true` if the Linux `SYS_futex` fast path is enabled.
    pub fn uses_linux_futex(&self) -> bool {
        self.use_linux_futex
    }

    fn slot_for(&self, addr: usize) -> Arc<WaitSlot> {
        let mut guard = self.slots.lock().unwrap();
        guard
            .entry(addr)
            .or_insert_with(|| Arc::new(WaitSlot::new()))
            .clone()
    }

    fn maybe_cleanup_slot(&self, addr: usize, slot: &Arc<WaitSlot>) {
        let state = slot.state.lock().unwrap();
        if state.waiters == 0 && state.pending_single_wakes == 0 {
            drop(state);
            let mut guard = self.slots.lock().unwrap();
            if let Some(current) = guard.get(&addr) {
                if Arc::ptr_eq(current, slot) {
                    let s = current.state.lock().unwrap();
                    if s.waiters == 0 && s.pending_single_wakes == 0 {
                        drop(s);
                        guard.remove(&addr);
                    }
                }
            }
        }
    }

    /// Performs a Darwin `ulock_wait` on `addr`.
    ///
    /// - `operation`: opcode (`UL_COMPARE_AND_WAIT`, etc.) | flags.
    /// - `addr`: pointer to the 32-bit or 64-bit lock word.
    /// - `value`: expected lock word value.
    /// - `timeout_us`: timeout in microseconds (`0` = wait indefinitely).
    ///
    /// Returns `Ok(remaining_waiters)` on success or `Err(errno)` on failure.
    ///
    /// # Safety
    ///
    /// `addr` must either be null (returns `Err(EFAULT)`) or point to a valid,
    /// properly aligned 32-bit (or 64-bit for `*64*` opcodes) atomic word that
    /// remains live for the duration of the call.
    pub unsafe fn ulock_wait(
        &self,
        operation: u32,
        addr: usize,
        value: u64,
        timeout_us: u32,
    ) -> Result<u32, i32> {
        if addr == 0 {
            return Err(EFAULT);
        }

        let opcode = operation & UL_OPCODE_MASK;
        let is_64bit = matches!(
            opcode,
            UL_UNFAIR_LOCK64_SHARED | UL_COMPARE_AND_WAIT64 | UL_COMPARE_AND_WAIT64_SHARED
        );
        let is_supported = is_64bit
            || matches!(
                opcode,
                UL_COMPARE_AND_WAIT | UL_UNFAIR_LOCK | UL_COMPARE_AND_WAIT_SHARED
            );

        if !is_supported {
            return Err(EINVAL);
        }

        let align_req = if is_64bit { 8 } else { 4 };
        if addr % align_req != 0 {
            return Err(EINVAL);
        }

        #[cfg(target_os = "linux")]
        if self.use_linux_futex && !is_64bit {
            return linux_futex::futex_wait(addr as *const u32, value as u32, timeout_us);
        }

        let read_matches = || -> bool {
            if is_64bit {
                let atom = &*(addr as *const AtomicU64);
                atom.load(Ordering::SeqCst) == value
            } else {
                let atom = &*(addr as *const AtomicU32);
                atom.load(Ordering::SeqCst) == (value as u32)
            }
        };

        if !read_matches() {
            return Ok(0);
        }

        let slot = self.slot_for(addr);
        let mut state = slot.state.lock().unwrap();

        // Re-check under the slot lock to avoid missed wakeups.
        if !read_matches() {
            let remaining = state.waiters;
            drop(state);
            self.maybe_cleanup_slot(addr, &slot);
            return Ok(remaining);
        }

        state.waiters += 1;
        let initial_seq = state.wake_seq;
        let deadline = if timeout_us > 0 {
            Some(Instant::now() + Duration::from_micros(u64::from(timeout_us)))
        } else {
            None
        };

        let mut timed_out = false;
        loop {
            if state.wake_seq != initial_seq {
                if state.pending_single_wakes > 0 {
                    state.pending_single_wakes -= 1;
                }
                break;
            }

            if let Some(dl) = deadline {
                let now = Instant::now();
                if now >= dl {
                    timed_out = true;
                    break;
                }
                let (next_state, wait_res) = slot.cv.wait_timeout(state, dl - now).unwrap();
                state = next_state;
                if wait_res.timed_out() && state.wake_seq == initial_seq {
                    timed_out = true;
                    break;
                }
            } else {
                state = slot.cv.wait(state).unwrap();
            }
        }

        state.waiters -= 1;
        let remaining = state.waiters;
        drop(state);
        self.maybe_cleanup_slot(addr, &slot);

        if timed_out {
            Err(ETIMEDOUT)
        } else {
            Ok(remaining)
        }
    }

    /// Performs a Darwin `ulock_wake` on `addr`.
    ///
    /// - `operation`: opcode | flags (`ULF_WAKE_ALL`, `ULF_WAKE_THREAD`, `ULF_NO_ERRNO`).
    /// - `addr`: lock-word address.
    /// - `wake_value`: optional thread identifier when `ULF_WAKE_THREAD` is set.
    ///
    /// Returns `Ok(woken_count)` on success or `Err(errno)` if no waiters were present
    /// (unless `ULF_NO_ERRNO` is set, in which case `Ok(0)` is returned).
    pub fn ulock_wake(&self, operation: u32, addr: usize, _wake_value: u64) -> Result<u32, i32> {
        if addr == 0 {
            return Err(EFAULT);
        }

        let opcode = operation & UL_OPCODE_MASK;
        if !matches!(
            opcode,
            UL_COMPARE_AND_WAIT
                | UL_UNFAIR_LOCK
                | UL_COMPARE_AND_WAIT_SHARED
                | UL_UNFAIR_LOCK64_SHARED
                | UL_COMPARE_AND_WAIT64
                | UL_COMPARE_AND_WAIT64_SHARED
        ) {
            return Err(EINVAL);
        }

        let wake_all = (operation & ULF_WAKE_ALL) != 0;
        let no_errno = (operation & ULF_NO_ERRNO) != 0;

        #[cfg(target_os = "linux")]
        if self.use_linux_futex
            && !matches!(
                opcode,
                UL_UNFAIR_LOCK64_SHARED | UL_COMPARE_AND_WAIT64 | UL_COMPARE_AND_WAIT64_SHARED
            )
        {
            return linux_futex::futex_wake(addr as *const u32, wake_all, no_errno);
        }

        let slot = {
            let guard = self.slots.lock().unwrap();
            guard.get(&addr).cloned()
        };

        let Some(slot) = slot else {
            return if no_errno { Ok(0) } else { Err(ENOENT) };
        };

        let mut state = slot.state.lock().unwrap();
        if state.waiters == 0 {
            drop(state);
            return if no_errno { Ok(0) } else { Err(ENOENT) };
        }

        state.wake_seq = state.wake_seq.wrapping_add(1);
        let woken = if wake_all {
            let count = state.waiters;
            state.pending_single_wakes = 0;
            slot.cv.notify_all();
            count
        } else {
            state.pending_single_wakes = state.pending_single_wakes.saturating_add(1);
            slot.cv.notify_one();
            1
        };

        Ok(woken)
    }

    /// Safe wrapper around [`UlockTable::ulock_wait`] for a 32-bit [`AtomicU32`].
    pub fn wait_u32(
        &self,
        atom: &AtomicU32,
        operation: u32,
        expected: u32,
        timeout_us: u32,
    ) -> Result<u32, i32> {
        let addr = (atom as *const AtomicU32) as usize;
        // Safety: `atom` is a valid aligned `AtomicU32` reference live for this call.
        unsafe { self.ulock_wait(operation, addr, u64::from(expected), timeout_us) }
    }

    /// Safe wrapper around [`UlockTable::ulock_wake`] for a 32-bit [`AtomicU32`].
    pub fn wake_u32(&self, atom: &AtomicU32, operation: u32) -> Result<u32, i32> {
        let addr = (atom as *const AtomicU32) as usize;
        self.ulock_wake(operation, addr, 0)
    }
}

#[cfg(target_os = "linux")]
mod linux_futex {
    use super::{EAGAIN_LINUX, EINTR_LINUX, ENOENT, ETIMEDOUT};
    use std::ptr;

    #[cfg(target_arch = "x86_64")]
    const SYS_FUTEX: isize = 202;
    #[cfg(target_arch = "aarch64")]
    const SYS_FUTEX: isize = 98;
    #[cfg(any(target_arch = "x86", target_arch = "arm"))]
    const SYS_FUTEX: isize = 240;
    #[cfg(target_arch = "riscv64")]
    const SYS_FUTEX: isize = 98;

    const FUTEX_WAIT_PRIVATE: i32 = 128;
    const FUTEX_WAKE_PRIVATE: i32 = 129;

    #[repr(C)]
    struct Timespec {
        tv_sec: i64,
        tv_nsec: i64,
    }

    extern "C" {
        fn syscall(number: isize, ...) -> isize;
        fn __errno_location() -> *mut i32;
    }

    pub unsafe fn futex_wait(addr: *const u32, expected: u32, timeout_us: u32) -> Result<u32, i32> {
        let ts = if timeout_us > 0 {
            Some(Timespec {
                tv_sec: i64::from(timeout_us / 1_000_000),
                tv_nsec: i64::from(timeout_us % 1_000_000) * 1_000,
            })
        } else {
            None
        };
        let ts_ptr = ts.as_ref().map_or(ptr::null(), |t| t as *const Timespec);

        let rc = syscall(
            SYS_FUTEX,
            addr,
            FUTEX_WAIT_PRIVATE,
            expected,
            ts_ptr,
            ptr::null::<u32>(),
            0u32,
        );
        if rc == 0 {
            return Ok(0);
        }
        let err = *__errno_location();
        match err {
            EAGAIN_LINUX | EINTR_LINUX => Ok(0),
            110 => Err(ETIMEDOUT), // Linux ETIMEDOUT = 110 -> Darwin 60
            other => Err(other),
        }
    }

    pub fn futex_wake(addr: *const u32, wake_all: bool, no_errno: bool) -> Result<u32, i32> {
        let count = if wake_all { i32::MAX } else { 1 };
        let rc = unsafe {
            syscall(
                SYS_FUTEX,
                addr,
                FUTEX_WAKE_PRIVATE,
                count,
                ptr::null::<Timespec>(),
                ptr::null::<u32>(),
                0u32,
            )
        };
        if rc < 0 {
            let err = unsafe { *__errno_location() };
            return Err(err);
        }
        let woken = rc as u32;
        if woken == 0 && !no_errno {
            Err(ENOENT)
        } else {
            Ok(woken)
        }
    }
}

#[cfg(target_os = "linux")]
const EAGAIN_LINUX: i32 = 11;
#[cfg(target_os = "linux")]
const EINTR_LINUX: i32 = 4;

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::AtomicBool;
    use std::thread;

    #[test]
    fn ulock_wait_returns_immediately_when_value_differs() {
        let table = UlockTable::new_portable();
        let word = AtomicU32::new(42);
        let res = table.wait_u32(&word, UL_COMPARE_AND_WAIT, 0, 50_000);
        assert_eq!(res, Ok(0));
    }

    #[test]
    fn ulock_wait_times_out_when_not_woken() {
        let table = UlockTable::new_portable();
        let word = AtomicU32::new(7);
        let start = Instant::now();
        let res = table.wait_u32(&word, UL_COMPARE_AND_WAIT, 7, 15_000);
        assert_eq!(res, Err(ETIMEDOUT));
        assert!(start.elapsed() >= Duration::from_millis(10));
    }

    #[test]
    fn ulock_wake_single_wakes_waiter() {
        let table = Arc::new(UlockTable::new_portable());
        let word = Arc::new(AtomicU32::new(1));
        let woken_flag = Arc::new(AtomicBool::new(false));

        let t_table = Arc::clone(&table);
        let t_word = Arc::clone(&word);
        let t_flag = Arc::clone(&woken_flag);

        let handle = thread::spawn(move || {
            let res = t_table.wait_u32(&t_word, UL_COMPARE_AND_WAIT, 1, 2_000_000);
            t_flag.store(true, Ordering::SeqCst);
            res
        });

        // Wait until the thread is parked in the wait table.
        for _ in 0..100 {
            if let Ok(n) = table.wake_u32(&word, UL_COMPARE_AND_WAIT) {
                if n == 1 {
                    break;
                }
            }
            thread::sleep(Duration::from_millis(2));
        }

        let res = handle.join().unwrap();
        assert_eq!(res, Ok(0));
        assert!(woken_flag.load(Ordering::SeqCst));
    }

    #[test]
    fn ulock_wake_all_wakes_all_waiters() {
        let table = Arc::new(UlockTable::new_portable());
        let word = Arc::new(AtomicU32::new(99));

        let mut handles = Vec::new();
        for _ in 0..3 {
            let t_table = Arc::clone(&table);
            let t_word = Arc::clone(&word);
            handles.push(thread::spawn(move || {
                t_table.wait_u32(&t_word, UL_COMPARE_AND_WAIT, 99, 2_000_000)
            }));
        }

        // Wait until all 3 waiters are registered.
        let addr = (&*word as *const AtomicU32) as usize;
        for _ in 0..200 {
            let count = {
                let guard = table.slots.lock().unwrap();
                guard
                    .get(&addr)
                    .map(|s| s.state.lock().unwrap().waiters)
                    .unwrap_or(0)
            };
            if count == 3 {
                break;
            }
            thread::sleep(Duration::from_millis(2));
        }

        let woken = table
            .wake_u32(&word, UL_COMPARE_AND_WAIT | ULF_WAKE_ALL)
            .unwrap();
        assert_eq!(woken, 3);

        for h in handles {
            assert!(h.join().unwrap().is_ok());
        }
    }

    #[test]
    fn ulock_wake_without_waiters_respects_no_errno() {
        let table = UlockTable::new_portable();
        let word = AtomicU32::new(0);
        assert_eq!(table.wake_u32(&word, UL_COMPARE_AND_WAIT), Err(ENOENT));
        assert_eq!(
            table.wake_u32(&word, UL_COMPARE_AND_WAIT | ULF_NO_ERRNO),
            Ok(0)
        );
    }

    #[test]
    fn ulock_rejects_null_and_invalid_opcode() {
        let table = UlockTable::new_portable();
        unsafe {
            assert_eq!(table.ulock_wait(UL_COMPARE_AND_WAIT, 0, 0, 0), Err(EFAULT));
            assert_eq!(table.ulock_wait(0x7f, 0x1000, 0, 0), Err(EINVAL));
        }
        assert_eq!(table.ulock_wake(UL_COMPARE_AND_WAIT, 0, 0), Err(EFAULT));
        assert_eq!(table.ulock_wake(0x7f, 0x1000, 0), Err(EINVAL));
    }
}

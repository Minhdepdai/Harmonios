//! Darwin semaphore waits backed by real timer/signal notification.
//!
//! The native gate is released while the host condition variable waits, so
//! worker threads can register and publish expirations. No timer is fabricated:
//! an infinite wait resumes only for a real notification, process stop, or a
//! finite Darwin deadline.

use super::{ordinary_kqueue::clock_now, Process, TrapFrame};
use std::sync::atomic::Ordering;
use std::time::Duration;

const EINTR: u32 = 4;
const EINVAL: u32 = 22;
const ETIMEDOUT: u32 = 60;

fn post(pending: &std::sync::atomic::AtomicU32) {
    let _ = pending.compare_exchange(0, 1, Ordering::AcqRel, Ordering::Acquire);
}

/// Coalesce timer-originated signals and wake native receive waiters. The
/// signal-thread and main-event waiters have independent slots so one cannot
/// consume the other's notification.
pub(crate) fn notify_signal(process: &Process) {
    post(&process.signal_pending);
    post(&process.event_pending);
    process.xpc.notify();
}

pub(super) fn consume_signal(process: &Process) -> bool {
    let mut pending = process.signal_pending.load(Ordering::Acquire);
    while pending != 0 {
        match process.signal_pending.compare_exchange_weak(
            pending,
            pending - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => pending = actual,
        }
    }
    false
}

fn consume_event(process: &Process) -> bool {
    let mut pending = process.event_pending.load(Ordering::Acquire);
    while pending != 0 {
        match process.event_pending.compare_exchange_weak(
            pending,
            pending - 1,
            Ordering::AcqRel,
            Ordering::Acquire,
        ) {
            Ok(_) => return true,
            Err(actual) => pending = actual,
        }
    }
    false
}

/// sigsuspend_nocancel always reports the interrupted-wait result (`EINTR`).
/// In Full Simulator Mode (`libdispatch` `_dispatch_sigsuspend` helper thread),
/// release the execution gate and block until a signal notification or process
/// stop arrives instead of busy-spinning at 37k traps/sec.
pub(super) fn suspend(process: &Process, _frame: &TrapFrame) -> Option<u32> {
    if let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) {
        loop {
            if consume_signal(process) || process.stopping.load(Ordering::Acquire) {
                return Some(EINTR);
            }
            let observed = process.xpc.notification_epoch();
            if consume_signal(process) || process.stopping.load(Ordering::Acquire) {
                return Some(EINTR);
            }
            unsafe { leave() };
            process
                .xpc
                .wait_for_notification(observed, Some(Duration::from_millis(200)));
            unsafe { enter() };
        }
    }
    consume_signal(process);
    Some(EINTR) // Mapped by libc's cerror path to -1/errno.
}

/// Blocking `__sigwait` / `__sigwait_nocancel` for Full Simulator Mode daemons.
pub(super) fn sigwait_sim(process: &Process, frame: &TrapFrame) -> Result<(), u32> {
    let Some((leave, enter)) = process.wait_leave.zip(process.wait_enter) else {
        return Ok(());
    };
    loop {
        if process.stopping.load(Ordering::Acquire) {
            return Err(EINTR);
        }
        if consume_signal(process) {
            let out_ptr = frame.arguments[1];
            if out_ptr != 0 {
                if let Some(write) = process.copy_out {
                    let sig = 20u32.to_le_bytes(); // Darwin SIGCHLD (20)
                    if unsafe { write(process.host_context, out_ptr, sig.as_ptr(), 4) } != 0 {
                        return Err(14); // EFAULT
                    }
                }
            }
            return Ok(());
        }
        let observed = process.xpc.notification_epoch();
        if process.stopping.load(Ordering::Acquire) {
            return Err(EINTR);
        }
        unsafe { leave() };
        process
            .xpc
            .wait_for_notification(observed, Some(Duration::from_millis(200)));
        unsafe { enter() };
    }
}

pub(super) fn semwait(process: &Process, frame: &TrapFrame) -> Option<u32> {
    // Darwin ABI: int __semwait_signal(int cond_sem, int mutex_sem, int timeout,
    // int relative, int64_t tv_sec, int32_t tv_nsec). Mask 32-bit args since
    // ARM64 callers may leave upper 32 bits dirty.
    let timeout = frame.arguments[2] as u32;
    let relative = frame.arguments[3] as u32;
    let seconds = frame.arguments[4];
    let nanoseconds_i32 = frame.arguments[5] as i32;
    if !matches!(relative, 0 | 1) || !(0..1_000_000_000).contains(&nanoseconds_i32) {
        return Some(EINVAL);
    }
    let nanoseconds = nanoseconds_i32 as u64;
    if timeout > 1 || seconds > i64::MAX as u64 {
        return Some(EINVAL);
    }
    let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) else {
        return (timeout == 1).then_some(ETIMEDOUT);
    };
    let now = match clock_now(process) {
        Ok(value) => value,
        Err(error) => return Some(error),
    };
    let duration = match seconds
        .checked_mul(1_000_000_000)
        .and_then(|value| value.checked_add(nanoseconds))
    {
        Some(value) => value,
        None => return Some(EINVAL),
    };
    let deadline = if timeout == 0 {
        None
    } else if relative == 1 {
        Some(now.saturating_add(duration))
    } else if duration >= 1_000_000_000_000_000_000 {
        // Absolute CLOCK_REALTIME (Unix epoch) deadline: convert relative to
        // wall-clock time so we never sleep 50+ years against monotonic clock_now.
        let realtime_now = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_nanos() as u64)
            .unwrap_or(0);
        let delta = duration.saturating_sub(realtime_now);
        Some(now.saturating_add(delta))
    } else {
        Some(duration)
    };
    if let Some(deadline) = deadline {
        if deadline.saturating_sub(now) >= 3_000_000_000 {
            static LOGGED: std::sync::atomic::AtomicU32 = std::sync::atomic::AtomicU32::new(0);
            if LOGGED.fetch_add(1, Ordering::Relaxed) < 8 {
                eprintln!(
                    "SimLongSemwait: pid={} cond=0x{:x} mutex=0x{:x} rel={} sec={} nsec={} delta_ms={}",
                    process.pid,
                    frame.arguments[0] as u32,
                    frame.arguments[1] as u32,
                    relative,
                    seconds,
                    nanoseconds,
                    deadline.saturating_sub(now) / 1_000_000
                );
            }
        }
        // Timed sleep (usleep / nanosleep / timed semwait): never wake
        // spuriously on unrelated Mach-timer/XPC notifications, and release
        // the native scheduler gate once for the entire sleep duration.
        unsafe { leave() };
        loop {
            if process.stopping.load(Ordering::Acquire) {
                unsafe { enter() };
                return Some(EINTR);
            }
            let now = match clock_now(process) {
                Ok(value) => value,
                Err(error) => {
                    unsafe { enter() };
                    return Some(error);
                }
            };
            if now >= deadline {
                unsafe { enter() };
                return Some(ETIMEDOUT);
            }
            let remaining = Duration::from_nanos(deadline - now);
            std::thread::sleep(remaining.min(Duration::from_millis(200)));
        }
    }
    loop {
        if consume_event(process)
            || consume_signal(process)
            || process.stopping.load(Ordering::Acquire)
        {
            return Some(EINTR);
        }
        let observed = process.xpc.notification_epoch();
        if consume_event(process)
            || consume_signal(process)
            || process.stopping.load(Ordering::Acquire)
        {
            return Some(EINTR);
        }
        unsafe { leave() };
        process.xpc.wait_for_notification(observed, None);
        unsafe { enter() };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn frame(timeout: u64, relative: u64, seconds: u64, nanoseconds: u64) -> TrapFrame {
        TrapFrame {
            number: 423,
            arguments: [2563, 0, timeout, relative, seconds, nanoseconds, 0, 0],
            ..Default::default()
        }
    }

    #[test]
    fn suspend_consumes_only_a_real_pending_signal() {
        let process = Process::new(1, 0, 2);
        let frame = frame(0, 1, 0, 0);
        assert_eq!(suspend(&process, &frame), Some(4));
        notify_signal(&process);
        assert_eq!(process.signal_pending.load(Ordering::Acquire), 1);
        assert_eq!(suspend(&process, &frame), Some(4));
        assert_eq!(process.signal_pending.load(Ordering::Acquire), 0);
    }

    #[test]
    fn untimed_wait_wakes_for_a_real_timer_notification() {
        unsafe extern "C" fn leave() {}
        unsafe extern "C" fn enter() {}
        unsafe extern "C" fn clock(_: *const std::ffi::c_void, _: u32, value: *mut u64) -> u32 {
            *value = 1;
            0
        }
        let mut process = Process::new(1, 0, 2);
        process.clock = Some(clock);
        process.wait_leave = Some(leave);
        process.wait_enter = Some(enter);
        std::thread::scope(|scope| {
            let address = &process as *const Process as usize;
            scope.spawn(move || {
                std::thread::sleep(Duration::from_millis(2));
                unsafe { notify_signal(&*(address as *const Process)) };
            });
            assert_eq!(semwait(&process, &frame(0, 1, 0, 0)), Some(EINTR));
        });
        assert_eq!(process.event_pending.load(Ordering::Acquire), 0);
        assert_eq!(process.signal_pending.load(Ordering::Acquire), 1);
        assert_eq!(suspend(&process, &frame(0, 1, 0, 0)), Some(EINTR));
        assert_eq!(process.signal_pending.load(Ordering::Acquire), 0);
    }

    #[test]
    fn timer_notification_has_independent_waiters() {
        let process = Process::new(1, 0, 2);
        notify_signal(&process);
        assert_eq!(suspend(&process, &frame(0, 1, 0, 0)), Some(EINTR));
        assert_eq!(process.event_pending.load(Ordering::Acquire), 1);
        assert_eq!(process.signal_pending.load(Ordering::Acquire), 0);
        assert!(consume_event(&process));
    }

    #[test]
    fn timed_wait_returns_etimedout_and_malformed_values_are_rejected() {
        let process = Process::new(1, 0, 2);
        assert_eq!(
            semwait(&process, &frame(1, 1, 0, 10_000_000)),
            Some(ETIMEDOUT)
        );
        assert_eq!(semwait(&process, &frame(1, 0, 2, 0)), Some(ETIMEDOUT));
        for args in [(2, 1, 0, 0), (1, 2, 0, 0), (1, 1, 0, 1_000_000_000)] {
            assert_eq!(
                semwait(&process, &frame(args.0, args.1, args.2, args.3)),
                Some(EINVAL)
            );
        }
        assert_eq!(semwait(&process, &frame(0, 1, 0, 0)), None);
    }

    #[test]
    fn timed_wait_ignores_unrelated_timer_signal_notifications() {
        use std::sync::atomic::{AtomicU64, Ordering};
        static CLOCK_NS: AtomicU64 = AtomicU64::new(1_000_000);
        unsafe extern "C" fn leave() {}
        unsafe extern "C" fn enter() {}
        unsafe extern "C" fn clock(_: *const std::ffi::c_void, _: u32, value: *mut u64) -> u32 {
            // Advance 5ms on each poll so the 2ms timed wait reaches its deadline cleanly.
            *value = CLOCK_NS.fetch_add(5_000_000, Ordering::Relaxed);
            0
        }
        let mut process = Process::new(1, 0, 2);
        process.clock = Some(clock);
        process.wait_leave = Some(leave);
        process.wait_enter = Some(enter);
        notify_signal(&process);
        assert_eq!(
            semwait(&process, &frame(1, 1, 0, 2_000_000)),
            Some(ETIMEDOUT)
        );
        // Absolute Unix-epoch deadline in the past returns ETIMEDOUT immediately
        // instead of comparing against monotonic uptime.
        assert_eq!(
            semwait(&process, &frame(1, 0, 1_500_000_000, 0)),
            Some(ETIMEDOUT)
        );
    }
}

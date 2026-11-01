//! Darwin semaphore waits in the current single-guest-thread model.
//!
//! A timed wait cannot observe a signal from another guest thread because no
//! such thread can execute while the only guest thread is blocked. Returning
//! the kernel's real timeout result lets libpthread take its normal timed-wait
//! path. Untimed waits remain unsupported rather than pretending to block.

use super::{Process, TrapFrame};
use std::sync::atomic::Ordering;

const EINVAL: u32 = 22;
const ETIMEDOUT: u32 = 60;

/// Coalesce timer-originated signals and wake native receive waiters.
pub(super) fn notify_signal(process: &Process) {
    let _ = process
        .signal_pending
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
            (pending == 0).then_some(1)
        });
    process.xpc.notify();
}

pub(super) fn consume_signal(process: &Process) -> bool {
    process
        .signal_pending
        .fetch_update(Ordering::AcqRel, Ordering::Acquire, |pending| {
            if pending == 0 {
                None
            } else {
                Some(pending - 1)
            }
        })
        .is_ok()
}

/// sigsuspend_nocancel always reports the interrupted-wait result. The trap
/// boundary is nonblocking; a real timer publication is consumed when present.
pub(super) fn suspend(process: &Process, _frame: &TrapFrame) -> Option<u32> {
    consume_signal(process);
    Some(4) // EINTR, mapped by libc's cerror path to -1/errno.
}

pub(super) fn semwait(process: &Process, frame: &TrapFrame) -> Option<u32> {
    let timeout = frame.arguments[2];
    let relative = frame.arguments[3];
    let seconds = frame.arguments[4];
    let nanoseconds = frame.arguments[5];
    if !matches!(relative, 0 | 1) || nanoseconds >= 1_000_000_000 {
        return Some(EINVAL);
    }
    // An untimed wait has no observable completion in the single-threaded
    // compatibility model. Leave it on the existing ENOSYS path.
    if timeout == 0 {
        return None;
    }
    if timeout != 1 || seconds > i64::MAX as u64 {
        return Some(EINVAL);
    }
    // Do not sleep in the trap/signal handler. A single gate handoff lets a
    // dynamic signal thread service its pending trap before libdispatch retries.
    if let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) {
        unsafe { leave() };
        for _ in 0..1024 {
            std::thread::yield_now();
        }
        unsafe { enter() };
    }
    Some(ETIMEDOUT)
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
}

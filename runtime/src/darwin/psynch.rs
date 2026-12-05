//! Process-private firstfit mutex and condition-variable waits. Queue and
//! prepost behavior follows Apple libpthread kern/kern_synch.c
//! (42d026df5b07825070f60134b980a1ec2552dfee).

use super::{Process, TrapFrame, CARRY, DARWIN_ENOSYS};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

const POLICY_MASK: u32 = 0x1c0;
const FIRSTFIT: u32 = 0x80;
const PRIVATE: u32 = 0x20;
const SHARING_MASK: u32 = 0x30;
const COUNT_MASK: u32 = !0xff;
const KBIT_EBIT: u32 = 3;
const PTHRW_INC: u32 = 0x100;
const CV_DROPLOCK_NEED_WAKE: u32 = 0x1000;
const DARWIN_EINTR: u64 = 4;
const DARWIN_EINVAL: u64 = 22;
const DARWIN_ETIMEDOUT: u64 = 60;

#[derive(Default)]
struct Slot {
    result: Mutex<Option<u32>>,
    wake: Condvar,
}

#[derive(Default)]
struct Queue {
    preposts: u32,
    waiters: VecDeque<(u32, Arc<Slot>)>,
}

#[derive(Default)]
struct CondQueue {
    signal_preposts: u32,
    broad_sgen: Option<u32>,
    waiters: VecDeque<(u32, Arc<Slot>)>,
}

#[derive(Default)]
struct Tables {
    mutexes: HashMap<u64, Queue>,
    conds: HashMap<u64, CondQueue>,
}

#[derive(Default)]
pub(super) struct State(Mutex<Tables>);

fn seq_ge(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

impl State {
    fn register(&self, address: u64, generation: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.0.lock().unwrap();
        let queue = tables.mutexes.entry(address).or_default();
        if queue.preposts > 0 {
            queue.preposts -= 1;
            let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
            if queue.preposts == 0 && queue.waiters.is_empty() {
                tables.mutexes.remove(&address);
            }
            return Ok(high | KBIT_EBIT);
        }
        let slot = Arc::new(Slot::default());
        queue.waiters.push_back((generation, Arc::clone(&slot)));
        Err(slot)
    }

    fn post(&self, address: u64) {
        let mut tables = self.0.lock().unwrap();
        let queue = tables.mutexes.entry(address).or_default();
        let Some((generation, slot)) = queue.waiters.pop_front() else {
            queue.preposts = queue.preposts.saturating_add(1);
            return;
        };
        let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
        *slot.result.lock().unwrap() = Some(high | KBIT_EBIT);
        slot.wake.notify_one();
        if queue.waiters.is_empty() && queue.preposts == 0 {
            tables.mutexes.remove(&address);
        }
    }

    fn cancel(&self, address: u64, slot: &Arc<Slot>) {
        let mut tables = self.0.lock().unwrap();
        if let Some(queue) = tables.mutexes.get_mut(&address) {
            queue.waiters.retain(|(_, other)| !Arc::ptr_eq(slot, other));
            if queue.waiters.is_empty() && queue.preposts == 0 {
                tables.mutexes.remove(&address);
            }
        }
    }

    fn cv_register(&self, cv: u64, lgen: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.0.lock().unwrap();
        let queue = tables.conds.entry(cv).or_default();
        if queue.broad_sgen.is_some_and(|sgen| seq_ge(sgen, lgen)) {
            return Ok(PTHRW_INC);
        }
        if queue.signal_preposts > 0 {
            queue.signal_preposts -= 1;
            if queue.waiters.is_empty() && queue.signal_preposts == 0 && queue.broad_sgen.is_none()
            {
                tables.conds.remove(&cv);
            }
            return Ok(PTHRW_INC);
        }
        let slot = Arc::new(Slot::default());
        queue.waiters.push_back((lgen, Arc::clone(&slot)));
        Err(slot)
    }

    fn cv_signal(&self, cv: u64) {
        let mut tables = self.0.lock().unwrap();
        let queue = tables.conds.entry(cv).or_default();
        let Some((_, slot)) = queue.waiters.pop_front() else {
            queue.signal_preposts = queue.signal_preposts.saturating_add(1);
            return;
        };
        *slot.result.lock().unwrap() = Some(PTHRW_INC);
        slot.wake.notify_one();
        if queue.waiters.is_empty() && queue.signal_preposts == 0 && queue.broad_sgen.is_none() {
            tables.conds.remove(&cv);
        }
    }

    fn cv_broadcast(&self, cv: u64, sgen: u32) {
        let mut tables = self.0.lock().unwrap();
        let queue = tables.conds.entry(cv).or_default();
        if queue.broad_sgen.map_or(true, |prev| seq_ge(sgen, prev)) {
            queue.broad_sgen = Some(sgen);
        }
        queue.signal_preposts = 0;
        let mut remaining = VecDeque::new();
        while let Some((lgen, slot)) = queue.waiters.pop_front() {
            if seq_ge(sgen, lgen) {
                *slot.result.lock().unwrap() = Some(PTHRW_INC);
                slot.wake.notify_one();
            } else {
                remaining.push_back((lgen, slot));
            }
        }
        queue.waiters = remaining;
    }

    fn cv_clear_prepost(&self, cv: u64) {
        let mut tables = self.0.lock().unwrap();
        if let Some(queue) = tables.conds.get_mut(&cv) {
            queue.signal_preposts = 0;
            queue.broad_sgen = None;
            if queue.waiters.is_empty() {
                tables.conds.remove(&cv);
            }
        }
    }

    fn cv_cancel(&self, cv: u64, slot: &Arc<Slot>) {
        let mut tables = self.0.lock().unwrap();
        if let Some(queue) = tables.conds.get_mut(&cv) {
            queue.waiters.retain(|(_, other)| !Arc::ptr_eq(slot, other));
            if queue.waiters.is_empty() && queue.signal_preposts == 0 && queue.broad_sgen.is_none()
            {
                tables.conds.remove(&cv);
            }
        }
    }
}

type WaitHook = unsafe extern "C" fn();

fn wait(
    state: &State,
    stopping: &AtomicBool,
    hooks: Option<(WaitHook, WaitHook)>,
    address: u64,
    generation: u32,
) -> Result<u32, u64> {
    let slot = match state.register(address, generation) {
        Ok(value) => return Ok(value),
        Err(slot) => slot,
    };
    if let Some((leave, _)) = hooks {
        unsafe { leave() };
    }
    let mut result = slot.result.lock().unwrap();
    while result.is_none() && !stopping.load(Ordering::Acquire) {
        result = slot
            .wake
            .wait_timeout(result, Duration::from_millis(100))
            .unwrap()
            .0;
    }
    let value = *result;
    drop(result);
    if value.is_none() {
        state.cancel(address, &slot);
    }
    if let Some((_, enter)) = hooks {
        unsafe { enter() };
    }
    value.ok_or(DARWIN_EINTR)
}

fn cv_wait(
    state: &State,
    stopping: &AtomicBool,
    hooks: Option<(WaitHook, WaitHook)>,
    cv: u64,
    lgen: u32,
    timeout: Option<Duration>,
) -> Result<u32, u64> {
    let slot = match state.cv_register(cv, lgen) {
        Ok(value) => return Ok(value),
        Err(slot) => slot,
    };
    if let Some((leave, _)) = hooks {
        unsafe { leave() };
    }
    let deadline = timeout.map(|dur| Instant::now() + dur);
    let mut timed_out = false;
    let mut result = slot.result.lock().unwrap();
    while result.is_none() && !stopping.load(Ordering::Acquire) {
        let wait_for = match deadline {
            Some(end) => {
                let now = Instant::now();
                if now >= end {
                    timed_out = true;
                    break;
                }
                (end - now).min(Duration::from_millis(100))
            }
            None => Duration::from_millis(100),
        };
        result = slot.wake.wait_timeout(result, wait_for).unwrap().0;
    }
    let value = *result;
    drop(result);
    if value.is_none() {
        state.cv_cancel(cv, &slot);
    }
    if let Some((_, enter)) = hooks {
        unsafe { enter() };
    }
    match value {
        Some(v) => Ok(v),
        None if timed_out => Err(DARWIN_ETIMEDOUT),
        None => Err(DARWIN_EINTR),
    }
}

pub(super) fn dispatch(process: &Process, frame: &mut TrapFrame) {
    let result = match frame.number {
        301 | 302 => {
            let [address, mgen, _, _, flags, ..] = frame.arguments;
            let flags = flags as u32;
            if flags & (POLICY_MASK | SHARING_MASK) != FIRSTFIT | PRIVATE {
                Err(DARWIN_ENOSYS)
            } else if address == 0 || address & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else if frame.number == 301 {
                wait(
                    &process.psynch,
                    &process.stopping,
                    process.wait_leave.zip(process.wait_enter),
                    address,
                    mgen as u32 & COUNT_MASK,
                )
            } else {
                process.psynch.post(address);
                Ok(0)
            }
        }
        303 => {
            // __psynch_cvbroad(cv, cvlsgen, cvudgen, flags, mutex, mugen, tid)
            // Apple libpthread packs the broadcast upper sequence (L-word) in
            // the low 32 bits of cvlsgen and the prior S-word in the high 32.
            let [cv, cvlsgen, ..] = frame.arguments;
            if cv == 0 || cv & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                let lgen = (cvlsgen as u32) & COUNT_MASK;
                let sgen = ((cvlsgen >> 32) as u32) & COUNT_MASK;
                let target = if seq_ge(lgen, sgen) { lgen } else { sgen };
                process.psynch.cv_broadcast(cv, target);
                Ok(0)
            }
        }
        304 => {
            // __psynch_cvsignal(cv, cvlsgen, cvugen, thread_port, mutex, mugen, tid, flags)
            let [cv, ..] = frame.arguments;
            if cv == 0 || cv & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                process.psynch.cv_signal(cv);
                Ok(0)
            }
        }
        305 => {
            // __psynch_cvwait(cv, cvlsgen, cvugen, mutex, mugen, flags, sec, nsec)
            let [cv, cvlsgen, _cvugen, mutex, _mugen, flags, sec, nsec] = frame.arguments;
            if cv == 0 || cv & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                if mutex != 0 && mutex & 3 == 0 && (flags as u32 & CV_DROPLOCK_NEED_WAKE) != 0 {
                    process.psynch.post(mutex);
                }
                let lgen = (cvlsgen as u32) & COUNT_MASK;
                let sec_i64 = sec as i64;
                let nsec_u32 = nsec as u32;
                let timeout = if sec_i64 < 0 {
                    Some(Duration::ZERO)
                } else if sec_i64 > 0 || nsec_u32 > 0 {
                    Some(Duration::new(sec_i64 as u64, nsec_u32.min(999_999_999)))
                } else {
                    None
                };
                cv_wait(
                    &process.psynch,
                    &process.stopping,
                    process.wait_leave.zip(process.wait_enter),
                    cv,
                    lgen,
                    timeout,
                )
            }
        }
        312 => {
            // __psynch_cvclrprepost(cv, prepo, preposeq, flags, tid)
            let [cv, ..] = frame.arguments;
            if cv == 0 || cv & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                process.psynch.cv_clear_prepost(cv);
                Ok(0)
            }
        }
        _ => Err(DARWIN_ENOSYS),
    };
    frame.result = match result {
        Ok(value) => {
            frame.nzcv &= !CARRY;
            [u64::from(value), 0]
        }
        Err(errno) => {
            frame.nzcv |= CARRY;
            [errno, 0]
        }
    };
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn prepost_is_consumed_by_only_one_waiter() {
        let psynch = State::default();
        psynch.post(0x1000);
        assert!(matches!(psynch.register(0x1000, 0x100), Ok(0x103)));
        assert!(psynch.register(0x1000, 0x200).is_err());
    }

    #[test]
    fn unlock_wakes_one_waiter_in_the_same_process_and_address() {
        let own = State::default();
        let other = State::default();
        let first = own.register(0x1000, 0x100).err().unwrap();
        let second = own.register(0x1000, 0x200).err().unwrap();
        other.post(0x1000);
        own.post(0x2000);
        assert_eq!(*first.result.lock().unwrap(), None);
        own.post(0x1000);
        assert_eq!(*first.result.lock().unwrap(), Some(0x203));
        assert_eq!(*second.result.lock().unwrap(), None);
        own.post(0x1000);
        assert_eq!(*second.result.lock().unwrap(), Some(0x203));
    }

    #[test]
    fn wait_yields_until_drop() {
        use std::sync::atomic::{AtomicU32, Ordering};
        use std::thread;

        static HOOKS: AtomicU32 = AtomicU32::new(0);
        unsafe extern "C" fn leave() {
            HOOKS.fetch_or(1, Ordering::Release);
        }
        unsafe extern "C" fn enter() {
            HOOKS.fetch_or(2, Ordering::Release);
        }

        let state = State::default();
        let stopping = AtomicBool::new(false);
        thread::scope(|scope| {
            let waiter =
                scope.spawn(|| wait(&state, &stopping, Some((leave, enter)), 0x1000, 0x100));
            let deadline = Instant::now() + Duration::from_secs(2);
            while HOOKS.load(Ordering::Acquire) == 0 && Instant::now() < deadline {
                thread::yield_now();
            }
            let before_drop = HOOKS.load(Ordering::Acquire);
            state.post(0x1000);
            assert_eq!(waiter.join().unwrap(), Ok(0x103));
            assert_eq!(before_drop, 1);
            assert_eq!(HOOKS.load(Ordering::Acquire), 3);
        });
    }

    #[test]
    fn cv_signal_and_prepost_wake_single_waiter() {
        let state = State::default();
        state.cv_signal(0x2000);
        assert_eq!(state.cv_register(0x2000, 0x100).ok(), Some(PTHRW_INC));
        assert!(state.cv_register(0x2000, 0x200).is_err());
    }

    #[test]
    fn cv_broadcast_wakes_prior_waiters_and_blocks_subsequent_waiters() {
        let state = State::default();
        let w1 = state.cv_register(0x3000, 0x100).err().unwrap();
        let w2 = state.cv_register(0x3000, 0x200).err().unwrap();
        state.cv_broadcast(0x3000, 0x300);
        assert_eq!(*w1.result.lock().unwrap(), Some(PTHRW_INC));
        assert_eq!(*w2.result.lock().unwrap(), Some(PTHRW_INC));
        // Late-arriving waiter from before broadcast (lgen <= 0x300) wakes immediately.
        assert_eq!(state.cv_register(0x3000, 0x300).ok(), Some(PTHRW_INC));
        // Waiter registered after broadcast (lgen = 0x400 > 0x300) blocks.
        assert!(state.cv_register(0x3000, 0x400).is_err());
        state.cv_clear_prepost(0x3000);
    }

    #[test]
    fn cv_wait_times_out_with_etimedout() {
        let state = State::default();
        let stopping = AtomicBool::new(false);
        let res = cv_wait(
            &state,
            &stopping,
            None,
            0x4000,
            0x100,
            Some(Duration::from_millis(10)),
        );
        assert_eq!(res, Err(DARWIN_ETIMEDOUT));
    }
}

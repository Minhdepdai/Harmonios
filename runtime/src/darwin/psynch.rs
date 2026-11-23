//! Process-private firstfit mutex waits. Queue and prepost behavior follows
//! Apple libpthread kern/kern_synch.c (42d026df5b07825070f60134b980a1ec2552dfee).

use super::{Process, TrapFrame, CARRY, DARWIN_ENOSYS};
use std::collections::{HashMap, VecDeque};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::Duration;

const POLICY_MASK: u32 = 0x1c0;
const FIRSTFIT: u32 = 0x80;
const PRIVATE: u32 = 0x20;
const SHARING_MASK: u32 = 0x30;
const COUNT_MASK: u32 = !0xff;
const KBIT_EBIT: u32 = 3;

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
pub(super) struct State(Mutex<HashMap<u64, Queue>>);

impl State {
    fn register(&self, address: u64, generation: u32) -> Result<u32, Arc<Slot>> {
        let mut queues = self.0.lock().unwrap();
        let queue = queues.entry(address).or_default();
        if queue.preposts > 0 {
            queue.preposts -= 1;
            let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
            if queue.preposts == 0 && queue.waiters.is_empty() {
                queues.remove(&address);
            }
            return Ok(high | KBIT_EBIT);
        }
        let slot = Arc::new(Slot::default());
        queue.waiters.push_back((generation, Arc::clone(&slot)));
        Err(slot)
    }

    fn post(&self, address: u64) {
        let mut queues = self.0.lock().unwrap();
        let queue = queues.entry(address).or_default();
        let Some((generation, slot)) = queue.waiters.pop_front() else {
            queue.preposts = queue.preposts.saturating_add(1);
            return;
        };
        let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
        *slot.result.lock().unwrap() = Some(high | KBIT_EBIT);
        slot.wake.notify_one();
        if queue.waiters.is_empty() && queue.preposts == 0 {
            queues.remove(&address);
        }
    }

    fn cancel(&self, address: u64, slot: &Arc<Slot>) {
        let mut queues = self.0.lock().unwrap();
        if let Some(queue) = queues.get_mut(&address) {
            queue.waiters.retain(|(_, other)| !Arc::ptr_eq(slot, other));
            if queue.waiters.is_empty() && queue.preposts == 0 {
                queues.remove(&address);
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
    value.ok_or(4) // EINTR on process shutdown.
}

pub(super) fn dispatch(process: &Process, frame: &mut TrapFrame) {
    let [address, mgen, _, _, flags, ..] = frame.arguments;
    let flags = flags as u32;
    let result = if flags & (POLICY_MASK | SHARING_MASK) != FIRSTFIT | PRIVATE {
        Err(DARWIN_ENOSYS)
    } else if address == 0 || address & 3 != 0 {
        Err(22) // EINVAL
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
        use std::time::Instant;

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
}

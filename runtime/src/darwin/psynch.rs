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

// XNU pthread rwlock sequence/bit definitions (libpthread/kern/kern_synch.c)
const RW_INC: u32 = 0x100;
const RW_COUNT: u32 = !0xff;
const RWL_K: u32 = 0x01;
const RWL_E: u32 = 0x02;
const RWL_W: u32 = 0x04;
const RWL_M: u32 = 0x40;
const RWL_I: u32 = 0x80;
const RWS_S: u32 = 0x01;
const RWS_SAVE: u32 = 0x04;

fn rw_lower(x: u32, y: u32) -> bool {
    let (x, y) = (x & RW_COUNT, y & RW_COUNT);
    if x < y {
        (y - x) < (RW_COUNT / 2)
    } else {
        (x - y) > (RW_COUNT / 2)
    }
}

fn rw_higher(x: u32, y: u32) -> bool {
    let (x, y) = (x & RW_COUNT, y & RW_COUNT);
    if x > y {
        (x - y) < (RW_COUNT / 2)
    } else {
        (y - x) > (RW_COUNT / 2)
    }
}

fn rw_same(x: u32, y: u32) -> bool {
    (x & RW_COUNT) == (y & RW_COUNT)
}

fn rw_diff(mut upto: u32, mut lowest: u32) -> u32 {
    upto &= RW_COUNT;
    lowest &= RW_COUNT;
    if upto == lowest {
        return 0;
    }
    if rw_lower(upto, lowest) {
        std::mem::swap(&mut upto, &mut lowest);
    }
    let d = if upto > lowest {
        upto - lowest
    } else {
        (RW_COUNT - lowest).wrapping_add(upto).wrapping_add(RW_INC)
    };
    d >> 8
}

struct RwQueue {
    // [0] = readers, [1] = writers, sorted ascending by seq
    waiters: [Vec<(u32, Arc<Slot>)>; 2],
    init_cleared: bool,
    overlap_guard: bool,
    next_seq: u32,
    last_seq: u32,
    last_unlock_seq: u32,
    prepost_count: u32,
    prepost_lseq: u32,
    prepost_sseq: u32,
    used_at: Instant,
}

impl Default for RwQueue {
    fn default() -> Self {
        Self {
            waiters: [Vec::new(), Vec::new()],
            init_cleared: false,
            overlap_guard: false,
            next_seq: RWS_S,
            last_seq: RWS_S,
            last_unlock_seq: RWL_I,
            prepost_count: 0,
            prepost_lseq: 0,
            prepost_sseq: RWS_S,
            used_at: Instant::now(),
        }
    }
}

impl RwQueue {
    fn in_use(&self) -> bool {
        !self.waiters[0].is_empty() || !self.waiters[1].is_empty() || self.prepost_count > 0
    }

    fn touch(&mut self) {
        let now = Instant::now();
        if !self.in_use() && now.duration_since(self.used_at) >= Duration::from_secs(10) {
            self.clear();
            self.init_cleared = false;
        }
        self.used_at = now;
    }
    fn clear(&mut self) {
        self.next_seq = RWS_S;
        self.overlap_guard = false;
        self.prepost_count = 0;
        self.prepost_lseq = 0;
        self.prepost_sseq = RWS_S;
        self.last_unlock_seq = RWL_I;
        self.last_seq = RWS_S;
    }

    fn check_init(&mut self, lgen: u32) -> bool {
        if (lgen & RWL_I) == 0 {
            return false;
        }
        if !self.init_cleared && !self.in_use() {
            self.clear();
            self.init_cleared = true;
        }
        true
    }

    fn enqueue(&mut self, kind: usize, seq: u32, slot: Arc<Slot>) {
        let list = &mut self.waiters[kind];
        let pos = list
            .iter()
            .position(|(s, _)| rw_higher(*s, seq))
            .unwrap_or(list.len());
        list.insert(pos, (seq, slot));
    }

    fn wake_first(&mut self, kind: usize, bits: u32) {
        let (_, slot) = self.waiters[kind].remove(0);
        *slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(bits);
        slot.wake.notify_one();
    }

    fn count_to(&self, kind: usize, upto: u32) -> u32 {
        let list = &self.waiters[kind];
        if list.is_empty() || rw_higher(list[0].0, upto) {
            return 0;
        }
        let mut n = 0u32;
        for (s, _) in list {
            if rw_higher(*s, upto) {
                break;
            }
            n += 1;
            if rw_same(*s, upto) {
                break;
            }
        }
        n
    }

    fn grant(&mut self, rw_wc: u32, self_kind: Option<usize>, self_seq: u32) -> (u32, bool) {
        self.last_seq = rw_wc;
        self.last_unlock_seq = rw_wc & RW_COUNT;
        self.overlap_guard = false;

        let mut present = [false; 2];
        let mut low = [0u32; 2];
        for k in 0..2 {
            present[k] = !self.waiters[k].is_empty() || self_kind == Some(k);
            if !present[k] {
                continue;
            }
            low[k] = if !self.waiters[k].is_empty() {
                self.waiters[k][0].0
            } else {
                self_seq
            };
            if !self.waiters[k].is_empty() && self_kind == Some(k) && rw_lower(self_seq, low[k]) {
                low[k] = self_seq;
            }
        }
        if !present[0] && !present[1] {
            return (0, false);
        }

        let mut bits = 0u32;
        let mut self_granted = false;
        if present[0] && !(present[1] && rw_lower(low[1], low[0])) {
            let mut n = if present[1] {
                bits |= RWL_W | RWL_K;
                self_granted = self_kind == Some(0) && rw_lower(self_seq, low[1]);
                self.count_to(0, low[1])
            } else {
                self.overlap_guard = true;
                self_granted = self_kind == Some(0);
                self.waiters[0].len() as u32
            };
            if self_granted {
                n += 1;
            }
            bits = bits.wrapping_add(n << 8);
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
            while !self.waiters[0].is_empty()
                && (!present[1] || rw_lower(self.waiters[0][0].0, low[1]))
            {
                self.wake_first(0, bits);
            }
        } else {
            bits = RW_INC | RWL_K | RWL_E;
            if self_kind == Some(1) && low[1] == (self_seq & RW_COUNT) {
                if !self.waiters[1].is_empty() {
                    bits |= RWL_W;
                }
                self_granted = true;
            } else {
                if self.waiters[1].len() > 1 || self_kind == Some(1) {
                    bits |= RWL_W;
                }
                self.wake_first(1, bits);
            }
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
        }
        (bits, self_granted)
    }
}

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
    rwlocks: HashMap<u64, RwQueue>,
}

#[derive(Default)]
pub(super) struct State(Mutex<Tables>);

fn seq_ge(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

impl State {
    fn register(&self, address: u64, generation: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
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
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let queue = tables.mutexes.entry(address).or_default();
        let Some((generation, slot)) = queue.waiters.pop_front() else {
            queue.preposts = queue.preposts.saturating_add(1);
            return;
        };
        let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
        *slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(high | KBIT_EBIT);
        slot.wake.notify_one();
        if queue.waiters.is_empty() && queue.preposts == 0 {
            tables.mutexes.remove(&address);
        }
    }

    fn cancel(&self, address: u64, slot: &Arc<Slot>) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = tables.mutexes.get_mut(&address) {
            queue.waiters.retain(|(_, other)| !Arc::ptr_eq(slot, other));
            if queue.waiters.is_empty() && queue.preposts == 0 {
                tables.mutexes.remove(&address);
            }
        }
    }

    fn cv_register(&self, cv: u64, lgen: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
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

    fn rw_register(
        &self,
        address: u64,
        kind: usize,
        lgen: u32,
        rw_wc: u32,
    ) -> Result<u32, Arc<Slot>> {
        let seq = lgen & RW_COUNT;
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let q = tables.rwlocks.entry(address).or_default();
        q.touch();
        q.check_init(lgen);

        if kind == 0
            && q.overlap_guard
            && (rw_wc & RWS_SAVE) == 0
            && (lgen & RWL_W) == 0
            && (rw_lower(rw_wc, q.next_seq)
                || rw_same(rw_wc, q.next_seq)
                || rw_higher(q.last_seq, rw_wc)
                || rw_same(q.last_seq, rw_wc))
        {
            q.next_seq = q.next_seq.wrapping_add(RW_INC);
            let bits = RW_INC | (q.next_seq & 0xff) | RWL_M;
            return Ok(bits);
        }

        if q.prepost_count > 0 && (rw_lower(seq, q.prepost_lseq) || rw_same(seq, q.prepost_lseq)) {
            q.prepost_count -= 1;
            if q.prepost_count == 0 {
                let sseq = q.prepost_sseq;
                q.prepost_lseq = 0;
                q.prepost_sseq = RWS_S;
                q.init_cleared = false;
                let (bits, mine) = q.grant(sseq, Some(kind), seq);
                if mine {
                    return Ok(bits);
                }
            }
        }

        let slot = Arc::new(Slot::default());
        q.enqueue(kind, seq, Arc::clone(&slot));
        Err(slot)
    }

    fn rw_cancel(&self, address: u64, kind: usize, slot: &Arc<Slot>) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(q) = tables.rwlocks.get_mut(&address) {
            q.waiters[kind].retain(|(_, other)| !Arc::ptr_eq(slot, other));
        }
    }

    fn rw_unlock(&self, address: u64, lgen: u32, ugen: u32, rw_wc: u32) -> u32 {
        let seq = lgen & RW_COUNT;
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let q = tables.rwlocks.entry(address).or_default();
        q.touch();
        let init = q.check_init(lgen);
        let mut bits = 0u32;
        if q.last_unlock_seq == RWL_I || !rw_lower(ugen, q.last_unlock_seq) {
            let want = rw_diff(lgen, ugen);
            if want == 0 {
                // No lockers between ugen and lgen: nothing to prepost or wake.
                // Returning `lgen` here would leave K/E bits set and spin libpthread!
                return 0;
            }
            let mut have = q.count_to(0, seq);
            if have < want {
                have += q.count_to(1, seq);
            }
            if have == 0 || have < want {
                if (q.prepost_sseq & RWS_S) != 0
                    || rw_higher(rw_wc, q.prepost_sseq)
                    || rw_same(rw_wc, q.prepost_sseq)
                {
                    q.prepost_count = want - have;
                    q.prepost_lseq = seq;
                    q.prepost_sseq = rw_wc;
                    bits = lgen;
                }
            } else {
                if init {
                    q.init_cleared = false;
                }
                q.prepost_count = 0;
                q.prepost_lseq = 0;
                q.prepost_sseq = RWS_S;
                bits = q.grant(rw_wc, None, 0).0;
            }
        }
        bits
    }

    fn cv_signal(&self, cv: u64) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let queue = tables.conds.entry(cv).or_default();
        let Some((_, slot)) = queue.waiters.pop_front() else {
            queue.signal_preposts = queue.signal_preposts.saturating_add(1);
            return;
        };
        *slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(PTHRW_INC);
        slot.wake.notify_one();
        if queue.waiters.is_empty() && queue.signal_preposts == 0 && queue.broad_sgen.is_none() {
            tables.conds.remove(&cv);
        }
    }

    fn cv_broadcast(&self, cv: u64, sgen: u32) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        let queue = tables.conds.entry(cv).or_default();
        if queue.broad_sgen.is_none_or(|prev| seq_ge(sgen, prev)) {
            queue.broad_sgen = Some(sgen);
        }
        queue.signal_preposts = 0;
        let mut remaining = VecDeque::new();
        while let Some((lgen, slot)) = queue.waiters.pop_front() {
            if seq_ge(sgen, lgen) {
                *slot.result.lock().unwrap_or_else(|e| e.into_inner()) = Some(PTHRW_INC);
                slot.wake.notify_one();
            } else {
                remaining.push_back((lgen, slot));
            }
        }
        queue.waiters = remaining;
    }

    fn cv_clear_prepost(&self, cv: u64) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = tables.conds.get_mut(&cv) {
            queue.signal_preposts = 0;
            queue.broad_sgen = None;
            if queue.waiters.is_empty() {
                tables.conds.remove(&cv);
            }
        }
    }

    fn cv_cancel(&self, cv: u64, slot: &Arc<Slot>) {
        let mut tables = self.0.lock().unwrap_or_else(|e| e.into_inner());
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
    let mut result = slot.result.lock().unwrap_or_else(|e| e.into_inner());
    while result.is_none() && !stopping.load(Ordering::Acquire) {
        result = slot
            .wake
            .wait_timeout(result, Duration::from_millis(250))
            .unwrap_or_else(|e| e.into_inner())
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
    let mut result = slot.result.lock().unwrap_or_else(|e| e.into_inner());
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
        result = slot
            .wake
            .wait_timeout(result, wait_for)
            .unwrap_or_else(|e| e.into_inner())
            .0;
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
        306 | 307 => {
            // __psynch_rw_rdlock / __psynch_rw_wrlock(rwlock, lgenval, ugenval, rw_wc, flags)
            let [address, lgen, _ugen, rw_wc, ..] = frame.arguments;
            if address == 0 || address & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                let kind = if frame.number == 307 { 1 } else { 0 };
                match process
                    .psynch
                    .rw_register(address, kind, lgen as u32, rw_wc as u32)
                {
                    Ok(bits) => Ok(bits),
                    Err(slot) => {
                        let hooks = process.wait_leave.zip(process.wait_enter);
                        if let Some((leave, _)) = hooks {
                            unsafe { leave() };
                        }
                        let mut result = slot.result.lock().unwrap_or_else(|e| e.into_inner());
                        while result.is_none() && !process.stopping.load(Ordering::Acquire) {
                            let (guard, _) = slot
                                .wake
                                .wait_timeout(result, Duration::from_millis(20))
                                .unwrap_or_else(|e| e.into_inner());
                            result = guard;
                        }
                        let value = *result;
                        drop(result);
                        if value.is_none() {
                            process.psynch.rw_cancel(address, kind, &slot);
                        }
                        if let Some((_, enter)) = hooks {
                            unsafe { enter() };
                        }
                        value.ok_or(DARWIN_EINTR)
                    }
                }
            }
        }
        308 => {
            // __psynch_rw_unlock(rwlock, lgenval, ugenval, rw_wc, flags)
            let [address, lgen, ugen, rw_wc, ..] = frame.arguments;
            if address == 0 || address & 3 != 0 {
                Err(DARWIN_EINVAL)
            } else {
                Ok(process
                    .psynch
                    .rw_unlock(address, lgen as u32, ugen as u32, rw_wc as u32))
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
        std::thread::scope(|scope| {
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

    #[test]
    fn rwlock_grants_readers_then_writer_in_sequence_order() {
        let state = State::default();
        // Two readers arrive at seq 0x100 and 0x200, writer at 0x300.
        let r1 = state.rw_register(0x5000, 0, 0x100 | RWL_I, 0x100).err().unwrap();
        let r2 = state.rw_register(0x5000, 0, 0x200, 0x100).err().unwrap();
        let w1 = state.rw_register(0x5000, 1, 0x300, 0x100).err().unwrap();
        // Unlock covering up to 0x300 grants both readers first (below writer 0x300).
        let bits = state.rw_unlock(0x5000, 0x300, 0x0, 0x100);
        assert_ne!(bits & RWL_W, 0);
        assert_eq!(*r1.result.lock().unwrap(), Some(bits));
        assert_eq!(*r2.result.lock().unwrap(), Some(bits));
        assert_eq!(*w1.result.lock().unwrap(), None);
        // Next unlock grants the waiting writer exclusively.
        let wbits = state.rw_unlock(0x5000, 0x300, 0x200, 0x300);
        assert_ne!(wbits & RWL_E, 0);
        assert_eq!(*w1.result.lock().unwrap(), Some(wbits));
    }

    #[test]
    fn rwlock_concurrent_prepost_and_waiter_stress_has_no_deadlock() {
        use std::sync::atomic::AtomicU32;
        let state = State::default();
        let addr = 0x6000u64;

        // Exercise both prepost-before-register and register-before-unlock races
        // across multiple threads with strict sequence progression.
        let seq = AtomicU32::new(0);
        let completed = AtomicU32::new(0);

        let state_ref = &state;
        let completed_ref = &completed;
        std::thread::scope(|scope| {
            // Spawn 4 reader-writer pairs racing on register vs unlock.
            for round in 0u32..40 {
                let s1 = seq.fetch_add(RW_INC, Ordering::AcqRel).wrapping_add(RW_INC);
                let s2 = seq.fetch_add(RW_INC, Ordering::AcqRel).wrapping_add(RW_INC);
                let prev = s1.wrapping_sub(RW_INC);
                let lgen1 = if round == 0 { s1 | RWL_I } else { s1 };
                let is_writer = (round % 3) == 0;
                let kind1 = usize::from(is_writer);
                let kind2 = usize::from(!is_writer);

                let t1 = scope.spawn(move || {
                    match state_ref.rw_register(addr, kind1, lgen1, s1) {
                        Ok(bits) => assert_ne!(bits & RW_COUNT, 0),
                        Err(slot) => {
                            let mut guard = slot.result.lock().unwrap();
                            let deadline = Instant::now() + Duration::from_secs(2);
                            while guard.is_none() {
                                let rem = deadline.saturating_duration_since(Instant::now());
                                assert!(!rem.is_zero(), "rwlock waiter 1 timed out in round {round}");
                                guard = slot.wake.wait_timeout(guard, rem).unwrap().0;
                            }
                            assert_ne!(guard.unwrap() & RW_COUNT, 0);
                        }
                    }
                    completed_ref.fetch_add(1, Ordering::AcqRel);
                });

                let t2 = scope.spawn(move || {
                    match state_ref.rw_register(addr, kind2, s2, s1) {
                        Ok(bits) => assert_ne!(bits & RW_COUNT, 0),
                        Err(slot) => {
                            let mut guard = slot.result.lock().unwrap();
                            let deadline = Instant::now() + Duration::from_secs(2);
                            while guard.is_none() {
                                let rem = deadline.saturating_duration_since(Instant::now());
                                assert!(!rem.is_zero(), "rwlock waiter 2 timed out in round {round}");
                                guard = slot.wake.wait_timeout(guard, rem).unwrap().0;
                            }
                            assert_ne!(guard.unwrap() & RW_COUNT, 0);
                        }
                    }
                    completed_ref.fetch_add(1, Ordering::AcqRel);
                });

                // Previous holder unlocks [prev, s2] (racing with t1 & t2 registering),
                // granting t1 (lower seq s1). Once t1 acquires, t1 unlocks [s1, s2]
                // to grant t2.
                let _ = state.rw_unlock(addr, s2, prev, s1);
                t1.join().unwrap();
                let _ = state.rw_unlock(addr, s2, s1, s2);
                t2.join().unwrap();
            }
        });
        assert_eq!(completed.load(Ordering::Acquire), 80);
    }
}

//! Process-private firstfit mutex and condition-variable waits. Queue and
//! prepost behavior follows Apple libpthread kern/kern_synch.c
//! (42d026df5b07825070f60134b980a1ec2552dfee).

use super::{Process, TrapFrame, CARRY, DARWIN_ENOSYS};
use std::cell::RefCell;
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
const RWL_Y: u32 = 0x08;
const RWL_L: u32 = 0x10;
const RWL_U: u32 = 0x20;
const RWL_M: u32 = 0x40;
const RWL_I: u32 = 0x80;
const RWS_S: u32 = 0x01;
const RWS_SAVE: u32 = 0x04;
const DARWIN_EBUSY: u32 = 16;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
#[repr(usize)]
enum RwKind {
    Read = 0,
    Write = 1,
    LongRead = 2,
    YieldWrite = 3,
    Upgrade = 4,
}

impl RwKind {
    const COUNT: usize = 5;
}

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
    // [0] = readers, [1] = writers, [2] = long readers, [3] = yield writers, [4] = upgrade
    // Each list is sorted ascending by sequence number.
    waiters: [VecDeque<(u32, Arc<Slot>)>; RwKind::COUNT],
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
            waiters: std::array::from_fn(|_| VecDeque::new()),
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

enum WokenBatch {
    None,
    One(Arc<Slot>, u32),
    Many(Vec<(Arc<Slot>, u32)>),
}

impl WokenBatch {
    #[inline]
    fn push(&mut self, slot: Arc<Slot>, bits: u32) {
        match std::mem::replace(self, Self::None) {
            Self::None => *self = Self::One(slot, bits),
            Self::One(s0, b0) => *self = Self::Many(vec![(s0, b0), (slot, bits)]),
            Self::Many(mut v) => {
                v.push((slot, bits));
                *self = Self::Many(v);
            }
        }
    }

    #[inline]
    fn wake_all(self) {
        match self {
            Self::None => {}
            Self::One(slot, bits) => wake_slot(&slot, bits),
            Self::Many(list) => {
                for (slot, bits) in list {
                    wake_slot(&slot, bits);
                }
            }
        }
    }
}

#[inline]
fn wake_slot(slot: &Slot, value: u32) {
    {
        let mut guard = slot.result.lock().unwrap_or_else(|e| e.into_inner());
        *guard = Some(value);
    }
    slot.wake.notify_one();
}

impl RwQueue {
    fn in_use(&self) -> bool {
        self.waiters.iter().any(|list| !list.is_empty()) || self.prepost_count > 0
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
        // Fast path: arriving sequence numbers are almost always monotonically
        // increasing, so check the tail first in O(1).
        if list.back().is_none_or(|(last, _)| !rw_higher(*last, seq)) {
            list.push_back((seq, slot));
            return;
        }
        let pos = list
            .iter()
            .position(|(s, _)| rw_higher(*s, seq))
            .unwrap_or(list.len());
        list.insert(pos, (seq, slot));
    }

    fn pop_first_to_wake(&mut self, kind: usize, bits: u32, woken: &mut WokenBatch) {
        if let Some((_, slot)) = self.waiters[kind].pop_front() {
            woken.push(slot, bits);
        }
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

    fn grant(
        &mut self,
        rw_wc: u32,
        self_kind: Option<usize>,
        self_seq: u32,
        woken: &mut WokenBatch,
    ) -> (u32, bool) {
        self.last_seq = rw_wc;
        self.last_unlock_seq = rw_wc & RW_COUNT;
        self.overlap_guard = false;

        let mut present = [false; RwKind::COUNT];
        let mut low = [0u32; RwKind::COUNT];
        for k in 0..RwKind::COUNT {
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
        if present.iter().all(|&p| !p) {
            return (0, false);
        }

        let r = RwKind::Read as usize;
        let w = RwKind::Write as usize;
        let lr = RwKind::LongRead as usize;
        let yw = RwKind::YieldWrite as usize;
        let up = RwKind::Upgrade as usize;

        // 1. Upgrade waiter always gets top priority (already holds read access).
        if present[up] {
            let mut bits = RW_INC | RWL_K | RWL_E;
            if present[w] {
                bits |= RWL_W;
            }
            if present[yw] {
                bits |= RWL_Y;
            }
            let self_granted = if self_kind == Some(up) && self.waiters[up].is_empty() {
                true
            } else {
                self.pop_first_to_wake(up, bits, woken);
                false
            };
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
            return (bits, self_granted);
        }

        let mut bits = 0u32;
        let mut self_granted = false;

        // 2. Normal readers win unless a writer or long-reader arrived earlier.
        if present[r]
            && !(present[w] && rw_lower(low[w], low[r]))
            && !(present[lr] && rw_lower(low[lr], low[r]))
        {
            let barrier = match (present[w], present[lr]) {
                (true, true) => Some(if rw_lower(low[w], low[lr]) {
                    low[w]
                } else {
                    low[lr]
                }),
                (true, false) => Some(low[w]),
                (false, true) => Some(low[lr]),
                (false, false) => None,
            };
            let mut n = if let Some(limit) = barrier {
                bits |= RWL_K;
                if present[w] {
                    bits |= RWL_W;
                }
                if present[yw] {
                    bits |= RWL_Y;
                }
                self_granted = self_kind == Some(r) && rw_lower(self_seq, limit);
                self.count_to(r, limit)
            } else {
                if present[yw] {
                    bits |= RWL_K | RWL_Y;
                } else {
                    self.overlap_guard = true;
                }
                self_granted = self_kind == Some(r);
                self.waiters[r].len() as u32
            };
            if self_granted {
                n += 1;
            }
            bits = bits.wrapping_add(n << 8);
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
            while !self.waiters[r].is_empty()
                && barrier.is_none_or(|limit| rw_lower(self.waiters[r][0].0, limit))
            {
                self.pop_first_to_wake(r, bits, woken);
            }
        } else if present[lr] && !(present[w] && rw_lower(low[w], low[lr])) {
            // 3. Long readers: grant batch before the next writer with RWL_L set.
            bits |= RWL_K | RWL_L;
            if present[w] {
                bits |= RWL_W;
            }
            if present[yw] {
                bits |= RWL_Y;
            }
            let mut n = if present[w] {
                self_granted = self_kind == Some(lr) && rw_lower(self_seq, low[w]);
                self.count_to(lr, low[w])
            } else {
                self_granted = self_kind == Some(lr);
                self.waiters[lr].len() as u32
            };
            if self_granted {
                n += 1;
            }
            bits = bits.wrapping_add(n << 8);
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
            while !self.waiters[lr].is_empty()
                && (!present[w] || rw_lower(self.waiters[lr][0].0, low[w]))
            {
                self.pop_first_to_wake(lr, bits, woken);
            }
        } else if present[w] {
            // 4. Normal writer: grant one exclusive writer.
            bits = RW_INC | RWL_K | RWL_E;
            if present[yw] {
                bits |= RWL_Y;
            }
            if self_kind == Some(w) && low[w] == (self_seq & RW_COUNT) {
                if !self.waiters[w].is_empty() {
                    bits |= RWL_W;
                }
                self_granted = true;
            } else {
                if self.waiters[w].len() > 1 || self_kind == Some(w) {
                    bits |= RWL_W;
                }
                self.pop_first_to_wake(w, bits, woken);
            }
            self.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
        } else if present[yw] {
            // 5. Yielding writer: only granted once no normal readers/long-readers/writers remain.
            bits = RW_INC | RWL_K | RWL_E;
            if self_kind == Some(yw) && low[yw] == (self_seq & RW_COUNT) {
                if !self.waiters[yw].is_empty() {
                    bits |= RWL_W | RWL_Y;
                }
                self_granted = true;
            } else {
                if self.waiters[yw].len() > 1 || self_kind == Some(yw) {
                    bits |= RWL_W | RWL_Y;
                }
                self.pop_first_to_wake(yw, bits, woken);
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

thread_local! {
    static TLS_PSYNCH_SLOT: RefCell<Option<Arc<Slot>>> = const { RefCell::new(None) };
}

/// Reuse the calling thread's cached `Arc<Slot>` when unreferenced elsewhere,
/// eliminating per-wait heap allocations while remaining safe if a caller holds
/// multiple slots concurrently.
#[inline]
fn acquire_slot() -> Arc<Slot> {
    TLS_PSYNCH_SLOT.with(|cell| {
        let mut cached = cell.borrow_mut();
        if let Some(slot) = cached.as_mut() {
            if let Some(inner) = Arc::get_mut(slot) {
                *inner.result.get_mut().unwrap_or_else(|e| e.into_inner()) = None;
                return Arc::clone(slot);
            }
        }
        let fresh = Arc::new(Slot::default());
        *cached = Some(Arc::clone(&fresh));
        fresh
    })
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

const PSYNCH_SHARDS: usize = 16;

pub(super) struct State([Mutex<Tables>; PSYNCH_SHARDS]);

impl Default for State {
    fn default() -> Self {
        Self(std::array::from_fn(|_| Mutex::new(Tables::default())))
    }
}

#[inline]
fn shard_index(address: u64) -> usize {
    ((address.wrapping_mul(0x9e37_79b9_7f4a_7c15) >> 52) as usize) & (PSYNCH_SHARDS - 1)
}

fn seq_ge(a: u32, b: u32) -> bool {
    (a.wrapping_sub(b) as i32) >= 0
}

impl State {
    #[inline]
    fn shard(&self, address: u64) -> &Mutex<Tables> {
        &self.0[shard_index(address)]
    }

    fn register(&self, address: u64, generation: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
        let queue = tables.mutexes.entry(address).or_default();
        if queue.preposts > 0 {
            queue.preposts -= 1;
            let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
            if queue.preposts == 0 && queue.waiters.is_empty() {
                tables.mutexes.remove(&address);
            }
            return Ok(high | KBIT_EBIT);
        }
        let slot = acquire_slot();
        queue.waiters.push_back((generation, Arc::clone(&slot)));
        Err(slot)
    }

    fn post(&self, address: u64) {
        let woken = {
            let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
            let queue = tables.mutexes.entry(address).or_default();
            let Some((generation, slot)) = queue.waiters.pop_front() else {
                queue.preposts = queue.preposts.saturating_add(1);
                return;
            };
            let high = queue.waiters.back().map_or(generation, |(seq, _)| *seq);
            if queue.waiters.is_empty() && queue.preposts == 0 {
                tables.mutexes.remove(&address);
            }
            (slot, high | KBIT_EBIT)
        };
        wake_slot(&woken.0, woken.1);
    }

    fn cancel(&self, address: u64, slot: &Arc<Slot>) {
        let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = tables.mutexes.get_mut(&address) {
            queue.waiters.retain(|(_, other)| !Arc::ptr_eq(slot, other));
            if queue.waiters.is_empty() && queue.preposts == 0 {
                tables.mutexes.remove(&address);
            }
        }
    }

    fn cv_register(&self, cv: u64, lgen: u32) -> Result<u32, Arc<Slot>> {
        let mut tables = self.shard(cv).lock().unwrap_or_else(|e| e.into_inner());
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
        let slot = acquire_slot();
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
        let mut woken = WokenBatch::None;
        let result = {
            let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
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

            let mut immediate = None;
            if q.prepost_count > 0
                && (rw_lower(seq, q.prepost_lseq) || rw_same(seq, q.prepost_lseq))
            {
                q.prepost_count -= 1;
                if q.prepost_count == 0 {
                    let sseq = q.prepost_sseq;
                    q.prepost_lseq = 0;
                    q.prepost_sseq = RWS_S;
                    q.init_cleared = false;
                    let (bits, mine) = q.grant(sseq, Some(kind), seq, &mut woken);
                    if mine {
                        immediate = Some(bits);
                    }
                }
            }

            if let Some(bits) = immediate {
                Ok(bits)
            } else {
                let slot = acquire_slot();
                q.enqueue(kind, seq, Arc::clone(&slot));
                Err(slot)
            }
        };
        woken.wake_all();
        result
    }

    fn rw_cancel(&self, address: u64, kind: usize, slot: &Arc<Slot>) {
        let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(q) = tables.rwlocks.get_mut(&address) {
            q.waiters[kind].retain(|(_, other)| !Arc::ptr_eq(slot, other));
        }
    }

    fn rw_unlock(&self, address: u64, lgen: u32, ugen: u32, rw_wc: u32) -> u32 {
        let seq = lgen & RW_COUNT;
        let mut woken = WokenBatch::None;
        let bits = {
            let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
            if tables.rwlocks.len() > 64 {
                let now = Instant::now();
                tables.rwlocks.retain(|&k, v| {
                    k == address
                        || v.in_use()
                        || now.duration_since(v.used_at) < Duration::from_secs(30)
                });
            }
            let q = tables.rwlocks.entry(address).or_default();
            q.touch();
            let init = q.check_init(lgen);
            let mut bits = 0u32;
            if q.last_unlock_seq == RWL_I || !rw_lower(ugen, q.last_unlock_seq) {
                let has_upgrade = !q.waiters[RwKind::Upgrade as usize].is_empty();
                let want = rw_diff(lgen, ugen);
                if want == 0 && !has_upgrade {
                    // No lockers between ugen and lgen: nothing to prepost or wake.
                    // Returning `lgen` here would leave K/E bits set and spin libpthread!
                    return 0;
                }
                let mut have = 0u32;
                for k in 0..RwKind::COUNT {
                    if k == RwKind::Upgrade as usize {
                        have += q.waiters[k].len() as u32;
                    } else {
                        have += q.count_to(k, seq);
                    }
                    if have >= want && want > 0 {
                        break;
                    }
                }
                if !has_upgrade && (have == 0 || have < want) {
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
                    bits = q.grant(rw_wc, None, 0, &mut woken).0;
                }
            }
            bits
        };
        woken.wake_all();
        bits
    }

    fn rw_downgrade(&self, address: u64, lgen: u32, _ugen: u32, rw_wc: u32) -> u32 {
        let mut woken = WokenBatch::None;
        let bits = {
            let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
            let q = tables.rwlocks.entry(address).or_default();
            q.touch();
            q.check_init(lgen);
            q.overlap_guard = false;
            q.last_seq = rw_wc;
            q.last_unlock_seq = rw_wc & RW_COUNT;

            let r = RwKind::Read as usize;
            let w = RwKind::Write as usize;
            let yw = RwKind::YieldWrite as usize;
            let has_writer = !q.waiters[w].is_empty();
            let has_yield_writer = !q.waiters[yw].is_empty();
            let mut bits = 0u32;

            if !q.waiters[r].is_empty()
                && (!has_writer || rw_lower(q.waiters[r][0].0, q.waiters[w][0].0))
            {
                let n = if has_writer {
                    bits |= RWL_K | RWL_W;
                    q.count_to(r, q.waiters[w][0].0)
                } else {
                    bits |= RWL_K;
                    if has_yield_writer {
                        bits |= RWL_Y;
                    }
                    q.waiters[r].len() as u32
                };
                bits = bits.wrapping_add(n << 8);
                q.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
                while !q.waiters[r].is_empty()
                    && (!has_writer || rw_lower(q.waiters[r][0].0, q.waiters[w][0].0))
                {
                    q.pop_first_to_wake(r, bits, &mut woken);
                }
                bits
            } else {
                if has_writer {
                    bits |= RWL_K | RWL_W;
                }
                if has_yield_writer {
                    bits |= RWL_K | RWL_Y;
                }
                bits
            }
        };
        woken.wake_all();
        bits
    }

    fn rw_upgrade_register(
        &self,
        address: u64,
        lgen: u32,
        ugen: u32,
        rw_wc: u32,
    ) -> Result<Result<u32, Arc<Slot>>, u32> {
        let seq = lgen & RW_COUNT;
        let mut tables = self.shard(address).lock().unwrap_or_else(|e| e.into_inner());
        let q = tables.rwlocks.entry(address).or_default();
        q.touch();
        q.check_init(lgen);

        let up = RwKind::Upgrade as usize;
        if !q.waiters[up].is_empty() {
            return Err(DARWIN_EBUSY);
        }

        // If no other readers hold the lock (diff <= 1) or a matching prepost exists,
        // upgrade immediately to exclusive write ownership.
        let holders = rw_diff(lgen, ugen);
        let prepost_ready =
            q.prepost_count > 0 && (rw_lower(seq, q.prepost_lseq) || rw_same(seq, q.prepost_lseq));
        if holders <= 1 || prepost_ready {
            if prepost_ready {
                q.prepost_count -= 1;
                if q.prepost_count == 0 {
                    q.prepost_lseq = 0;
                    q.prepost_sseq = RWS_S;
                    q.init_cleared = false;
                }
            }
            q.overlap_guard = false;
            q.last_seq = rw_wc;
            q.last_unlock_seq = rw_wc & RW_COUNT;
            let mut bits = RW_INC | RWL_K | RWL_E;
            if !q.waiters[RwKind::Write as usize].is_empty() {
                bits |= RWL_W;
            }
            if !q.waiters[RwKind::YieldWrite as usize].is_empty() {
                bits |= RWL_Y;
            }
            q.next_seq = (rw_wc & RW_COUNT).wrapping_add(bits);
            return Ok(Ok(bits));
        }

        let slot = acquire_slot();
        q.enqueue(up, seq, Arc::clone(&slot));
        let _ = RWL_U; // Upgrade waiter registered; woken with top priority on unlock.
        Ok(Err(slot))
    }

    fn cv_signal(&self, cv: u64) {
        let woken = {
            let mut tables = self.shard(cv).lock().unwrap_or_else(|e| e.into_inner());
            let queue = tables.conds.entry(cv).or_default();
            let Some((_, slot)) = queue.waiters.pop_front() else {
                queue.signal_preposts = queue.signal_preposts.saturating_add(1);
                return;
            };
            if queue.waiters.is_empty() && queue.signal_preposts == 0 && queue.broad_sgen.is_none()
            {
                tables.conds.remove(&cv);
            }
            slot
        };
        wake_slot(&woken, PTHRW_INC);
    }

    fn cv_broadcast(&self, cv: u64, sgen: u32) {
        let mut woken = WokenBatch::None;
        {
            let mut tables = self.shard(cv).lock().unwrap_or_else(|e| e.into_inner());
            let queue = tables.conds.entry(cv).or_default();
            if queue.broad_sgen.is_none_or(|prev| seq_ge(sgen, prev)) {
                queue.broad_sgen = Some(sgen);
            }
            queue.signal_preposts = 0;
            let n = queue.waiters.len();
            for _ in 0..n {
                if let Some((lgen, slot)) = queue.waiters.pop_front() {
                    if seq_ge(sgen, lgen) {
                        woken.push(slot, PTHRW_INC);
                    } else {
                        queue.waiters.push_back((lgen, slot));
                    }
                }
            }
        }
        woken.wake_all();
    }

    fn cv_clear_prepost(&self, cv: u64) {
        let mut tables = self.shard(cv).lock().unwrap_or_else(|e| e.into_inner());
        if let Some(queue) = tables.conds.get_mut(&cv) {
            queue.signal_preposts = 0;
            queue.broad_sgen = None;
            if queue.waiters.is_empty() {
                tables.conds.remove(&cv);
            }
        }
    }

    fn cv_cancel(&self, cv: u64, slot: &Arc<Slot>) {
        let mut tables = self.shard(cv).lock().unwrap_or_else(|e| e.into_inner());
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
    let deadline = timeout.and_then(|dur| Instant::now().checked_add(dur));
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
                end.saturating_duration_since(now)
                    .min(Duration::from_millis(250))
            }
            None => Duration::from_millis(250),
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

fn rw_wait_slot(process: &Process, address: u64, kind: usize, slot: Arc<Slot>) -> Result<u32, u64> {
    let hooks = process.wait_leave.zip(process.wait_enter);
    if let Some((leave, _)) = hooks {
        unsafe { leave() };
    }
    let mut result = slot.result.lock().unwrap_or_else(|e| e.into_inner());
    while result.is_none() && !process.stopping.load(Ordering::Acquire) {
        let (guard, _) = slot
            .wake
            .wait_timeout(result, Duration::from_millis(250))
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

/// `SYS_psynch_rw_longrdlock` (297): acquire a long-held shared read lock.
pub(super) fn rw_longrdlock(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    let [address, lgen, _ugen, rw_wc, ..] = frame.arguments;
    if address == 0 || address & 3 != 0 {
        return Err(DARWIN_EINVAL as u32);
    }
    let kind = RwKind::LongRead as usize;
    match process
        .psynch
        .rw_register(address, kind, lgen as u32, rw_wc as u32)
    {
        Ok(bits) => Ok(u64::from(bits)),
        Err(slot) => rw_wait_slot(process, address, kind, slot)
            .map(u64::from)
            .map_err(|e| e as u32),
    }
}

/// `SYS_psynch_rw_yieldwrlock` (298): acquire a yielding exclusive write lock.
pub(super) fn rw_yieldwrlock(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    let [address, lgen, _ugen, rw_wc, ..] = frame.arguments;
    if address == 0 || address & 3 != 0 {
        return Err(DARWIN_EINVAL as u32);
    }
    let kind = RwKind::YieldWrite as usize;
    match process
        .psynch
        .rw_register(address, kind, lgen as u32, rw_wc as u32)
    {
        Ok(bits) => Ok(u64::from(bits)),
        Err(slot) => rw_wait_slot(process, address, kind, slot)
            .map(u64::from)
            .map_err(|e| e as u32),
    }
}

/// `SYS_psynch_rw_downgrade` (299): downgrade an exclusive write lock to shared read,
/// waking any waiting readers queued ahead of the next writer.
pub(super) fn rw_downgrade(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    let [address, lgen, ugen, rw_wc, ..] = frame.arguments;
    if address == 0 || address & 3 != 0 {
        return Err(DARWIN_EINVAL as u32);
    }
    Ok(u64::from(process.psynch.rw_downgrade(
        address,
        lgen as u32,
        ugen as u32,
        rw_wc as u32,
    )))
}

/// `SYS_psynch_rw_upgrade` (300): upgrade a held shared read lock to exclusive write.
pub(super) fn rw_upgrade(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    let [address, lgen, ugen, rw_wc, ..] = frame.arguments;
    if address == 0 || address & 3 != 0 {
        return Err(DARWIN_EINVAL as u32);
    }
    let kind = RwKind::Upgrade as usize;
    match process
        .psynch
        .rw_upgrade_register(address, lgen as u32, ugen as u32, rw_wc as u32)?
    {
        Ok(bits) => Ok(u64::from(bits)),
        Err(slot) => rw_wait_slot(process, address, kind, slot)
            .map(u64::from)
            .map_err(|e| e as u32),
    }
}

/// `SYS_psynch_rw_unlock2` (309): unlock an rwlock with extended long-read/upgrade/yield handling.
pub(super) fn rw_unlock2(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    let [address, lgen, ugen, rw_wc, ..] = frame.arguments;
    if address == 0 || address & 3 != 0 {
        return Err(DARWIN_EINVAL as u32);
    }
    Ok(u64::from(process.psynch.rw_unlock(
        address,
        lgen as u32,
        ugen as u32,
        rw_wc as u32,
    )))
}

pub(super) fn dispatch(process: &Process, frame: &mut TrapFrame) {
    let result = match frame.number {
        297 => rw_longrdlock(process, frame)
            .map(|v| v as u32)
            .map_err(u64::from),
        298 => rw_yieldwrlock(process, frame)
            .map(|v| v as u32)
            .map_err(u64::from),
        299 => rw_downgrade(process, frame)
            .map(|v| v as u32)
            .map_err(u64::from),
        300 => rw_upgrade(process, frame)
            .map(|v| v as u32)
            .map_err(u64::from),
        309 => rw_unlock2(process, frame)
            .map(|v| v as u32)
            .map_err(u64::from),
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
                    Err(slot) => rw_wait_slot(process, address, kind, slot),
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
        let r1 = state
            .rw_register(0x5000, 0, 0x100 | RWL_I, 0x100)
            .err()
            .unwrap();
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
                                assert!(
                                    !rem.is_zero(),
                                    "rwlock waiter 1 timed out in round {round}"
                                );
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
                                assert!(
                                    !rem.is_zero(),
                                    "rwlock waiter 2 timed out in round {round}"
                                );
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

    #[test]
    fn rw_longrdlock_yieldwrlock_and_unlock2_preserve_priority_and_bits() {
        let process = Process::new(1, 0, 2);
        let addr = 0x7000u64;

        // Register a yielding writer first (seq 0x100), then a long reader (seq 0x200),
        // then a normal reader (seq 0x300).
        let yw = process
            .psynch
            .rw_register(addr, RwKind::YieldWrite as usize, 0x100 | RWL_I, 0x100)
            .err()
            .unwrap();
        let lr = process
            .psynch
            .rw_register(addr, RwKind::LongRead as usize, 0x200, 0x100)
            .err()
            .unwrap();
        let r = process
            .psynch
            .rw_register(addr, RwKind::Read as usize, 0x300, 0x100)
            .err()
            .unwrap();

        // rw_unlock2 wakes the long-reader (lower seq than normal reader) while
        // keeping the yielding writer queued with RWL_Y set.
        let unlock_frame = TrapFrame {
            number: 309,
            arguments: [addr, 0x300, 0x0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        let lr_bits = rw_unlock2(&process, &unlock_frame).unwrap() as u32;
        assert_ne!(lr_bits & RWL_L, 0);
        assert_ne!(lr_bits & RWL_Y, 0);
        assert_eq!(*lr.result.lock().unwrap(), Some(lr_bits));
        assert_eq!(*r.result.lock().unwrap(), None);
        assert_eq!(*yw.result.lock().unwrap(), None);

        // Next unlock wakes the normal reader before the yielding writer.
        let unlock_frame2 = TrapFrame {
            number: 309,
            arguments: [addr, 0x300, 0x100, 0x200, 0, 0, 0, 0],
            ..Default::default()
        };
        let r_bits = rw_unlock2(&process, &unlock_frame2).unwrap() as u32;
        assert_ne!(r_bits & RWL_Y, 0);
        assert_eq!(*r.result.lock().unwrap(), Some(r_bits));
        assert_eq!(*yw.result.lock().unwrap(), None);

        // Final unlock grants the yielding writer exclusively.
        let unlock_frame3 = TrapFrame {
            number: 309,
            arguments: [addr, 0x300, 0x200, 0x300, 0, 0, 0, 0],
            ..Default::default()
        };
        let yw_bits = rw_unlock2(&process, &unlock_frame3).unwrap() as u32;
        assert_ne!(yw_bits & RWL_E, 0);
        assert_eq!(*yw.result.lock().unwrap(), Some(yw_bits));
    }

    #[test]
    fn rw_downgrade_wakes_readers_before_writer() {
        let process = Process::new(1, 0, 2);
        let addr = 0x8000u64;

        let r1 = process
            .psynch
            .rw_register(addr, RwKind::Read as usize, 0x100 | RWL_I, 0x100)
            .err()
            .unwrap();
        let w1 = process
            .psynch
            .rw_register(addr, RwKind::Write as usize, 0x200, 0x100)
            .err()
            .unwrap();

        let downgrade_frame = TrapFrame {
            number: 299,
            arguments: [addr, 0x200, 0x0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        let bits = rw_downgrade(&process, &downgrade_frame).unwrap() as u32;
        assert_ne!(bits & RWL_K, 0);
        assert_ne!(bits & RWL_W, 0);
        assert_eq!(*r1.result.lock().unwrap(), Some(bits));
        assert_eq!(*w1.result.lock().unwrap(), None);
    }

    #[test]
    fn rw_upgrade_grants_immediately_or_waits_with_top_priority_and_rejects_second_upgrader() {
        let process = Process::new(1, 0, 2);
        let addr = 0x9000u64;

        // Sole reader (diff == 1) upgrades immediately to exclusive write.
        let immediate_frame = TrapFrame {
            number: 300,
            arguments: [addr, u64::from(0x100 | RWL_I), 0x0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        let imm_bits = rw_upgrade(&process, &immediate_frame).unwrap() as u32;
        assert_ne!(imm_bits & RWL_E, 0);
        assert_ne!(imm_bits & RWL_K, 0);

        // Two readers active (diff == 2): first upgrader blocks, second gets EBUSY,
        // and unlock2 wakes the upgrader ahead of a queued writer.
        let addr2 = 0x9100u64;
        let w1 = process
            .psynch
            .rw_register(addr2, RwKind::Write as usize, 0x300 | RWL_I, 0x100)
            .err()
            .unwrap();
        let up_slot = process
            .psynch
            .rw_upgrade_register(addr2, 0x300, 0x100, 0x100)
            .unwrap()
            .err()
            .unwrap();
        // Concurrent second upgrade attempt fails with EBUSY (16).
        let second_frame = TrapFrame {
            number: 300,
            arguments: [addr2, 0x300, 0x100, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(rw_upgrade(&process, &second_frame), Err(DARWIN_EBUSY));

        // Unlocking wakes the upgrader first, keeping w1 pending with RWL_W set.
        let unlock_frame = TrapFrame {
            number: 309,
            arguments: [addr2, 0x300, 0x200, 0x200, 0, 0, 0, 0],
            ..Default::default()
        };
        let up_bits = rw_unlock2(&process, &unlock_frame).unwrap() as u32;
        assert_ne!(up_bits & RWL_E, 0);
        assert_ne!(up_bits & RWL_W, 0);
        assert_eq!(*up_slot.result.lock().unwrap(), Some(up_bits));
        assert_eq!(*w1.result.lock().unwrap(), None);
    }

    #[test]
    fn rw_longrdlock_and_yieldwrlock_end_to_end_via_prepost_and_invalid_addr() {
        let process = Process::new(1, 0, 2);
        let bad = TrapFrame {
            number: 297,
            arguments: [0, 0x100, 0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        assert_eq!(rw_longrdlock(&process, &bad), Err(DARWIN_EINVAL as u32));
        assert_eq!(rw_yieldwrlock(&process, &bad), Err(DARWIN_EINVAL as u32));
        assert_eq!(rw_downgrade(&process, &bad), Err(DARWIN_EINVAL as u32));
        assert_eq!(rw_upgrade(&process, &bad), Err(DARWIN_EINVAL as u32));
        assert_eq!(rw_unlock2(&process, &bad), Err(DARWIN_EINVAL as u32));

        // Prepost via unlock2, then longrdlock consumes it immediately without blocking.
        let addr = 0x9200u64;
        let prepost = TrapFrame {
            number: 309,
            arguments: [addr, u64::from(0x100 | RWL_I), 0x0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        let _ = rw_unlock2(&process, &prepost).unwrap();
        let long_rd = TrapFrame {
            number: 297,
            arguments: [addr, 0x100, 0x0, 0x100, 0, 0, 0, 0],
            ..Default::default()
        };
        let bits = rw_longrdlock(&process, &long_rd).unwrap() as u32;
        assert_ne!(bits & RWL_L, 0);

        // Prepost again, then yieldwrlock consumes it immediately.
        let prepost2 = TrapFrame {
            number: 309,
            arguments: [addr, 0x200, 0x100, 0x200, 0, 0, 0, 0],
            ..Default::default()
        };
        let _ = rw_unlock2(&process, &prepost2).unwrap();
        let yield_wr = TrapFrame {
            number: 298,
            arguments: [addr, 0x200, 0x100, 0x200, 0, 0, 0, 0],
            ..Default::default()
        };
        let ybits = rw_yieldwrlock(&process, &yield_wr).unwrap() as u32;
        assert_ne!(ybits & RWL_E, 0);
    }
}

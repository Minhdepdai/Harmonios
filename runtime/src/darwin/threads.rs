//! Guest thread state follows the host thread without replacing host TLS.
use super::abi::{IdentityPort, KernReturn};
use super::{Process, TrapFrame};
use std::cell::Cell;
use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Condvar, Mutex, RwLock};
use std::time::Duration;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DynamicThreadState {
    pub x: [u64; 29],
    pub fp: u64,
    pub lr: u64,
    pub sp: u64,
    pub pc: u64,
    pub cpsr: u32,
    pub flags: u32,
}

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, Eq, PartialEq)]
pub struct DynamicThreadStart {
    pub id: u64,
    pub port: u32,
    pub slot: u32,
    pub state: DynamicThreadState,
}

pub const BSD_THREAD_SLOT: u32 = 0x8000_0000;

#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub(crate) struct ThreadExceptionEntry {
    pub mask: u32,
    pub port: u32,
    pub behavior: u32,
    pub flavor: u32,
}

#[derive(Clone, Debug)]
pub(crate) struct ThreadPolicyState {
    pub policy: u32,
    pub base: Vec<u32>,
    pub limit: Vec<u32>,
}

impl Default for ThreadPolicyState {
    fn default() -> Self {
        Self {
            policy: 1, // POLICY_TIMESHARE
            base: Vec::new(),
            limit: Vec::new(),
        }
    }
}

#[derive(Clone, Debug)]
pub(crate) struct ThreadExtendedState {
    pub neon_state64: [u8; 528],
    pub debug_state64: [u8; 520],
    pub debug_state64_len: usize,
    pub exception_state64: [u8; 16],
    pub exception_state64_v2: [u8; 24],
    pub exception_state64_v2_len: usize,
    pub special_ports: HashMap<u32, u32>,
    pub voucher_port: u32,
    pub exception_ports: Vec<ThreadExceptionEntry>,
    pub policy: ThreadPolicyState,
}

impl Default for ThreadExtendedState {
    fn default() -> Self {
        Self {
            neon_state64: [0u8; 528],
            debug_state64: [0u8; 520],
            debug_state64_len: 0,
            exception_state64: [0u8; 16],
            exception_state64_v2: [0u8; 24],
            exception_state64_v2_len: 0,
            special_ports: HashMap::new(),
            voucher_port: 0,
            exception_ports: Vec::new(),
            policy: ThreadPolicyState::default(),
        }
    }
}

const INITIAL_THREAD_SLOTS: usize = 64;
const MAX_THREAD_SLOTS: usize = 1024;

struct ThreadSlot {
    port: AtomicU32,
    record: Mutex<DynamicThreadStart>,
}

impl ThreadSlot {
    fn new() -> Self {
        Self {
            port: AtomicU32::new(0),
            record: Mutex::new(DynamicThreadStart::default()),
        }
    }
}

pub(crate) struct Objects {
    slots: RwLock<Vec<Arc<ThreadSlot>>>,
    main_state: Mutex<DynamicThreadState>,
    extended: Mutex<HashMap<u32, ThreadExtendedState>>,
    dynamic_wait: (Mutex<u64>, Condvar),
    queued_count: AtomicI32,
}

impl Default for Objects {
    fn default() -> Self {
        let mut initial = Vec::with_capacity(INITIAL_THREAD_SLOTS);
        for _ in 0..INITIAL_THREAD_SLOTS {
            initial.push(Arc::new(ThreadSlot::new()));
        }
        Self {
            slots: RwLock::new(initial),
            main_state: Mutex::new(DynamicThreadState::default()),
            extended: Mutex::new(HashMap::new()),
            dynamic_wait: (Mutex::new(0), Condvar::new()),
            queued_count: AtomicI32::new(0),
        }
    }
}

impl Objects {
    const TERMINATED: u32 = 0x8000_0000;
    const QUEUED: u32 = 0x4000_0000;
    const RUNNING: u32 = 0x2000_0000;
    const INITIALIZING: u32 = 0x1000_0000;
    const ATTACHED: u32 = 0x0800_0000;
    const SELF_REF: u32 = 0x0400_0000;
    const FLAGS: u32 = Self::TERMINATED
        | Self::QUEUED
        | Self::RUNNING
        | Self::INITIALIZING
        | Self::ATTACHED
        | Self::SELF_REF;
    const EXECUTING: u32 = Self::QUEUED | Self::RUNNING | Self::ATTACHED;

    fn name(value: u32) -> u32 {
        value & !Self::FLAGS
    }

    fn slot_at(&self, index: usize) -> Option<Arc<ThreadSlot>> {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        slots.get(index).cloned()
    }

    pub(crate) fn create(&self, process: &Process) -> Option<u32> {
        let port = process.ports.construct_send()?;
        {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            for slot in slots.iter() {
                if slot
                    .port
                    .compare_exchange(0, port, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return Some(port);
                }
            }
        }
        {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            for slot in slots.iter() {
                if slot
                    .port
                    .compare_exchange(0, port, Ordering::AcqRel, Ordering::Acquire)
                    .is_ok()
                {
                    return Some(port);
                }
            }
            if slots.len() < MAX_THREAD_SLOTS {
                let slot = Arc::new(ThreadSlot::new());
                slot.port.store(port, Ordering::Release);
                slots.push(slot);
                return Some(port);
            }
        }
        process.ports.deallocate(port);
        None
    }

    pub(crate) fn create_running(
        &self,
        process: &Process,
        state: DynamicThreadState,
    ) -> Option<u32> {
        self.create_running_kind(process, state, false)
    }

    fn init_running_slot(
        process: &Process,
        slot: &ThreadSlot,
        index: usize,
        port: u32,
        mut state: DynamicThreadState,
        bsd: bool,
    ) -> u32 {
        let id = process.thread_id + index as u64 + 1;
        let slot_id = if bsd {
            state.x[1] = u64::from(port); // _pthread_start kport
            index as u32 | BSD_THREAD_SLOT
        } else {
            index as u32
        };
        let record = DynamicThreadStart {
            id,
            port,
            slot: slot_id,
            state,
        };
        *slot.record.lock().unwrap_or_else(|e| e.into_inner()) = record;
        port
    }

    fn create_running_kind(
        &self,
        process: &Process,
        state: DynamicThreadState,
        bsd: bool,
    ) -> Option<u32> {
        let port = process.ports.construct_send()?;
        if !process.ports.acquire_send(port) {
            process.ports.deallocate(port);
            return None;
        }
        {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            for (index, slot) in slots.iter().enumerate() {
                let current = slot.port.load(Ordering::Acquire);
                let reclaim = current == 0
                    || (current & Self::TERMINATED != 0
                        && !process.ports.has_send(Self::name(current)));
                if reclaim
                    && slot
                        .port
                        .compare_exchange(
                            current,
                            port | Self::INITIALIZING | Self::SELF_REF,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                {
                    let slot_clone = Arc::clone(slot);
                    drop(slots);
                    return Some(Self::init_running_slot(
                        process,
                        &slot_clone,
                        index,
                        port,
                        state,
                        bsd,
                    ));
                }
            }
        }
        {
            let mut slots = self.slots.write().unwrap_or_else(|e| e.into_inner());
            for (index, slot) in slots.iter().enumerate() {
                let current = slot.port.load(Ordering::Acquire);
                let reclaim = current == 0
                    || (current & Self::TERMINATED != 0
                        && !process.ports.has_send(Self::name(current)));
                if reclaim
                    && slot
                        .port
                        .compare_exchange(
                            current,
                            port | Self::INITIALIZING | Self::SELF_REF,
                            Ordering::AcqRel,
                            Ordering::Acquire,
                        )
                        .is_ok()
                {
                    let slot_clone = Arc::clone(slot);
                    drop(slots);
                    return Some(Self::init_running_slot(
                        process,
                        &slot_clone,
                        index,
                        port,
                        state,
                        bsd,
                    ));
                }
            }
            if slots.len() < MAX_THREAD_SLOTS {
                let index = slots.len();
                let slot = Arc::new(ThreadSlot::new());
                slot.port
                    .store(port | Self::INITIALIZING | Self::SELF_REF, Ordering::Release);
                slots.push(Arc::clone(&slot));
                drop(slots);
                return Some(Self::init_running_slot(
                    process, &slot, index, port, state, bsd,
                ));
            }
        }
        static LOGGED_SLOTS_FULL: std::sync::atomic::AtomicBool =
            std::sync::atomic::AtomicBool::new(false);
        if !LOGGED_SLOTS_FULL.swap(true, Ordering::Relaxed) {
            scheduler::log_diag_once(&format!(
                "[THREADS] thread slot pool exhausted (max={MAX_THREAD_SLOTS}) pid={}",
                process.pid
            ));
        }
        process.ports.deallocate(port); // self ref
        process.ports.deallocate(port); // caller ref
        None
    }

    pub(crate) fn state_for_port(&self, port: u32) -> Option<DynamicThreadState> {
        if port == 0 {
            return None;
        }
        if port == IdentityPort::Thread.raw() {
            return Some(*self.main_state.lock().unwrap_or_else(|e| e.into_inner()));
        }
        let found = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots.iter().find_map(|slot| {
                let current = slot.port.load(Ordering::Acquire);
                (Self::name(current) == port && current & Self::INITIALIZING == 0)
                    .then(|| Arc::clone(slot))
            })
        };
        found.map(|slot| slot.record.lock().unwrap_or_else(|e| e.into_inner()).state)
    }

    pub(crate) fn set_state_for_port(&self, port: u32, state: DynamicThreadState) -> bool {
        if port == 0 {
            return false;
        }
        if port == IdentityPort::Thread.raw() {
            *self.main_state.lock().unwrap_or_else(|e| e.into_inner()) = state;
            return true;
        }
        let found = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots.iter().find_map(|slot| {
                let current = slot.port.load(Ordering::Acquire);
                (Self::name(current) == port && current & Self::TERMINATED == 0)
                    .then(|| Arc::clone(slot))
            })
        };
        if let Some(slot) = found {
            slot.record.lock().unwrap_or_else(|e| e.into_inner()).state = state;
            return true;
        }
        false
    }

    pub(crate) fn thread_id_for_port(&self, port: u32) -> Option<u64> {
        if port == 0 {
            return None;
        }
        let found = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots.iter().find_map(|slot| {
                let current = slot.port.load(Ordering::Acquire);
                (Self::name(current) == port && current & Self::INITIALIZING == 0)
                    .then(|| Arc::clone(slot))
            })
        };
        found.and_then(|slot| {
            let id = slot.record.lock().unwrap_or_else(|e| e.into_inner()).id;
            (id != 0).then_some(id)
        })
    }

    pub(crate) fn update_state_for_port(&self, port: u32, state: DynamicThreadState) {
        if port == 0 || port == IdentityPort::Thread.raw() {
            *self.main_state.lock().unwrap_or_else(|e| e.into_inner()) = state;
            return;
        }
        let found = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots.iter().find_map(|slot| {
                let current = slot.port.load(Ordering::Acquire);
                (Self::name(current) == port && current & Self::INITIALIZING == 0)
                    .then(|| Arc::clone(slot))
            })
        };
        if let Some(slot) = found {
            slot.record.lock().unwrap_or_else(|e| e.into_inner()).state = state;
        }
    }

    pub(crate) fn live_thread_ids(&self, main_thread_id: u64) -> Vec<u64> {
        let mut ids = Vec::with_capacity(16);
        ids.push(main_thread_id);
        let live_slots: Vec<Arc<ThreadSlot>> = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots
                .iter()
                .filter_map(|slot| {
                    let v = slot.port.load(Ordering::Acquire);
                    (Self::name(v) != 0 && v & (Self::TERMINATED | Self::INITIALIZING) == 0)
                        .then(|| Arc::clone(slot))
                })
                .collect()
        };
        for slot in live_slots {
            let id = slot.record.lock().unwrap_or_else(|e| e.into_inner()).id;
            if id != 0 && !ids.contains(&id) {
                ids.push(id);
            }
        }
        ids
    }

    pub(crate) fn live_count(&self) -> usize {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        slots
            .iter()
            .filter(|slot| {
                let v = slot.port.load(Ordering::Acquire);
                Self::name(v) != 0 && v & Self::TERMINATED == 0
            })
            .count()
    }

    pub(crate) fn with_extended<R>(
        &self,
        port: u32,
        f: impl FnOnce(&ThreadExtendedState) -> R,
    ) -> R {
        let map = self.extended.lock().unwrap_or_else(|e| e.into_inner());
        if let Some(state) = map.get(&port) {
            f(state)
        } else {
            let default_state = ThreadExtendedState::default();
            f(&default_state)
        }
    }

    pub(crate) fn with_extended_mut<R>(
        &self,
        port: u32,
        f: impl FnOnce(&mut ThreadExtendedState) -> R,
    ) -> R {
        let mut map = self.extended.lock().unwrap_or_else(|e| e.into_inner());
        let entry = map.entry(port).or_default();
        f(entry)
    }

    fn clear_extended(&self, port: u32) {
        if port != 0 && port != IdentityPort::Thread.raw() {
            self.extended
                .lock()
                .unwrap_or_else(|e| e.into_inner())
                .remove(&port);
        }
    }

    pub(crate) fn set_exception_ports(
        &self,
        thread_port: u32,
        mask: u32,
        handler_port: u32,
        behavior: u32,
        flavor: u32,
    ) {
        self.with_extended_mut(thread_port, |ext| {
            for entry in &mut ext.exception_ports {
                entry.mask &= !mask;
            }
            ext.exception_ports.retain(|e| e.mask != 0);
            if handler_port != 0 && mask != 0 {
                if let Some(existing) = ext.exception_ports.iter_mut().find(|e| {
                    e.port == handler_port && e.behavior == behavior && e.flavor == flavor
                }) {
                    existing.mask |= mask;
                } else if ext.exception_ports.len() < 32 {
                    ext.exception_ports.push(ThreadExceptionEntry {
                        mask,
                        port: handler_port,
                        behavior,
                        flavor,
                    });
                }
            }
        });
    }

    pub(crate) fn get_exception_ports(&self, thread_port: u32, mask: u32) -> Vec<ThreadExceptionEntry> {
        self.with_extended(thread_port, |ext| {
            ext.exception_ports
                .iter()
                .filter_map(|e| {
                    let matched = e.mask & mask;
                    (matched != 0).then_some(ThreadExceptionEntry {
                        mask: matched,
                        port: e.port,
                        behavior: e.behavior,
                        flavor: e.flavor,
                    })
                })
                .take(32)
                .collect()
        })
    }

    pub(crate) fn swap_exception_ports(
        &self,
        thread_port: u32,
        mask: u32,
        handler_port: u32,
        behavior: u32,
        flavor: u32,
    ) -> Vec<ThreadExceptionEntry> {
        self.with_extended_mut(thread_port, |ext| {
            let old: Vec<ThreadExceptionEntry> = ext
                .exception_ports
                .iter()
                .filter_map(|e| {
                    let matched = e.mask & mask;
                    (matched != 0).then_some(ThreadExceptionEntry {
                        mask: matched,
                        port: e.port,
                        behavior: e.behavior,
                        flavor: e.flavor,
                    })
                })
                .take(32)
                .collect();
            for entry in &mut ext.exception_ports {
                entry.mask &= !mask;
            }
            ext.exception_ports.retain(|e| e.mask != 0);
            if handler_port != 0 && mask != 0 {
                if let Some(existing) = ext.exception_ports.iter_mut().find(|e| {
                    e.port == handler_port && e.behavior == behavior && e.flavor == flavor
                }) {
                    existing.mask |= mask;
                } else if ext.exception_ports.len() < 32 {
                    ext.exception_ports.push(ThreadExceptionEntry {
                        mask,
                        port: handler_port,
                        behavior,
                        flavor,
                    });
                }
            }
            old
        })
    }

    fn dec_queued(&self) {
        self.queued_count.fetch_sub(1, Ordering::AcqRel);
    }

    pub(crate) fn publish(&self, port: u32) -> bool {
        let published = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots.iter().any(|slot| {
                slot.port
                    .compare_exchange(
                        port | Self::INITIALIZING | Self::SELF_REF,
                        port | Self::QUEUED | Self::SELF_REF,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
            })
        };
        if published {
            self.queued_count.fetch_add(1, Ordering::AcqRel);
            let (lock, cv) = &self.dynamic_wait;
            let mut gen = lock.lock().unwrap_or_else(|e| e.into_inner());
            *gen = gen.wrapping_add(1);
            cv.notify_one();
        }
        published
    }

    pub(crate) fn wait_dynamic(&self, timeout_ms: u32) {
        if self.queued_count.load(Ordering::Acquire) > 0 {
            return;
        }
        let (lock, cv) = &self.dynamic_wait;
        let guard = lock.lock().unwrap_or_else(|e| e.into_inner());
        if self.queued_count.load(Ordering::Acquire) > 0 {
            return;
        }
        let _ = cv.wait_timeout(guard, Duration::from_millis(u64::from(timeout_ms)));
    }

    pub(crate) fn contains(&self, port: u32) -> bool {
        if port == 0 {
            return false;
        }
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        slots
            .iter()
            .any(|slot| Self::name(slot.port.load(Ordering::Acquire)) == port)
    }

    pub(crate) fn is_live(&self, port: u32) -> bool {
        if port == 0 {
            return false;
        }
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        slots.iter().any(|slot| {
            let value = slot.port.load(Ordering::Acquire);
            Self::name(value) == port && value & Self::TERMINATED == 0
        })
    }

    pub(crate) fn abandon(&self, process: &Process, port: u32) {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        for slot in slots.iter() {
            let value = slot.port.load(Ordering::Acquire);
            if Self::name(value) != port
                || value & Self::TERMINATED != 0
                || value & Self::EXECUTING != 0
            {
                continue;
            }
            if slot
                .port
                .compare_exchange(value, 0, Ordering::AcqRel, Ordering::Acquire)
                .is_ok()
            {
                drop(slots);
                if value & Self::QUEUED != 0 {
                    self.dec_queued();
                }
                self.clear_extended(port);
                if value & Self::SELF_REF != 0 {
                    process.ports.deallocate(port);
                }
                process.ports.deallocate(port);
                return;
            }
        }
    }

    #[cfg(test)]
    pub(crate) fn count(&self) -> usize {
        let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
        slots
            .iter()
            .filter(|slot| slot.port.load(Ordering::Acquire) != 0)
            .count()
    }

    pub(crate) fn terminate(&self, process: &Process, port: u32) -> u32 {
        let matched = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            slots
                .iter()
                .find(|slot| Self::name(slot.port.load(Ordering::Acquire)) == port)
                .cloned()
        };
        let Some(slot) = matched else {
            return KernReturn::InvalidName.code();
        };
        let value = slot.port.load(Ordering::Acquire);
        if Self::name(value) != port {
            return KernReturn::InvalidName.code();
        }
        if value & Self::TERMINATED != 0 {
            return KernReturn::Terminated.code();
        }
        if value & Self::EXECUTING != 0 {
            return KernReturn::NotSupported.code(); // Running cancellation needs a real runner stop path.
        }
        if slot
            .port
            .compare_exchange(
                value,
                port | Self::TERMINATED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_ok()
        {
            let result = process.ports.deallocate(port);
            if result != KernReturn::Success.code() {
                let _ = slot.port.compare_exchange(
                    port | Self::TERMINATED,
                    value,
                    Ordering::Release,
                    Ordering::Relaxed,
                );
                return result;
            }
            if value & Self::QUEUED != 0 {
                self.dec_queued();
            }
            if !process.ports.has_send(port) {
                let _ = slot.port.compare_exchange(
                    port | Self::TERMINATED,
                    0,
                    Ordering::AcqRel,
                    Ordering::Acquire,
                );
            }
            self.clear_extended(port);
            return KernReturn::Success.code();
        }
        KernReturn::InvalidName.code()
    }

    fn pop(&self, index: usize, out: *mut DynamicThreadStart) -> bool {
        if self.queued_count.load(Ordering::Acquire) <= 0 || out.is_null() {
            return false;
        }
        let Some(slot) = self.slot_at(index) else {
            return false;
        };
        let port = Self::name(slot.port.load(Ordering::Acquire));
        if port == 0 {
            return false;
        }
        if slot
            .port
            .compare_exchange(
                port | Self::QUEUED | Self::SELF_REF,
                port | Self::RUNNING | Self::SELF_REF,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return false;
        }
        self.dec_queued();
        let snapshot = *slot.record.lock().unwrap_or_else(|e| e.into_inner());
        unsafe { out.write(snapshot) };
        true
    }

    fn pop_any(
        &self,
        max_slots: usize,
        out_slot: *mut u32,
        out: *mut DynamicThreadStart,
    ) -> bool {
        if self.queued_count.load(Ordering::Acquire) <= 0
            || out_slot.is_null()
            || out.is_null()
        {
            return false;
        }
        let matched = {
            let slots = self.slots.read().unwrap_or_else(|e| e.into_inner());
            let limit = if max_slots == 0 {
                slots.len()
            } else {
                slots.len().min(max_slots)
            };
            let mut picked = None;
            for (index, slot) in slots[..limit].iter().enumerate() {
                let value = slot.port.load(Ordering::Acquire);
                if value & Self::QUEUED == 0 {
                    continue;
                }
                let port = Self::name(value);
                if port == 0 {
                    continue;
                }
                if slot
                    .port
                    .compare_exchange(
                        port | Self::QUEUED | Self::SELF_REF,
                        port | Self::RUNNING | Self::SELF_REF,
                        Ordering::AcqRel,
                        Ordering::Acquire,
                    )
                    .is_ok()
                {
                    picked = Some((index, Arc::clone(slot)));
                    break;
                }
            }
            picked
        };
        let Some((index, slot)) = matched else {
            return false;
        };
        self.dec_queued();
        let snapshot = *slot.record.lock().unwrap_or_else(|e| e.into_inner());
        unsafe {
            out_slot.write(index as u32);
            out.write(snapshot);
        }
        true
    }

    fn attach(&self, process: &Process, index: usize, tsd: u64) -> u32 {
        let Some(slot) = self.slot_at(index) else {
            return 0;
        };
        if CURRENT.get().owner != 0 {
            return 0;
        }
        let value = slot.port.load(Ordering::Acquire);
        let port = Self::name(value);
        if value != port | Self::RUNNING | Self::SELF_REF {
            return 0;
        }
        let record_id = slot.record.lock().unwrap_or_else(|e| e.into_inner()).id;
        CURRENT.set(Current {
            owner: process as *const Process as usize,
            id: record_id,
            port,
            tsd,
            reply: 0,
            mask: 0,
            slot_index: index as u32,
        });
        slot.port
            .store(port | Self::ATTACHED | Self::SELF_REF, Ordering::Release);
        port
    }

    fn finish(&self, process: &Process, index: usize) {
        let Some(slot) = self.slot_at(index) else {
            return;
        };
        let value = slot.port.load(Ordering::Acquire);
        let port = Self::name(value);
        if port == 0 || value & (Self::RUNNING | Self::ATTACHED) == 0 {
            return;
        }
        if slot
            .port
            .compare_exchange(
                value,
                port | Self::TERMINATED,
                Ordering::AcqRel,
                Ordering::Acquire,
            )
            .is_err()
        {
            return;
        }
        if let Some(current) = get(process) {
            if current.port == port {
                CURRENT.set(Current::default());
            }
        }
        self.clear_extended(port);
        if value & Self::SELF_REF != 0 {
            process.ports.deallocate(port);
        }
        if !process.ports.has_send(port) {
            let _ = slot.port.compare_exchange(
                port | Self::TERMINATED,
                0,
                Ordering::AcqRel,
                Ordering::Acquire,
            );
        }
    }
}

pub(super) fn bsd_create(process: &Process, frame: &TrapFrame) -> Result<u64, u32> {
    const PTHREAD_START_TSD_BASE_SET: u64 = 0x1000_0000;
    let a = frame.arguments;
    let pc = process.thread_start.load(Ordering::Acquire);
    if pc == 0 {
        return Err(78); // No bsdthread_register thread_start routine.
    }
    let mut state = DynamicThreadState {
        sp: a[2],
        pc,
        ..DynamicThreadState::default()
    };
    state.x[0] = a[3]; // pthread self / TSD base
    state.x[2] = a[0]; // user function
    state.x[3] = a[1]; // user function argument
    state.x[4] = a[2]; // user stack (unused by _pthread_start)
    state.x[5] = a[4] | PTHREAD_START_TSD_BASE_SET;
    let Some(validate) = process.validate_dynamic_thread else {
        return Err(78);
    };
    let error = unsafe { validate(process.host_context, state.pc, state.sp, state.flags) };
    if error != 0 {
        return Err(error);
    }
    let Some(port) = process
        .thread_objects
        .create_running_kind(process, state, true)
    else {
        return Err(35); // EAGAIN: no object, runner slot or send right.
    };
    let offset = process
        .tsd_offset
        .load(Ordering::Acquire)
        .checked_add(u64::from(
            process.mach_thread_self_offset.load(Ordering::Acquire),
        ))
        .ok_or(22u32)?;
    let Some(write) = process.copy_out else {
        process.thread_objects.abandon(process, port);
        return Err(14);
    };
    if offset > u64::from(process.pthread_size.load(Ordering::Acquire)).saturating_sub(4)
        || unsafe {
            write(
                process.host_context,
                a[3].checked_add(offset).ok_or(22u32)?,
                port.to_le_bytes().as_ptr(),
                4,
            )
        } != 0
    {
        process.thread_objects.abandon(process, port);
        return Err(14);
    }
    if !process.thread_objects.publish(port) {
        process.thread_objects.abandon(process, port);
        return Err(35);
    }
    if let (Some(leave), Some(enter)) = (process.wait_leave, process.wait_enter) {
        unsafe { leave() };
        std::thread::yield_now();
        unsafe { enter() };
    }
    Ok(u64::from(port))
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_pop_dynamic_thread(
    process: *const Process,
    slot: u32,
    out: *mut DynamicThreadStart,
) -> bool {
    let Some(process) = process.as_ref() else {
        return false;
    };
    process.thread_objects.pop(slot as usize, out)
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_pop_any_dynamic_thread(
    process: *const Process,
    max_slots: u32,
    out_slot: *mut u32,
    out: *mut DynamicThreadStart,
) -> bool {
    let Some(process) = process.as_ref() else {
        return false;
    };
    process
        .thread_objects
        .pop_any(max_slots as usize, out_slot, out)
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_wait_dynamic_thread(
    process: *const Process,
    timeout_ms: u32,
) {
    if let Some(process) = process.as_ref() {
        process.thread_objects.wait_dynamic(timeout_ms);
    }
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_attach_dynamic_thread(
    process: *const Process,
    slot: u32,
    tsd: u64,
) -> u32 {
    let Some(process) = process.as_ref() else {
        return 0;
    };
    process.thread_objects.attach(process, slot as usize, tsd)
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_finish_dynamic_thread(process: *const Process, slot: u32) {
    let Some(process) = process.as_ref() else {
        return;
    };
    process.thread_objects.finish(process, slot as usize);
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_save_current_thread_state(
    process: *const Process,
    state: *const DynamicThreadState,
) {
    let (Some(process), Some(state)) = (process.as_ref(), state.as_ref()) else {
        return;
    };
    match get(process) {
        None => {
            *process
                .thread_objects
                .main_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = *state;
        }
        Some(cur) if cur.port == 0 || cur.port == IdentityPort::Thread.raw() => {
            *process
                .thread_objects
                .main_state
                .lock()
                .unwrap_or_else(|e| e.into_inner()) = *state;
        }
        Some(cur) if cur.slot_index != NO_DYNAMIC_SLOT => {
            if let Some(slot) = process.thread_objects.slot_at(cur.slot_index as usize) {
                let current = slot.port.load(Ordering::Acquire);
                if Objects::name(current) == cur.port && current & Objects::INITIALIZING == 0 {
                    slot.record.lock().unwrap_or_else(|e| e.into_inner()).state = *state;
                }
            }
        }
        // Attached workqueue worker thread (not a dynamic thread slot): O(1) no-op
        // instead of acquiring slots RwLock and scanning all 64..1024 dynamic slots.
        Some(_) => {}
    }
}

#[no_mangle]
pub unsafe extern "C" fn hm_process_finish_bsdthread(
    process: *const Process,
    slot: u32,
    stack_addr: u64,
    free_size: u64,
    kport: u32,
    sem: u32,
) {
    let Some(process) = process.as_ref() else {
        return;
    };
    if sem != 0 {
        process.semaphores.signal(sem);
        process.xpc.notify();
    }
    if kport != 0 {
        process.ports.deallocate(kport);
    }
    process.thread_objects.finish(process, slot as usize);
    if stack_addr != 0 && free_size != 0 {
        if let Some(deallocate) = process.vm_deallocate {
            let _ = deallocate(process.host_context, stack_addr, free_size);
        }
    }
}

const NO_DYNAMIC_SLOT: u32 = u32::MAX;

#[derive(Clone, Copy)]
struct Current {
    owner: usize,
    id: u64,
    port: u32,
    tsd: u64,
    reply: u32,
    mask: u32,
    slot_index: u32,
}

impl Default for Current {
    fn default() -> Self {
        Self {
            owner: 0,
            id: 0,
            port: 0,
            tsd: 0,
            reply: 0,
            mask: 0,
            slot_index: NO_DYNAMIC_SLOT,
        }
    }
}

thread_local! {
    static CURRENT: Cell<Current> = const {
        Cell::new(Current {
            owner: 0,
            id: 0,
            port: 0,
            tsd: 0,
            reply: 0,
            mask: 0,
            slot_index: NO_DYNAMIC_SLOT,
        })
    };
}

fn get(process: &Process) -> Option<Current> {
    let current = CURRENT.get();
    (current.owner == process as *const Process as usize).then_some(current)
}

pub(super) fn tsd(process: &Process) -> u64 {
    get(process).map_or_else(
        || process.tsd_base.load(Ordering::Acquire),
        |state| state.tsd,
    )
}

pub(super) fn set_tsd(process: &Process, tsd: u64) {
    if let Some(mut state) = get(process) {
        state.tsd = tsd;
        CURRENT.set(state);
    } else {
        process.tsd_base.store(tsd, Ordering::Release);
    }
}

pub(super) fn id(process: &Process) -> u64 {
    get(process).map_or(process.thread_id, |state| state.id)
}

pub(super) fn port(process: &Process) -> Option<u32> {
    get(process).map(|state| state.port)
}

pub(super) fn mask(process: &Process) -> Option<u32> {
    get(process).map(|state| state.mask)
}
pub(super) fn set_mask(process: &Process, mask: u32) {
    if let Some(mut state) = get(process) {
        state.mask = mask;
        CURRENT.set(state);
    }
}

pub(super) fn swap_reply(process: &Process, reply: u32) -> u32 {
    if let Some(mut state) = get(process) {
        let old = state.reply;
        state.reply = reply;
        CURRENT.set(state);
        old
    } else {
        process.special_reply_port.swap(reply, Ordering::AcqRel)
    }
}

/// # Safety
/// The process must outlive this thread's attachment. Call only outside guest
/// execution; one attachment per host thread, detached before process teardown.
#[no_mangle]
pub unsafe extern "C" fn hm_process_attach_thread(
    process: *const Process,
    id: u64,
    tsd: u64,
) -> u32 {
    let Some(process) = process.as_ref() else {
        return 0;
    };
    if CURRENT.get().owner != 0 || id == 0 {
        return 0;
    }
    let Ok(port) = process.ports.construct(0x10) else {
        return 0;
    };
    CURRENT.set(Current {
        owner: process as *const Process as usize,
        id,
        port,
        tsd,
        reply: 0,
        mask: 0,
        slot_index: NO_DYNAMIC_SLOT,
    });
    port
}

/// HarmonyOS / Linux big.LITTLE CPU topology, affinity, and Darwin QoS scheduler.
///
/// Centralizes CPU tier detection (Efficiency/LITTLE vs Performance/Big+Prime on
/// Kirin 9000S and other heterogeneous SoCs), `libqos.so` (`OH_QoS_SetThreadQoS`),
/// and thread-local state caching so repeated upcalls at the same QoS tier cost
/// zero syscalls, while safely falling back if `sched_setaffinity` is restricted.
pub(crate) mod scheduler {
    use std::cell::Cell;
    #[cfg(target_os = "linux")]
    use std::sync::atomic::{AtomicBool, Ordering};
    #[cfg(target_os = "linux")]
    use std::sync::OnceLock;

    #[derive(Clone, Copy, Debug, Eq, PartialEq)]
    #[repr(u8)]
    pub(crate) enum AffinityTier {
        Little = 0,
        All = 1,
        Perf = 2,
    }

    /// Maps Darwin `pthread_priority_t` QoS class (`1..=6`, or `0` for event manager)
    /// and session interactivity to `(oh_qos_level, AffinityTier)`.
    ///
    /// HarmonyOS NDK `QoS_Level`:
    /// - `0`: `QOS_BACKGROUND`
    /// - `1`: `QOS_UTILITY`
    /// - `2`: `QOS_DEFAULT`
    /// - `3`: `QOS_USER_INITIATED`
    /// - `5`: `QOS_USER_INTERACTIVE`
    #[inline]
    pub(crate) fn map_darwin_qos(
        darwin_qos: u32,
        interactive: bool,
        compositor_boost: bool,
    ) -> (i32, AffinityTier) {
        if compositor_boost {
            return match darwin_qos {
                1 | 2 => (1, AffinityTier::All),
                3 => (3, AffinityTier::Perf),
                _ => (5, AffinityTier::Perf),
            };
        }
        if interactive {
            match darwin_qos {
                6 => (5, AffinityTier::Perf),   // USER_INTERACTIVE -> off LITTLE
                5 => (3, AffinityTier::Perf),   // USER_INITIATED -> off LITTLE
                4 | 0 => (2, AffinityTier::All), // DEFAULT / LEGACY / event mgr
                3 => (1, AffinityTier::All),    // UTILITY
                1 | 2 => (0, AffinityTier::Little), // MAINTENANCE / BACKGROUND -> LITTLE
                _ => (2, AffinityTier::All),
            }
        } else {
            match darwin_qos {
                6 => (3, AffinityTier::All),
                5 => (2, AffinityTier::All),
                _ => (0, AffinityTier::Little),
            }
        }
    }

    thread_local! {
        static LAST_OH_QOS: Cell<i32> = const { Cell::new(-1) };
        static LAST_AFFINITY: Cell<u8> = const { Cell::new(u8::MAX) };
    }

    #[cfg(target_os = "linux")]
    struct CpuTopology {
        valid: bool,
        little: libc::cpu_set_t,
        perf: libc::cpu_set_t,
        all: libc::cpu_set_t,
    }

    #[cfg(target_os = "linux")]
    static TOPOLOGY: OnceLock<CpuTopology> = OnceLock::new();
    #[cfg(target_os = "linux")]
    static AFFINITY_RESTRICTED: AtomicBool = AtomicBool::new(false);

    pub(crate) fn log_diag_once(msg: &str) {
        #[cfg(all(target_os = "linux", not(test)))]
        {
            extern "C" {
                fn hm_hw_log_str(msg: *const std::ffi::c_char);
            }
            if let Ok(cs) = std::ffi::CString::new(msg) {
                unsafe {
                    hm_hw_log_str(cs.as_ptr());
                }
            }
        }
        #[cfg(not(all(target_os = "linux", not(test))))]
        {
            eprintln!("{msg}");
        }
    }

    #[cfg(target_os = "linux")]
    fn read_sysfs_positive(path: &str) -> Option<u64> {
        let text = std::fs::read_to_string(path).ok()?;
        let val = text.trim().parse::<u64>().ok()?;
        (val > 0).then_some(val)
    }

    #[cfg(target_os = "linux")]
    fn empty_cpuset() -> libc::cpu_set_t {
        unsafe {
            let mut set: libc::cpu_set_t = std::mem::zeroed();
            libc::CPU_ZERO(&mut set);
            set
        }
    }

    #[cfg(target_os = "linux")]
    fn topology() -> &'static CpuTopology {
        TOPOLOGY.get_or_init(|| {
            let ncpus = unsafe { libc::sysconf(libc::_SC_NPROCESSORS_ONLN) };
            let mut topo = CpuTopology {
                valid: false,
                little: empty_cpuset(),
                perf: empty_cpuset(),
                all: empty_cpuset(),
            };
            if ncpus <= 0 {
                log_diag_once(&format!(
                    "[QOS] sysconf(_SC_NPROCESSORS_ONLN) returned {ncpus}; CPU affinity disabled"
                ));
                return topo;
            }
            let limit = (ncpus as usize).min(libc::CPU_SETSIZE as usize);
            for cpu in 0..limit {
                unsafe { libc::CPU_SET(cpu, &mut topo.all) };
            }

            let mut probe = |suffix: &str| -> bool {
                let mut caps = vec![0u64; limit];
                let mut min_val = u64::MAX;
                let mut max_val = 0u64;
                let mut readable = 0usize;
                for (cpu, slot) in caps.iter_mut().enumerate() {
                    let path = format!("/sys/devices/system/cpu/cpu{cpu}/{suffix}");
                    if let Some(val) = read_sysfs_positive(&path) {
                        *slot = val;
                        min_val = min_val.min(val);
                        max_val = max_val.max(val);
                        readable += 1;
                    }
                }
                if readable > 0 && min_val < max_val {
                    topo.little = empty_cpuset();
                    topo.perf = empty_cpuset();
                    for (cpu, &val) in caps.iter().enumerate() {
                        if val == 0 {
                            continue;
                        }
                        if val == min_val {
                            unsafe { libc::CPU_SET(cpu, &mut topo.little) };
                        } else {
                            unsafe { libc::CPU_SET(cpu, &mut topo.perf) };
                        }
                    }
                    topo.valid = true;
                    return true;
                }
                false
            };

            if !probe("cpu_capacity") && !probe("cpufreq/cpuinfo_max_freq") && limit >= 8 {
                // Default big.LITTLE fallback (e.g. Kirin 9000S: CPUs 0..4 efficiency, 4..N perf/prime).
                log_diag_once(&format!(
                    "[QOS] cpu_capacity/cpuinfo_max_freq sysfs unavailable; using default 4+{} big.LITTLE topology",
                    limit - 4
                ));
                topo.little = empty_cpuset();
                topo.perf = empty_cpuset();
                for cpu in 0..4 {
                    unsafe { libc::CPU_SET(cpu, &mut topo.little) };
                }
                for cpu in 4..limit {
                    unsafe { libc::CPU_SET(cpu, &mut topo.perf) };
                }
                topo.valid = true;
            } else if !topo.valid {
                log_diag_once(&format!(
                    "[QOS] homogeneous or unreadable CPU topology (ncpus={limit}); affinity pinning inactive"
                ));
            }
            topo
        })
    }

    #[cfg(target_os = "linux")]
    fn set_ohos_qos(level: i32) {
        type SetQosFn = unsafe extern "C" fn(i32) -> i32;
        static QOS_FN: OnceLock<Option<SetQosFn>> = OnceLock::new();
        let func = *QOS_FN.get_or_init(|| unsafe {
            let lib = libc::dlopen(
                b"libqos.so\0".as_ptr().cast(),
                libc::RTLD_NOW | libc::RTLD_LOCAL,
            );
            if lib.is_null() {
                log_diag_once("[QOS] libqos.so unavailable; falling back to POSIX nice/affinity");
                return None;
            }
            let sym = libc::dlsym(lib, b"OH_QoS_SetThreadQoS\0".as_ptr().cast());
            if sym.is_null() {
                log_diag_once("[QOS] OH_QoS_SetThreadQoS symbol missing in libqos.so; falling back to POSIX nice/affinity");
                None
            } else {
                Some(std::mem::transmute::<*mut libc::c_void, SetQosFn>(sym))
            }
        });
        if let Some(f) = func {
            let rc = unsafe { f(level) };
            if rc != 0 {
                static LOGGED_QOS_ERR: AtomicBool = AtomicBool::new(false);
                if !LOGGED_QOS_ERR.swap(true, Ordering::Relaxed) {
                    let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    log_diag_once(&format!(
                        "[QOS] OH_QoS_SetThreadQoS({level}) failed rc={rc} errno={err}; continuing without OHOS QoS"
                    ));
                }
            }
        }
    }

    #[cfg(target_os = "linux")]
    fn apply_affinity(tier: AffinityTier) {
        if AFFINITY_RESTRICTED.load(Ordering::Relaxed) {
            return;
        }
        let topo = topology();
        if !topo.valid {
            return;
        }
        let set = match tier {
            AffinityTier::Little => &topo.little,
            AffinityTier::All => &topo.all,
            AffinityTier::Perf => &topo.perf,
        };
        let rc = unsafe {
            libc::sched_setaffinity(0, std::mem::size_of::<libc::cpu_set_t>(), set)
        };
        if rc != 0 {
            let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
            if matches!(err, libc::EPERM | libc::EACCES | libc::ENOSYS) {
                AFFINITY_RESTRICTED.store(true, Ordering::Relaxed);
                static LOGGED_AFFINITY_RESTRICTED: AtomicBool = AtomicBool::new(false);
                if !LOGGED_AFFINITY_RESTRICTED.swap(true, Ordering::Relaxed) {
                    log_diag_once(&format!(
                        "[QOS] sched_setaffinity restricted (errno={err}, tier={tier:?}); disabling CPU affinity pinning"
                    ));
                }
            } else {
                static LOGGED_AFFINITY_ERR: AtomicBool = AtomicBool::new(false);
                if !LOGGED_AFFINITY_ERR.swap(true, Ordering::Relaxed) {
                    log_diag_once(&format!(
                        "[QOS] sched_setaffinity failed (errno={err}, tier={tier:?})"
                    ));
                }
            }
        }
    }

    pub(crate) fn apply_darwin_qos(
        darwin_qos: u32,
        interactive: bool,
        compositor_boost: bool,
    ) {
        let (oh_qos, tier) = map_darwin_qos(darwin_qos, interactive, compositor_boost);
        let tier_raw = tier as u8;
        if LAST_OH_QOS.get() != oh_qos {
            LAST_OH_QOS.set(oh_qos);
            #[cfg(target_os = "linux")]
            set_ohos_qos(oh_qos);
        }
        if LAST_AFFINITY.get() != tier_raw {
            LAST_AFFINITY.set(tier_raw);
            #[cfg(target_os = "linux")]
            apply_affinity(tier);
        }
    }

    pub(crate) fn pin_reclaim_little() {
        LAST_OH_QOS.set(0);
        LAST_AFFINITY.set(AffinityTier::Little as u8);
        #[cfg(target_os = "linux")]
        {
            if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, 19) } != 0 {
                static LOGGED_RECLAIM_PRIO: AtomicBool = AtomicBool::new(false);
                if !LOGGED_RECLAIM_PRIO.swap(true, Ordering::Relaxed) {
                    let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    log_diag_once(&format!(
                        "[QOS] setpriority(19) for reclaim thread failed errno={err}"
                    ));
                }
            }
            apply_affinity(AffinityTier::Little);
            set_ohos_qos(0);
        }
    }

    pub(crate) fn pin_perf_and_qos(nice_val: i32, oh_qos: i32) {
        LAST_OH_QOS.set(oh_qos);
        LAST_AFFINITY.set(AffinityTier::Perf as u8);
        #[cfg(target_os = "linux")]
        {
            if unsafe { libc::setpriority(libc::PRIO_PROCESS, 0, nice_val) } != 0 {
                static LOGGED_PERF_PRIO: AtomicBool = AtomicBool::new(false);
                if !LOGGED_PERF_PRIO.swap(true, Ordering::Relaxed) {
                    let err = std::io::Error::last_os_error().raw_os_error().unwrap_or(0);
                    log_diag_once(&format!(
                        "[QOS] setpriority({nice_val}) for perf thread failed errno={err}"
                    ));
                }
            }
            apply_affinity(AffinityTier::Perf);
            set_ohos_qos(oh_qos);
        }
        #[cfg(not(target_os = "linux"))]
        {
            let _ = (nice_val, oh_qos);
        }
    }
}

#[no_mangle]
pub extern "C" fn hm_thread_apply_darwin_qos(
    darwin_qos: u32,
    interactive: bool,
    compositor_boost: bool,
) {
    scheduler::apply_darwin_qos(darwin_qos, interactive, compositor_boost);
}

#[no_mangle]
pub extern "C" fn hm_thread_pin_reclaim_little() {
    scheduler::pin_reclaim_little();
}

#[no_mangle]
pub extern "C" fn hm_thread_pin_perf_cores_and_qos(nice_val: i32, oh_qos: i32) {
    scheduler::pin_perf_and_qos(nice_val, oh_qos);
}

/// # Safety
/// The attached process must still be live; no guest code may run after detach.
#[no_mangle]
pub unsafe extern "C" fn hm_process_detach_thread(process: *const Process) {
    let Some(process) = process.as_ref() else {
        return;
    };
    if get(process).is_some() {
        // The pthread's port and any special reply port may have published send
        // refs, so leave those names owned by the process until explicit teardown
        // rather than recycling them on detach.
        CURRENT.set(Current::default());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    unsafe extern "C" fn accept_bsd_state(
        _context: *const std::ffi::c_void,
        pc: u64,
        sp: u64,
        flags: u32,
    ) -> u32 {
        if pc == 0x2000 && sp == 0x8000 && flags == 0 {
            0
        } else {
            4
        }
    }

    unsafe extern "C" fn write_memory(
        _context: *const std::ffi::c_void,
        address: u64,
        data: *const u8,
        size: usize,
    ) -> u32 {
        std::ptr::copy_nonoverlapping(data, address as *mut u8, size);
        0
    }

    #[test]
    fn bsdthread_create_uses_the_pthread_start_abi_and_finishes() {
        let mut process = Process::new(1, 0, 2);
        process.thread_start.store(0x2000, Ordering::Release);
        process.validate_dynamic_thread = Some(accept_bsd_state);
        process.tsd_offset.store(224, Ordering::Release);
        process.mach_thread_self_offset.store(24, Ordering::Release);
        process.pthread_size.store(16384, Ordering::Release);
        process.copy_out = Some(write_memory);
        let mut memory = [0u8; 16384];
        let pthread = memory.as_mut_ptr() as u64;
        let frame = TrapFrame {
            number: 360,
            arguments: [0x1000, 0x1234, 0x8000, pthread, 0, 0, 0, 0],
            ..Default::default()
        };
        let port = bsd_create(&process, &frame).unwrap() as u32;
        let mut start = DynamicThreadStart::default();
        assert!(unsafe { hm_process_pop_dynamic_thread(&process, 0, &mut start) });
        assert_eq!(start.slot & BSD_THREAD_SLOT, BSD_THREAD_SLOT);
        assert_eq!(start.id & (1 << 63), 0);
        assert_eq!(start.state.pc, 0x2000);
        assert_eq!(start.state.sp, 0x8000);
        assert_eq!(start.state.x[0], pthread);
        assert_eq!(start.state.x[1], u64::from(port));
        assert_eq!(
            u32::from_le_bytes(memory[248..252].try_into().unwrap()),
            port
        );
        assert_eq!(start.state.x[2], 0x1000);
        assert_eq!(start.state.x[3], 0x1234);
        assert_eq!(start.state.x[5], 0x1000_0000);
        assert_eq!(
            unsafe { hm_process_attach_dynamic_thread(&process, 0, start.state.x[0]) },
            port
        );
        assert_eq!(tsd(&process), pthread);
        unsafe { hm_process_finish_dynamic_thread(&process, 0) };
        assert!(!process.thread_objects.is_live(port));
        assert_eq!(process.ports.deallocate(port), 0);
    }

    #[test]
    fn darwin_qos_maps_to_expected_ohos_qos_and_big_little_tiers() {
        use scheduler::{map_darwin_qos, AffinityTier};
        // Interactive UI app: keep USER_INTERACTIVE/USER_INITIATED off LITTLE, park BACKGROUND on LITTLE.
        assert_eq!(map_darwin_qos(6, true, false), (5, AffinityTier::Perf));
        assert_eq!(map_darwin_qos(5, true, false), (3, AffinityTier::Perf));
        assert_eq!(map_darwin_qos(4, true, false), (2, AffinityTier::All));
        assert_eq!(map_darwin_qos(3, true, false), (1, AffinityTier::All));
        assert_eq!(map_darwin_qos(2, true, false), (0, AffinityTier::Little));
        assert_eq!(map_darwin_qos(1, true, false), (0, AffinityTier::Little));
        // Compositor / AssistiveTouch stays boosted on Perf cores.
        assert_eq!(map_darwin_qos(6, true, true), (5, AffinityTier::Perf));
        assert_eq!(map_darwin_qos(4, true, true), (5, AffinityTier::Perf));
        // Non-interactive background daemons stay on LITTLE except high-QoS bursts.
        assert_eq!(map_darwin_qos(4, false, false), (0, AffinityTier::Little));
        assert_eq!(map_darwin_qos(2, false, false), (0, AffinityTier::Little));
        assert_eq!(map_darwin_qos(6, false, false), (3, AffinityTier::All));
    }

    #[test]
    fn pop_any_dynamic_thread_uses_queued_fast_path_and_returns_slot() {
        let mut process = Process::new(1, 0, 2);
        process.thread_start.store(0x2000, Ordering::Release);
        process.validate_dynamic_thread = Some(accept_bsd_state);
        process.tsd_offset.store(224, Ordering::Release);
        process.mach_thread_self_offset.store(24, Ordering::Release);
        process.pthread_size.store(16384, Ordering::Release);
        process.copy_out = Some(write_memory);
        let mut memory = [0u8; 16384];
        let pthread = memory.as_mut_ptr() as u64;
        let mut slot = 99u32;
        let mut start = DynamicThreadStart::default();
        assert!(!unsafe { hm_process_pop_any_dynamic_thread(&process, 96, &mut slot, &mut start) });
        let frame = TrapFrame {
            number: 360,
            arguments: [0x1000, 0x1234, 0x8000, pthread, 0, 0, 0, 0],
            ..Default::default()
        };
        let port = bsd_create(&process, &frame).unwrap() as u32;
        assert!(unsafe { hm_process_pop_any_dynamic_thread(&process, 96, &mut slot, &mut start) });
        assert_eq!(slot, 0);
        assert_eq!(start.port, port);
        assert!(!unsafe { hm_process_pop_any_dynamic_thread(&process, 96, &mut slot, &mut start) });
        unsafe { hm_process_finish_dynamic_thread(&process, slot) };
        assert_eq!(process.ports.deallocate(port), 0);
    }
}

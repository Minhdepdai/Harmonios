//! Lock-free trap-site accounting shared by hosted guest backends.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, AtomicU8, Ordering};

const MAX_SITES: usize = 64;

#[derive(Clone, Copy, PartialEq, Eq, Debug)]
#[repr(u8)]
pub enum Stop {
    None = 0,
    Returned = 1,
    TrapLimit = 2,
    UnhandledTrap = 3,
    GuestFault = 4,
    Timeout = 5,
    DispatchRefused = 6,
}

impl Stop {
    pub fn label(self) -> &'static str {
        match self {
            Stop::None => "running",
            Stop::Returned => "returned",
            Stop::TrapLimit => "trap-limit",
            Stop::UnhandledTrap => "unhandled-trap",
            Stop::GuestFault => "guest-fault",
            Stop::Timeout => "timeout",
            Stop::DispatchRefused => "dispatch-refused",
        }
    }

    pub fn from_u8(value: u8) -> Self {
        match value {
            1 => Stop::Returned,
            2 => Stop::TrapLimit,
            3 => Stop::UnhandledTrap,
            4 => Stop::GuestFault,
            5 => Stop::Timeout,
            6 => Stop::DispatchRefused,
            _ => Stop::None,
        }
    }
}

/// One distinct trap site, so a trap storm collapses into a countable table.
#[derive(Clone, Copy, Debug)]
pub struct Site {
    pub guest_pc: u64,
    pub instruction: u32,
    pub count: u64,
    pub class: u8,
    /// Wall time spent inside the trap for this site, in nanoseconds.
    pub nanos: u64,
}

pub fn class_label(class: u8) -> &'static str {
    match class {
        1 => "syscall",
        2 => "tls",
        3 => "lock-abort",
        4 => "dispatch-refused",
        5 => "unhandled",
        _ => "unknown",
    }
}

/// Monotonic nanoseconds from the host clock, safe to call in a trap handler.
pub fn now_nanos() -> u64 {
    let mut value: libc::timespec = unsafe { std::mem::zeroed() };
    if unsafe { libc::clock_gettime(libc::CLOCK_MONOTONIC, &mut value) } != 0 {
        return 0;
    }
    value.tv_sec as u64 * 1_000_000_000 + value.tv_nsec as u64
}

/// Async-signal-safe trap counter and stop-state recorder.
pub struct TrapTable {
    image_base: AtomicU64,
    image_end: AtomicU64,
    traps: AtomicU64,
    tls_traps: AtomicU64,
    max_traps: AtomicU64,
    stop: AtomicU8,
    stop_pc: AtomicU64,
    stop_detail: AtomicU64,
    stop_signal: AtomicU32,
    finished: AtomicBool,
    site_pc: [AtomicU64; MAX_SITES],
    site_insn: [AtomicU32; MAX_SITES],
    site_count: [AtomicU64; MAX_SITES],
    site_class: [AtomicU8; MAX_SITES],
    site_nanos: [AtomicU64; MAX_SITES],
    site_len: AtomicU64,
}

impl Default for TrapTable {
    fn default() -> Self {
        Self::new()
    }
}

impl TrapTable {
    pub const fn new() -> Self {
        Self {
            image_base: AtomicU64::new(0),
            image_end: AtomicU64::new(0),
            traps: AtomicU64::new(0),
            tls_traps: AtomicU64::new(0),
            max_traps: AtomicU64::new(0),
            stop: AtomicU8::new(Stop::None as u8),
            stop_pc: AtomicU64::new(0),
            stop_detail: AtomicU64::new(0),
            stop_signal: AtomicU32::new(0),
            finished: AtomicBool::new(false),
            site_pc: [const { AtomicU64::new(0) }; MAX_SITES],
            site_insn: [const { AtomicU32::new(0) }; MAX_SITES],
            site_count: [const { AtomicU64::new(0) }; MAX_SITES],
            site_class: [const { AtomicU8::new(0) }; MAX_SITES],
            site_nanos: [const { AtomicU64::new(0) }; MAX_SITES],
            site_len: AtomicU64::new(0),
        }
    }

    pub fn reset(&self, image_base: u64, image_end: u64, max_traps: u64) {
        self.max_traps.store(max_traps, Ordering::Relaxed);
        self.image_base.store(image_base, Ordering::Relaxed);
        self.image_end.store(image_end, Ordering::Relaxed);
        self.traps.store(0, Ordering::Relaxed);
        self.tls_traps.store(0, Ordering::Relaxed);
        self.stop.store(Stop::None as u8, Ordering::Relaxed);
        self.stop_pc.store(0, Ordering::Relaxed);
        self.stop_detail.store(0, Ordering::Relaxed);
        self.stop_signal.store(0, Ordering::Relaxed);
        self.finished.store(false, Ordering::Relaxed);
        self.site_len.store(0, Ordering::Relaxed);
    }

    pub fn image_range(&self) -> (u64, u64) {
        (
            self.image_base.load(Ordering::Relaxed),
            self.image_end.load(Ordering::Relaxed),
        )
    }

    pub fn next_trap(&self) -> (u64, u64) {
        let count = self.traps.fetch_add(1, Ordering::Relaxed) + 1;
        let limit = self.max_traps.load(Ordering::Relaxed);
        (count, limit)
    }

    pub fn inc_tls_trap(&self) {
        self.tls_traps.fetch_add(1, Ordering::Relaxed);
    }

    pub fn trap_count(&self) -> u64 {
        self.traps.load(Ordering::Relaxed)
    }

    pub fn tls_trap_count(&self) -> u64 {
        self.tls_traps.load(Ordering::Relaxed)
    }

    pub fn stop(&self) -> Stop {
        Stop::from_u8(self.stop.load(Ordering::Acquire))
    }

    pub fn stop_pc(&self) -> u64 {
        self.stop_pc.load(Ordering::Relaxed)
    }

    pub fn stop_detail(&self) -> u64 {
        self.stop_detail.load(Ordering::Relaxed)
    }

    pub fn stop_signal(&self) -> u32 {
        self.stop_signal.load(Ordering::Relaxed)
    }

    pub fn mark_finished(&self, stop: Stop, pc: u64, detail: u64, signal: u32) {
        self.stop.store(stop as u8, Ordering::Release);
        self.stop_pc.store(pc, Ordering::Relaxed);
        self.stop_detail.store(detail, Ordering::Relaxed);
        self.stop_signal.store(signal, Ordering::Relaxed);
        self.finished.store(true, Ordering::Release);
    }

    pub fn mark_timeout(&self) {
        if self.finished.load(Ordering::Acquire) {
            return;
        }
        self.stop.store(Stop::Timeout as u8, Ordering::Release);
    }

    pub fn record_site(&self, host_pc: u64, instruction: u32, class: u8, nanos: u64) {
        let base = self.image_base.load(Ordering::Relaxed);
        let guest_pc = host_pc.wrapping_sub(base);
        let len = self.site_len.load(Ordering::Relaxed) as usize;
        for index in 0..len.min(MAX_SITES) {
            if self.site_pc[index].load(Ordering::Relaxed) == guest_pc {
                self.site_count[index].fetch_add(1, Ordering::Relaxed);
                self.site_nanos[index].fetch_add(nanos, Ordering::Relaxed);
                return;
            }
        }
        if len < MAX_SITES {
            self.site_pc[len].store(guest_pc, Ordering::Relaxed);
            self.site_insn[len].store(instruction, Ordering::Relaxed);
            self.site_count[len].store(1, Ordering::Relaxed);
            self.site_class[len].store(class, Ordering::Relaxed);
            self.site_nanos[len].store(nanos, Ordering::Relaxed);
            self.site_len.store(len as u64 + 1, Ordering::Release);
        }
    }

    pub fn sites(&self) -> Vec<Site> {
        let len = self.site_len.load(Ordering::Acquire) as usize;
        (0..len.min(MAX_SITES))
            .map(|index| Site {
                guest_pc: self.site_pc[index].load(Ordering::Relaxed),
                instruction: self.site_insn[index].load(Ordering::Relaxed),
                count: self.site_count[index].load(Ordering::Relaxed),
                class: self.site_class[index].load(Ordering::Relaxed),
                nanos: self.site_nanos[index].load(Ordering::Relaxed),
            })
            .collect()
    }
}

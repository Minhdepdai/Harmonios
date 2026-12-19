//! Cross-process Mach semaphore shared through `MachHub` port bindings.

use std::sync::atomic::Ordering;
use std::sync::{Condvar, Mutex};
use std::time::{Duration, Instant};

/// Cross-process Mach semaphore shared through `MachHub` port bindings so
/// `IPC::StreamClientConnection` / `IPC::StreamServerConnection` (`WebContent`
/// <-> `GPU`) can `semaphore_signal_trap` and `semaphore_wait_trap` across VPM.
pub struct SharedSemaphore {
    state: Mutex<(u32, u64, bool)>,
    cv: Condvar,
}

impl SharedSemaphore {
    pub fn new(initial_count: u32) -> Self {
        Self {
            state: Mutex::new((initial_count, 0, false)),
            cv: Condvar::new(),
        }
    }

    pub fn signal(&self) -> u32 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return 42; // KERN_TERMINATED / SemaphoreDestroyed
        }
        s.0 = s.0.saturating_add(1);
        self.cv.notify_one();
        0
    }

    pub fn signal_all(&self) -> u32 {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return 42;
        }
        s.1 = s.1.wrapping_add(1);
        self.cv.notify_all();
        0
    }

    pub fn destroy(&self) {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        s.2 = true;
        self.cv.notify_all();
    }

    pub fn try_acquire(&self) -> Result<bool, u32> {
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        if s.2 {
            return Err(42);
        }
        if s.0 > 0 {
            s.0 -= 1;
            return Ok(true);
        }
        Ok(false)
    }

    pub fn wait(
        &self,
        timeout: Option<Duration>,
        stopping: &std::sync::atomic::AtomicBool,
    ) -> u32 {
        let deadline = timeout.and_then(|d| Instant::now().checked_add(d));
        let mut s = self.state.lock().unwrap_or_else(|e| e.into_inner());
        let my_epoch = s.1;
        loop {
            if s.2 {
                return 42; // SemaphoreDestroyed
            }
            if s.0 > 0 {
                s.0 -= 1;
                return 0; // Success
            }
            if s.1 != my_epoch {
                return 0; // Woken by signal_all
            }
            if stopping.load(Ordering::Acquire) {
                return 14; // Aborted
            }
            let slice = match deadline {
                Some(end) => {
                    let now = Instant::now();
                    if now >= end {
                        return 49; // OperationTimedOut
                    }
                    (end - now).min(Duration::from_millis(100))
                }
                None => Duration::from_millis(100),
            };
            let (guard, _) = self
                .cv
                .wait_timeout(s, slice)
                .unwrap_or_else(|e| e.into_inner());
            s = guard;
        }
    }
}

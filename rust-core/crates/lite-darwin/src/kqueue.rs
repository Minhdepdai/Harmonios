//! Darwin `kqueue` / `kevent` event notification engine.
//!
//! Supports `EVFILT_READ` (`-1`), `EVFILT_WRITE` (`-2`), `EVFILT_TIMER` (`-7`),
//! `EVFILT_USER` (`-10`), and `EVFILT_EXCEPT` (`-13`, matching the `libdispatch`
//! fix) with `EV_ADD`, `EV_DELETE`, `EV_ENABLE`, `EV_DISABLE`, `EV_ONESHOT`,
//! `EV_CLEAR`, `EV_DISPATCH`, and `EV_RECEIPT`.

use std::collections::HashMap;
use std::sync::atomic::{AtomicI32, Ordering};
use std::sync::{Arc, Condvar, Mutex};
use std::time::{Duration, Instant};

/// Read readiness filter.
pub const EVFILT_READ: i16 = -1;
/// Write readiness filter.
pub const EVFILT_WRITE: i16 = -2;
/// Timer filter.
pub const EVFILT_TIMER: i16 = -7;
/// Mach port set filter.
pub const EVFILT_MACHPORT: i16 = -8;
/// User-triggered event filter.
pub const EVFILT_USER: i16 = -10;
/// Exception / out-of-band readiness filter (`-13`, matching `libdispatch`).
pub const EVFILT_EXCEPT: i16 = -13;

/// Add event to kqueue (also enables it unless `EV_DISABLE` is passed).
pub const EV_ADD: u16 = 0x0001;
/// Delete event from kqueue.
pub const EV_DELETE: u16 = 0x0002;
/// Enable event delivery.
pub const EV_ENABLE: u16 = 0x0004;
/// Disable event delivery without deleting registration.
pub const EV_DISABLE: u16 = 0x0008;
/// Delete event after it is delivered once.
pub const EV_ONESHOT: u16 = 0x0010;
/// Reset state after event is retrieved (edge-triggered).
pub const EV_CLEAR: u16 = 0x0020;
/// Emit an `EV_ERROR` receipt event for changelist items.
pub const EV_RECEIPT: u16 = 0x0040;
/// Disable event after delivery (re-enabled via `EV_ENABLE`).
pub const EV_DISPATCH: u16 = 0x0080;
/// Error flag in returned kevents.
pub const EV_ERROR: u16 = 0x4000;
/// End-of-file flag in returned kevents.
pub const EV_EOF: u16 = 0x8000;

/// Trigger an `EVFILT_USER` event.
pub const NOTE_TRIGGER: u32 = 0x0100_0000;
/// `EVFILT_USER` fflags no-op.
pub const NOTE_FFNOP: u32 = 0x0000_0000;
/// `EVFILT_USER` fflags bitwise AND.
pub const NOTE_FFAND: u32 = 0x4000_0000;
/// `EVFILT_USER` fflags bitwise OR.
pub const NOTE_FFOR: u32 = 0x8000_0000;
/// `EVFILT_USER` fflags copy.
pub const NOTE_FFCOPY: u32 = 0xc000_0000;
/// Mask for `EVFILT_USER` fflags control bits.
pub const NOTE_FFCTRLMASK: u32 = 0xc000_0000;
/// Mask for `EVFILT_USER` fflags user bits.
pub const NOTE_FFLAGSMASK: u32 = 0x00ff_ffff;

/// Timer data is in seconds.
pub const NOTE_SECONDS: u32 = 0x0000_0001;
/// Timer data is in microseconds.
pub const NOTE_USECONDS: u32 = 0x0000_0002;
/// Timer data is in nanoseconds.
pub const NOTE_NSECONDS: u32 = 0x0000_0004;
/// Timer data is an absolute timestamp (monotonic).
pub const NOTE_ABSOLUTE: u32 = 0x0000_0008;

const EBADF: i32 = 9;
const EINVAL: i32 = 22;
const ENOENT: i32 = 2;

/// Darwin `struct kevent64_s` / `kevent` representation.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub struct Kevent {
    pub ident: u64,
    pub filter: i16,
    pub flags: u16,
    pub fflags: u32,
    pub data: i64,
    pub udata: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
struct FilterKey {
    ident: u64,
    filter: i16,
}

#[derive(Debug, Clone)]
struct FilterEntry {
    ident: u64,
    filter: i16,
    flags: u16,
    fflags: u32,
    data: i64,
    udata: u64,
    enabled: bool,
    oneshot: bool,
    clear: bool,
    dispatch: bool,
    triggered: bool,
    timer_interval: Duration,
    timer_deadline: Option<Instant>,
}

struct KqueueInstance {
    filters: Mutex<HashMap<FilterKey, FilterEntry>>,
    cv: Condvar,
}

impl KqueueInstance {
    fn new() -> Self {
        Self {
            filters: Mutex::new(HashMap::new()),
            cv: Condvar::new(),
        }
    }
}

/// Pure-Rust Darwin `kqueue` / `kevent` engine.
pub struct KqueueEngine {
    next_fd: AtomicI32,
    queues: Mutex<HashMap<i32, Arc<KqueueInstance>>>,
}

impl Default for KqueueEngine {
    fn default() -> Self {
        Self::new()
    }
}

impl KqueueEngine {
    /// Creates a new [`KqueueEngine`].
    pub fn new() -> Self {
        Self {
            next_fd: AtomicI32::new(64),
            queues: Mutex::new(HashMap::new()),
        }
    }

    /// Allocates a new kqueue descriptor.
    pub fn create_kqueue(&self) -> i32 {
        let fd = self.next_fd.fetch_add(1, Ordering::Relaxed);
        let mut guard = self.queues.lock().unwrap();
        guard.insert(fd, Arc::new(KqueueInstance::new()));
        fd
    }

    /// Closes a kqueue descriptor.
    pub fn close_kqueue(&self, kq: i32) -> Result<(), i32> {
        let mut guard = self.queues.lock().unwrap();
        if guard.remove(&kq).is_some() {
            Ok(())
        } else {
            Err(EBADF)
        }
    }

    /// Returns `true` if `kq` is a live kqueue descriptor.
    pub fn contains_kqueue(&self, kq: i32) -> bool {
        self.queues.lock().unwrap().contains_key(&kq)
    }

    /// Signals readiness on a registered `EVFILT_READ`, `EVFILT_WRITE`, or `EVFILT_EXCEPT`
    /// filter (or creates/updates pending readiness) and wakes any blocked `kevent` call.
    pub fn notify_ready(
        &self,
        kq: i32,
        ident: u64,
        filter: i16,
        data: i64,
        eof: bool,
    ) -> Result<(), i32> {
        if !matches!(filter, EVFILT_READ | EVFILT_WRITE | EVFILT_EXCEPT) {
            return Err(EINVAL);
        }
        let instance = self.get_instance(kq)?;
        let mut filters = instance.filters.lock().unwrap();
        let key = FilterKey { ident, filter };
        let entry = filters.get_mut(&key).ok_or(ENOENT)?;
        entry.data = data;
        entry.triggered = true;
        if eof {
            entry.flags |= EV_EOF;
        } else {
            entry.flags &= !EV_EOF;
        }
        instance.cv.notify_all();
        Ok(())
    }

    /// Processes `changelist` registrations and waits up to `timeout` for up to
    /// `max_events` ready events.
    pub fn kevent(
        &self,
        kq: i32,
        changelist: &[Kevent],
        max_events: usize,
        timeout: Option<Duration>,
    ) -> Result<Vec<Kevent>, i32> {
        let instance = self.get_instance(kq)?;
        let mut filters = instance.filters.lock().unwrap();
        let mut out = Vec::new();
        let now = Instant::now();

        for ch in changelist {
            let err = apply_change(&mut filters, ch, now);
            if (ch.flags & EV_RECEIPT) != 0 && out.len() < max_events {
                out.push(Kevent {
                    ident: ch.ident,
                    filter: ch.filter,
                    flags: EV_ERROR,
                    fflags: 0,
                    data: i64::from(err.unwrap_or(0)),
                    udata: ch.udata,
                });
            } else if let Some(errno) = err {
                if out.len() < max_events {
                    out.push(Kevent {
                        ident: ch.ident,
                        filter: ch.filter,
                        flags: EV_ERROR,
                        fflags: 0,
                        data: i64::from(errno),
                        udata: ch.udata,
                    });
                }
            }
        }

        // Wake any other waiter if a change triggered an event.
        instance.cv.notify_all();

        if max_events == 0 || !out.is_empty() {
            // Drain any immediately ready events if space remains.
            if out.len() < max_events {
                collect_ready(&mut filters, &mut out, max_events, Instant::now());
            }
            return Ok(out);
        }

        let deadline = timeout.map(|d| Instant::now() + d);
        loop {
            let now = Instant::now();
            collect_ready(&mut filters, &mut out, max_events, now);
            if !out.is_empty() {
                return Ok(out);
            }

            let next_timer = next_timer_deadline(&filters);
            let wait_until = match (deadline, next_timer) {
                (Some(d), Some(t)) => Some(d.min(t)),
                (Some(d), None) => Some(d),
                (None, Some(t)) => Some(t),
                (None, None) => None,
            };

            if let Some(target) = wait_until {
                let now = Instant::now();
                if now >= target {
                    if let Some(d) = deadline {
                        if now >= d {
                            return Ok(out);
                        }
                    }
                    // Timer deadline reached; loop to collect_ready.
                    continue;
                }
                let (next_filters, _) = instance.cv.wait_timeout(filters, target - now).unwrap();
                filters = next_filters;
                if let Some(d) = deadline {
                    if Instant::now() >= d {
                        collect_ready(&mut filters, &mut out, max_events, Instant::now());
                        return Ok(out);
                    }
                }
            } else {
                filters = instance.cv.wait(filters).unwrap();
            }
        }
    }

    fn get_instance(&self, kq: i32) -> Result<Arc<KqueueInstance>, i32> {
        self.queues
            .lock()
            .unwrap()
            .get(&kq)
            .cloned()
            .ok_or(EBADF)
    }
}

fn is_supported_filter(filter: i16) -> bool {
    matches!(
        filter,
        EVFILT_READ | EVFILT_WRITE | EVFILT_TIMER | EVFILT_USER | EVFILT_EXCEPT
    )
}

fn timer_duration(data: i64, fflags: u32) -> Duration {
    let raw = data.max(0) as u64;
    if (fflags & NOTE_SECONDS) != 0 {
        Duration::from_secs(raw)
    } else if (fflags & NOTE_USECONDS) != 0 {
        Duration::from_micros(raw)
    } else if (fflags & NOTE_NSECONDS) != 0 {
        Duration::from_nanos(raw)
    } else {
        // Default kevent EVFILT_TIMER unit on Darwin is milliseconds.
        Duration::from_millis(raw)
    }
}

fn apply_change(
    filters: &mut HashMap<FilterKey, FilterEntry>,
    ch: &Kevent,
    now: Instant,
) -> Option<i32> {
    if !is_supported_filter(ch.filter) {
        return Some(EINVAL);
    }

    let key = FilterKey {
        ident: ch.ident,
        filter: ch.filter,
    };

    if (ch.flags & EV_DELETE) != 0 {
        return if filters.remove(&key).is_some() {
            None
        } else {
            Some(ENOENT)
        };
    }

    if (ch.flags & EV_ADD) != 0 {
        let interval = if ch.filter == EVFILT_TIMER {
            timer_duration(ch.data, ch.fflags)
        } else {
            Duration::ZERO
        };
        let timer_deadline = if ch.filter == EVFILT_TIMER {
            Some(now + interval)
        } else {
            None
        };

        let mut entry = FilterEntry {
            ident: ch.ident,
            filter: ch.filter,
            flags: ch.flags & !(EV_ADD | EV_DELETE | EV_ENABLE | EV_DISABLE | EV_RECEIPT),
            fflags: if ch.filter == EVFILT_USER {
                ch.fflags & NOTE_FFLAGSMASK
            } else {
                ch.fflags
            },
            data: ch.data,
            udata: ch.udata,
            enabled: (ch.flags & EV_DISABLE) == 0,
            oneshot: (ch.flags & EV_ONESHOT) != 0,
            clear: (ch.flags & EV_CLEAR) != 0,
            dispatch: (ch.flags & EV_DISPATCH) != 0,
            triggered: false,
            timer_interval: interval,
            timer_deadline,
        };

        if ch.filter == EVFILT_USER && (ch.fflags & NOTE_TRIGGER) != 0 {
            entry.triggered = true;
        }

        filters.insert(key, entry);
        return None;
    }

    let Some(entry) = filters.get_mut(&key) else {
        return Some(ENOENT);
    };

    if (ch.flags & EV_ENABLE) != 0 {
        entry.enabled = true;
    }
    if (ch.flags & EV_DISABLE) != 0 {
        entry.enabled = false;
    }
    if (ch.flags & EV_ONESHOT) != 0 {
        entry.oneshot = true;
    }
    if (ch.flags & EV_DISPATCH) != 0 {
        entry.dispatch = true;
    }
    if (ch.flags & EV_CLEAR) != 0 {
        entry.clear = true;
    }

    if ch.filter == EVFILT_USER {
        let ctrl = ch.fflags & NOTE_FFCTRLMASK;
        let user_bits = ch.fflags & NOTE_FFLAGSMASK;
        match ctrl {
            NOTE_FFAND => entry.fflags &= user_bits,
            NOTE_FFOR => entry.fflags |= user_bits,
            NOTE_FFCOPY => entry.fflags = user_bits,
            _ => {}
        }
        if (ch.fflags & NOTE_TRIGGER) != 0 {
            entry.triggered = true;
        }
    }

    None
}

fn next_timer_deadline(filters: &HashMap<FilterKey, FilterEntry>) -> Option<Instant> {
    filters
        .values()
        .filter(|e| e.enabled && e.filter == EVFILT_TIMER)
        .filter_map(|e| e.timer_deadline)
        .min()
}

fn collect_ready(
    filters: &mut HashMap<FilterKey, FilterEntry>,
    out: &mut Vec<Kevent>,
    max_events: usize,
    now: Instant,
) {
    let mut keys: Vec<FilterKey> = filters.keys().copied().collect();
    keys.sort_by_key(|k| (k.filter, k.ident));

    for key in keys {
        if out.len() >= max_events {
            break;
        }
        let Some(entry) = filters.get_mut(&key) else {
            continue;
        };
        if !entry.enabled {
            continue;
        }

        let mut ready = false;
        let mut out_data = entry.data;
        let out_fflags = entry.fflags;

        if entry.filter == EVFILT_TIMER {
            if let Some(dl) = entry.timer_deadline {
                if now >= dl {
                    ready = true;
                    if entry.timer_interval.is_zero() {
                        out_data = 1;
                        entry.timer_deadline = Some(now);
                    } else {
                        let elapsed = now.duration_since(dl);
                        let extra = elapsed.as_nanos() / entry.timer_interval.as_nanos().max(1);
                        let fires = (extra as i64).saturating_add(1);
                        out_data = fires;
                        let step = entry.timer_interval.saturating_mul(fires as u32);
                        entry.timer_deadline = Some(dl + step);
                    }
                }
            }
        } else if entry.triggered {
            ready = true;
        }

        if !ready {
            continue;
        }

        out.push(Kevent {
            ident: entry.ident,
            filter: entry.filter,
            flags: entry.flags,
            fflags: out_fflags,
            data: out_data,
            udata: entry.udata,
        });

        if entry.oneshot {
            filters.remove(&key);
        } else {
            if entry.dispatch {
                entry.enabled = false;
            }
            if entry.clear || entry.filter == EVFILT_USER {
                entry.triggered = false;
                if entry.filter == EVFILT_USER {
                    entry.fflags = 0;
                }
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::thread;

    #[test]
    fn evfilt_user_add_trigger_and_oneshot() {
        let engine = KqueueEngine::new();
        let kq = engine.create_kqueue();

        let add = Kevent {
            ident: 1001,
            filter: EVFILT_USER,
            flags: EV_ADD | EV_CLEAR,
            fflags: 0,
            data: 0,
            udata: 0xdead_beef,
        };
        let events = engine
            .kevent(kq, &[add], 8, Some(Duration::ZERO))
            .unwrap();
        assert!(events.is_empty());

        let trig = Kevent {
            ident: 1001,
            filter: EVFILT_USER,
            flags: 0,
            fflags: NOTE_TRIGGER | NOTE_FFCOPY | 0x2a,
            data: 0,
            udata: 0,
        };
        let events = engine
            .kevent(kq, &[trig], 8, Some(Duration::ZERO))
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].ident, 1001);
        assert_eq!(events[0].filter, EVFILT_USER);
        assert_eq!(events[0].fflags, 0x2a);
        assert_eq!(events[0].udata, 0xdead_beef);

        // EV_CLEAR / EVFILT_USER cleared the trigger
        let empty = engine.kevent(kq, &[], 8, Some(Duration::ZERO)).unwrap();
        assert!(empty.is_empty());

        // EV_ONESHOT removes the filter after firing
        let oneshot = Kevent {
            ident: 2002,
            filter: EVFILT_USER,
            flags: EV_ADD | EV_ONESHOT,
            fflags: NOTE_TRIGGER,
            data: 0,
            udata: 7,
        };
        let fired = engine
            .kevent(kq, &[oneshot], 8, Some(Duration::ZERO))
            .unwrap();
        assert_eq!(fired.len(), 1);
        let del = Kevent {
            ident: 2002,
            filter: EVFILT_USER,
            flags: EV_DELETE | EV_RECEIPT,
            ..Default::default()
        };
        let receipt = engine.kevent(kq, &[del], 8, Some(Duration::ZERO)).unwrap();
        assert_eq!(receipt.len(), 1);
        assert_eq!(receipt[0].flags, EV_ERROR);
        assert_eq!(receipt[0].data, i64::from(ENOENT));

        engine.close_kqueue(kq).unwrap();
    }

    #[test]
    fn evfilt_timer_fires_and_respects_oneshot_and_disable() {
        let engine = KqueueEngine::new();
        let kq = engine.create_kqueue();

        let timer = Kevent {
            ident: 1,
            filter: EVFILT_TIMER,
            flags: EV_ADD | EV_ONESHOT,
            fflags: 0, // milliseconds
            data: 10,
            udata: 55,
        };
        let events = engine
            .kevent(kq, &[timer], 4, Some(Duration::from_millis(200)))
            .unwrap();
        assert_eq!(events.len(), 1);
        assert_eq!(events[0].filter, EVFILT_TIMER);
        assert!(events[0].data >= 1);
        assert_eq!(events[0].udata, 55);

        // Ensure EV_ONESHOT removed it
        let none = engine
            .kevent(kq, &[], 4, Some(Duration::from_millis(15)))
            .unwrap();
        assert!(none.is_empty());
    }

    #[test]
    fn evfilt_read_write_and_except_minus_13() {
        assert_eq!(EVFILT_EXCEPT, -13);

        let engine = Arc::new(KqueueEngine::new());
        let kq = engine.create_kqueue();

        let regs = [
            Kevent {
                ident: 10,
                filter: EVFILT_READ,
                flags: EV_ADD | EV_ENABLE,
                ..Default::default()
            },
            Kevent {
                ident: 10,
                filter: EVFILT_WRITE,
                flags: EV_ADD | EV_ENABLE | EV_DISABLE,
                ..Default::default()
            },
            Kevent {
                ident: 10,
                filter: EVFILT_EXCEPT,
                flags: EV_ADD | EV_ENABLE,
                ..Default::default()
            },
        ];
        engine
            .kevent(kq, &regs, 0, Some(Duration::ZERO))
            .unwrap();

        engine.notify_ready(kq, 10, EVFILT_READ, 128, false).unwrap();
        engine.notify_ready(kq, 10, EVFILT_WRITE, 4096, false).unwrap();
        engine.notify_ready(kq, 10, EVFILT_EXCEPT, 1, false).unwrap();

        // EVFILT_WRITE was disabled, so only READ and EXCEPT should be returned
        let ready = engine.kevent(kq, &[], 8, Some(Duration::ZERO)).unwrap();
        assert_eq!(ready.len(), 2);
        let filters: Vec<i16> = ready.iter().map(|e| e.filter).collect();
        assert!(filters.contains(&EVFILT_READ));
        assert!(filters.contains(&EVFILT_EXCEPT));
        assert!(!filters.contains(&EVFILT_WRITE));

        // Enabling EVFILT_WRITE delivers the pending write readiness
        let en = Kevent {
            ident: 10,
            filter: EVFILT_WRITE,
            flags: EV_ENABLE,
            ..Default::default()
        };
        let write_ready = engine
            .kevent(kq, &[en], 8, Some(Duration::ZERO))
            .unwrap();
        // Level-triggered READ and EXCEPT remain ready alongside newly enabled WRITE
        assert_eq!(write_ready.len(), 3);
        assert!(write_ready
            .iter()
            .any(|e| e.filter == EVFILT_WRITE && e.data == 4096));

        // Blocking kevent woken from another thread via EVFILT_USER
        let u_reg = Kevent {
            ident: 77,
            filter: EVFILT_USER,
            flags: EV_ADD,
            ..Default::default()
        };
        let r_del = Kevent {
            ident: 10,
            filter: EVFILT_READ,
            flags: EV_DELETE,
            ..Default::default()
        };
        let w_del = Kevent {
            ident: 10,
            filter: EVFILT_WRITE,
            flags: EV_DELETE,
            ..Default::default()
        };
        let x_del = Kevent {
            ident: 10,
            filter: EVFILT_EXCEPT,
            flags: EV_DELETE,
            ..Default::default()
        };
        engine
            .kevent(kq, &[u_reg, r_del, w_del, x_del], 0, Some(Duration::ZERO))
            .unwrap();

        let t_engine = Arc::clone(&engine);
        let h = thread::spawn(move || {
            thread::sleep(Duration::from_millis(15));
            let trig = Kevent {
                ident: 77,
                filter: EVFILT_USER,
                fflags: NOTE_TRIGGER,
                ..Default::default()
            };
            t_engine.kevent(kq, &[trig], 0, Some(Duration::ZERO)).unwrap();
        });

        let woken = engine
            .kevent(kq, &[], 4, Some(Duration::from_secs(2)))
            .unwrap();
        assert_eq!(woken.len(), 1);
        assert_eq!(woken[0].ident, 77);
        assert_eq!(woken[0].filter, EVFILT_USER);
        h.join().unwrap();
    }
}

//! Wait-free reader / mutex-serialized writer registry of interpreted Mach-O
//! code regions.
//!
//! Replaces the C++ implementation in
//! `native/platform/execution/core/code_registry.cpp`. Signal handlers may call
//! `hm_rust_code_registry_lookup` without allocating memory or taking locks.

use std::cell::UnsafeCell;
use std::sync::atomic::{AtomicU32, AtomicU64, Ordering};
use std::sync::Mutex;

pub const MAX_REGIONS: usize = 256;

#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct InterpretedCodeRegion {
    pub start: usize,
    pub end: usize,
    pub file_offset: u64,
    pub epoch: u64,
    pub source_fd: i32,
    pub flags: u32,
}

#[derive(Clone, Copy)]
struct Snapshot {
    count: usize,
    epoch: u64,
    regions: [InterpretedCodeRegion; MAX_REGIONS],
}

impl Default for Snapshot {
    fn default() -> Self {
        Self {
            count: 0,
            epoch: 0,
            regions: [InterpretedCodeRegion::default(); MAX_REGIONS],
        }
    }
}

pub struct CodeRegistry {
    write_mutex: Mutex<()>,
    snapshots: [UnsafeCell<Snapshot>; 2],
    active_index: AtomicU32,
    epoch: AtomicU64,
}

// Safety: `snapshots` is double-buffered. Only the holder of `write_mutex`
// writes to the inactive slot before publishing it via `active_index` with
// Release ordering. Readers observe the active slot with Acquire ordering.
unsafe impl Sync for CodeRegistry {}
unsafe impl Send for CodeRegistry {}

impl Default for CodeRegistry {
    fn default() -> Self {
        Self::new()
    }
}

impl CodeRegistry {
    pub fn new() -> Self {
        Self {
            write_mutex: Mutex::new(()),
            snapshots: [
                UnsafeCell::new(Snapshot::default()),
                UnsafeCell::new(Snapshot::default()),
            ],
            active_index: AtomicU32::new(0),
            epoch: AtomicU64::new(1),
        }
    }

    pub fn register(
        &self,
        start: usize,
        end: usize,
        source_fd: i32,
        file_offset: u64,
        flags: u32,
    ) -> bool {
        if start == 0 || end <= start || (start & 3) != 0 {
            return false;
        }
        let _guard = self
            .write_mutex
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cur_idx = self.active_index.load(Ordering::Relaxed) as usize;
        let next_idx = cur_idx ^ 1;
        // Safety: write_mutex serializes all writers and next_idx is inactive.
        let cur = unsafe { &*self.snapshots[cur_idx].get() };
        if cur.count >= MAX_REGIONS {
            return false;
        }
        for i in 0..cur.count {
            if start < cur.regions[i].end && cur.regions[i].start < end {
                return false;
            }
        }
        let next = unsafe { &mut *self.snapshots[next_idx].get() };
        let new_epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        next.count = cur.count + 1;
        next.epoch = new_epoch;

        let mut insert_at = 0;
        while insert_at < cur.count && cur.regions[insert_at].start < start {
            next.regions[insert_at] = cur.regions[insert_at];
            insert_at += 1;
        }
        next.regions[insert_at] = InterpretedCodeRegion {
            start,
            end,
            file_offset,
            epoch: new_epoch,
            source_fd,
            flags,
        };
        for i in insert_at..cur.count {
            next.regions[i + 1] = cur.regions[i];
        }
        self.active_index.store(next_idx as u32, Ordering::Release);
        true
    }

    pub fn unregister(&self, start: usize, end: usize) -> bool {
        let _guard = self
            .write_mutex
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cur_idx = self.active_index.load(Ordering::Relaxed) as usize;
        let next_idx = cur_idx ^ 1;
        let cur = unsafe { &*self.snapshots[cur_idx].get() };
        let Some(match_idx) = (0..cur.count).find(|&i| {
            cur.regions[i].start == start && cur.regions[i].end == end
        }) else {
            return false;
        };
        let next = unsafe { &mut *self.snapshots[next_idx].get() };
        let new_epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        next.count = cur.count - 1;
        next.epoch = new_epoch;
        for i in 0..match_idx {
            next.regions[i] = cur.regions[i];
        }
        for i in (match_idx + 1)..cur.count {
            next.regions[i - 1] = cur.regions[i];
        }
        self.active_index.store(next_idx as u32, Ordering::Release);
        true
    }

    pub fn clear(&self) {
        let _guard = self
            .write_mutex
            .lock()
            .unwrap_or_else(|poison| poison.into_inner());
        let cur_idx = self.active_index.load(Ordering::Relaxed) as usize;
        let next_idx = cur_idx ^ 1;
        let next = unsafe { &mut *self.snapshots[next_idx].get() };
        next.count = 0;
        next.epoch = self.epoch.fetch_add(1, Ordering::AcqRel) + 1;
        self.active_index.store(next_idx as u32, Ordering::Release);
    }

    pub fn lookup_lock_free(&self, pc: usize) -> Option<InterpretedCodeRegion> {
        if pc == 0 {
            return None;
        }
        let idx = self.active_index.load(Ordering::Acquire) as usize;
        let snap = unsafe { &*self.snapshots[idx].get() };
        let mut lo = 0usize;
        let mut hi = snap.count;
        while lo < hi {
            let mid = lo + ((hi - lo) >> 1);
            let r = snap.regions[mid];
            if pc < r.start {
                hi = mid;
            } else if pc >= r.end {
                lo = mid + 1;
            } else {
                return Some(r);
            }
        }
        None
    }

    pub fn current_epoch(&self) -> u64 {
        self.epoch.load(Ordering::Acquire)
    }

    pub fn count(&self) -> usize {
        let idx = self.active_index.load(Ordering::Acquire) as usize;
        unsafe { (*self.snapshots[idx].get()).count }
    }
}

#[no_mangle]
pub extern "C" fn hm_rust_code_registry_new() -> *mut CodeRegistry {
    Box::into_raw(Box::new(CodeRegistry::new()))
}

/// # Safety
/// `registry` must be null or a pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_free(registry: *mut CodeRegistry) {
    if !registry.is_null() {
        drop(Box::from_raw(registry));
    }
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_register(
    registry: *mut CodeRegistry,
    start: usize,
    end: usize,
    source_fd: i32,
    file_offset: u64,
    flags: u32,
) -> bool {
    if registry.is_null() {
        return false;
    }
    (*registry).register(start, end, source_fd, file_offset, flags)
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_unregister(
    registry: *mut CodeRegistry,
    start: usize,
    end: usize,
) -> bool {
    if registry.is_null() {
        return false;
    }
    (*registry).unregister(start, end)
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_clear(registry: *mut CodeRegistry) {
    if !registry.is_null() {
        (*registry).clear();
    }
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
/// `out_region` may be null.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_lookup(
    registry: *const CodeRegistry,
    pc: usize,
    out_region: *mut InterpretedCodeRegion,
) -> bool {
    if registry.is_null() {
        return false;
    }
    let Some(region) = (*registry).lookup_lock_free(pc) else {
        return false;
    };
    if !out_region.is_null() {
        *out_region = region;
    }
    true
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_epoch(registry: *const CodeRegistry) -> u64 {
    if registry.is_null() {
        return 0;
    }
    (*registry).current_epoch()
}

/// # Safety
/// `registry` must be a valid pointer returned by `hm_rust_code_registry_new`.
#[no_mangle]
pub unsafe extern "C" fn hm_rust_code_registry_count(registry: *const CodeRegistry) -> usize {
    if registry.is_null() {
        return 0;
    }
    (*registry).count()
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn register_lookup_unregister_and_overlap_rejection() {
        let reg = CodeRegistry::new();
        assert_eq!(reg.count(), 0);
        assert_eq!(reg.current_epoch(), 1);

        assert!(reg.register(0x2000, 0x3000, 5, 0x100, 1));
        assert!(reg.register(0x1000, 0x1800, 6, 0x200, 2));
        assert!(!reg.register(0x1400, 0x2400, 7, 0, 0)); // overlap
        assert!(!reg.register(0x1001, 0x1008, 7, 0, 0)); // unaligned
        assert_eq!(reg.count(), 2);

        let hit = reg.lookup_lock_free(0x17fc).expect("hit first region");
        assert_eq!(hit.start, 0x1000);
        assert_eq!(hit.source_fd, 6);
        assert!(reg.lookup_lock_free(0x1800).is_none());
        assert_eq!(reg.lookup_lock_free(0x2000).unwrap().end, 0x3000);

        assert!(reg.unregister(0x1000, 0x1800));
        assert!(!reg.unregister(0x1000, 0x1800));
        assert_eq!(reg.count(), 1);

        reg.clear();
        assert_eq!(reg.count(), 0);
        assert!(reg.lookup_lock_free(0x2000).is_none());
    }
}

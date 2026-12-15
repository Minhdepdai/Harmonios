//! Per-PID glass/blur descriptor registry.
//!
//! Replaces C++'s host-process-global `gGlassTable[256]` / `gGlassOccluderTopY`
//! / `gGlassTargetWidth` globals, which previously suffered from cross-process
//! ID wraparound and occluder clobbering between `SpringBoard`, `Preferences`,
//! and `ControlCenter`.

/// C-ABI descriptor for a glass overlay region (kept for FFI ABI compatibility).
#[repr(C)]
#[derive(Clone, Copy, Debug)]
pub struct HmGlassDescriptor {
    pub x: f32,
    pub y: f32,
    pub width: f32,
    pub height: f32,
    pub corner_radius: f32,
    pub kind: u32,
    pub dark_mode: u32,
    pub flags: u32,
    pub tint_r: f32,
    pub tint_g: f32,
    pub tint_b: f32,
    pub tint_a: f32,
}
use std::collections::HashMap;
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Mutex, OnceLock};

const MAX_GLASS_IDS: usize = 254;

struct GlassRegistry {
    /// Global sentinel ID (1..=254) -> `(owner_pid, descriptor)`.
    /// Sentinel IDs are encoded in 1-byte pixel tags by `GetGlassSentinelImage(id)`,
    /// so we track owner PID per slot and reclaim slots cleanly on `clear_pid(pid)`.
    slots: [Option<(u32, HmGlassDescriptor)>; MAX_GLASS_IDS + 1],
    next_id: u8,
    /// Per-PID occluder top Y (e.g. keyboard/sheet top edge).
    occluder_top_y: HashMap<u32, f32>,
    /// Active foreground PID whose occluder applies to screen-space glass.
    active_pid: u32,
}

impl GlassRegistry {
    fn new() -> Self {
        Self {
            slots: [None; MAX_GLASS_IDS + 1],
            next_id: 1,
            occluder_top_y: HashMap::new(),
            active_pid: 0,
        }
    }

    fn alloc_or_update(&mut self, pid: u32, existing_id: u8, desc: HmGlassDescriptor) -> (u8, bool) {
        // Reuse existing ID only if it still belongs to `pid`.
        if existing_id >= 1 && (existing_id as usize) <= MAX_GLASS_IDS {
            if let Some((owner, prev)) = self.slots[existing_id as usize] {
                if owner == pid {
                    let changed = !desc_approx_eq(&prev, &desc);
                    self.slots[existing_id as usize] = Some((pid, desc));
                    return (existing_id, changed);
                }
            }
        }
        // Find a free slot first so we never clobber another live process's active glass.
        for offset in 0..MAX_GLASS_IDS {
            let candidate = (((self.next_id as usize - 1) + offset) % MAX_GLASS_IDS) + 1;
            if self.slots[candidate].is_none() {
                self.slots[candidate] = Some((pid, desc));
                self.next_id = ((candidate % MAX_GLASS_IDS) + 1) as u8;
                return (candidate as u8, true);
            }
        }
        // Fallback: recycle the oldest slot belonging to `pid` (never steal another PID's slot).
        for offset in 0..MAX_GLASS_IDS {
            let candidate = (((self.next_id as usize - 1) + offset) % MAX_GLASS_IDS) + 1;
            if let Some((owner, _)) = self.slots[candidate] {
                if owner == pid {
                    self.slots[candidate] = Some((pid, desc));
                    self.next_id = ((candidate % MAX_GLASS_IDS) + 1) as u8;
                    return (candidate as u8, true);
                }
            }
        }
        (0, false)
    }

    fn get(&self, id: u8) -> Option<(u32, HmGlassDescriptor)> {
        if id == 0 || (id as usize) > MAX_GLASS_IDS {
            return None;
        }
        self.slots[id as usize]
    }

    fn clear_pid(&mut self, pid: u32) -> usize {
        let mut cleared = 0usize;
        for slot in &mut self.slots[1..] {
            if let Some((owner, _)) = *slot {
                if owner == pid {
                    *slot = None;
                    cleared += 1;
                }
            }
        }
        self.occluder_top_y.remove(&pid);
        if self.active_pid == pid {
            self.active_pid = 0;
        }
        cleared
    }

    fn has_any(&self) -> bool {
        self.slots[1..].iter().any(Option::is_some)
    }

    fn occluder_for(&self, pid: u32) -> f32 {
        self.occluder_top_y
            .get(&pid)
            .copied()
            .or_else(|| self.occluder_top_y.get(&self.active_pid).copied())
            .unwrap_or(0.0)
    }
}

fn desc_approx_eq(a: &HmGlassDescriptor, b: &HmGlassDescriptor) -> bool {
    (a.x - b.x).abs() <= 0.5
        && (a.y - b.y).abs() <= 0.5
        && (a.width - b.width).abs() <= 0.5
        && (a.height - b.height).abs() <= 0.5
        && (a.corner_radius - b.corner_radius).abs() <= 0.5
        && a.kind == b.kind
        && a.dark_mode == b.dark_mode
        && a.flags == b.flags
        && (a.tint_r - b.tint_r).abs() <= 0.005
        && (a.tint_g - b.tint_g).abs() <= 0.005
        && (a.tint_b - b.tint_b).abs() <= 0.005
        && (a.tint_a - b.tint_a).abs() <= 0.005
}

static REGISTRY: OnceLock<Mutex<GlassRegistry>> = OnceLock::new();
static ANY_REGISTERED: AtomicBool = AtomicBool::new(false);
static DIRTY_FLAG: AtomicBool = AtomicBool::new(false);
static FRAME_EPOCH: AtomicU64 = AtomicU64::new(1);
static TARGET_WIDTH: AtomicU32 = AtomicU32::new(0);
static TARGET_HEIGHT: AtomicU32 = AtomicU32::new(0);

fn registry() -> &'static Mutex<GlassRegistry> {
    REGISTRY.get_or_init(|| Mutex::new(GlassRegistry::new()))
}

pub fn alloc_or_update(pid: u32, existing_id: u8, desc: HmGlassDescriptor) -> u8 {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    let (id, changed) = reg.alloc_or_update(pid, existing_id, desc);
    if id != 0 {
        ANY_REGISTERED.store(true, Ordering::Release);
        if changed {
            DIRTY_FLAG.store(true, Ordering::Release);
        }
    }
    id
}

pub fn lookup(id: u8) -> Option<(u32, HmGlassDescriptor)> {
    if !ANY_REGISTERED.load(Ordering::Acquire) {
        return None;
    }
    registry().lock().unwrap_or_else(|e| e.into_inner()).get(id)
}

pub fn clear_pid(pid: u32) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if reg.clear_pid(pid) > 0 {
        ANY_REGISTERED.store(reg.has_any(), Ordering::Release);
        DIRTY_FLAG.store(true, Ordering::Release);
    }
}

pub fn set_occluder_top_y(pid: u32, top_y: f32) {
    let mut reg = registry().lock().unwrap_or_else(|e| e.into_inner());
    if top_y > 0.0 {
        reg.occluder_top_y.insert(pid, top_y);
        reg.active_pid = pid;
    } else {
        reg.occluder_top_y.remove(&pid);
    }
}

pub fn occluder_top_y(pid: u32) -> f32 {
    registry()
        .lock()
        .unwrap_or_else(|e| e.into_inner())
        .occluder_for(pid)
}

pub fn has_any() -> bool {
    ANY_REGISTERED.load(Ordering::Acquire)
}

pub fn take_dirty() -> bool {
    DIRTY_FLAG.swap(false, Ordering::AcqRel)
}

pub fn next_frame_epoch() -> u64 {
    FRAME_EPOCH.fetch_add(1, Ordering::Relaxed) + 1
}

pub fn current_frame_epoch() -> u64 {
    FRAME_EPOCH.load(Ordering::Relaxed)
}

pub fn set_screen_target_size(width: u32, height: u32) {
    if width >= 300 && height >= 300 {
        TARGET_WIDTH.store(width, Ordering::Relaxed);
        TARGET_HEIGHT.store(height, Ordering::Relaxed);
    }
}

pub fn screen_target_size() -> (u32, u32) {
    (
        TARGET_WIDTH.load(Ordering::Relaxed),
        TARGET_HEIGHT.load(Ordering::Relaxed),
    )
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_glass_alloc_or_update(
    pid: u32,
    existing_id: u8,
    desc: *const HmGlassDescriptor,
) -> u8 {
    if desc.is_null() {
        return 0;
    }
    alloc_or_update(pid, existing_id, unsafe { *desc })
}

#[no_mangle]
pub extern "C" fn hm_gpu_glass_clear_pid(pid: u32) {
    clear_pid(pid);
}

#[no_mangle]
pub extern "C" fn hm_gpu_glass_set_occluder_top_y(pid: u32, top_y: f32) {
    set_occluder_top_y(pid, top_y);
}

#[no_mangle]
pub extern "C" fn hm_gpu_glass_has_any() -> bool {
    has_any()
}

#[no_mangle]
pub extern "C" fn hm_gpu_glass_take_dirty() -> bool {
    take_dirty()
}

#[no_mangle]
pub unsafe extern "C" fn hm_gpu_glass_get_target_size(out_w: *mut u32, out_h: *mut u32) {
    let (w, h) = screen_target_size();
    if !out_w.is_null() {
        unsafe { *out_w = w };
    }
    if !out_h.is_null() {
        unsafe { *out_h = h };
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_desc(x: f32, y: f32) -> HmGlassDescriptor {
        HmGlassDescriptor {
            x,
            y,
            width: 200.0,
            height: 64.0,
            corner_radius: 32.0,
            kind: 0,
            dark_mode: 0,
            flags: 0,
            tint_r: 1.0,
            tint_g: 1.0,
            tint_b: 1.0,
            tint_a: 0.25,
        }
    }

    #[test]
    fn per_pid_isolation_prevents_clobbering() {
        let mut reg = GlassRegistry::new();
        let (id_sb, _) = reg.alloc_or_update(25, 0, sample_desc(10.0, 20.0));
        let (id_pref, _) = reg.alloc_or_update(148, id_sb, sample_desc(84.0, 2484.0));
        // PID 148 passing PID 25's ID must get a fresh slot, never overwrite PID 25.
        assert_ne!(id_sb, id_pref);
        assert_eq!(reg.get(id_sb).unwrap().0, 25);
        assert_eq!(reg.get(id_pref).unwrap().0, 148);

        // Clearing PID 148 leaves PID 25 intact.
        assert_eq!(reg.clear_pid(148), 1);
        assert!(reg.get(id_pref).is_none());
        assert!(reg.get(id_sb).is_some());
    }
}

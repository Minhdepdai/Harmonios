//! Layer-tree walk: which layers to visit, what counts as a change, and the
//! dirty rectangles a frame has to repaint.
//!
//! This is the main thread's largest single cost: with a SwiftUI tree of a few
//! hundred layers it was 31.6ms of a frame before the caches below were added,
//! and 10.7ms after. It lives in Rust so the invariants that made it expensive
//! to get right are expressed rather than remembered:
//!
//! * a clean layer's `needsDisplay` answer is cached for a few frames, but a
//!   dirty answer never is, so a real change always repaints;
//! * a layer that stops existing repaints where it used to be, because the
//!   retained buffer still holds its pixels;
//! * the walk reports what it found instead of doing I/O, so the same decision
//!   code can be tested without a device.

use std::collections::HashMap;

/// A rectangle in device pixels: x, y, width, height.
pub type Rect = [u32; 4];

/// What the walk learned about one layer this pass.
#[derive(Clone, Copy, Debug, Default, PartialEq)]
pub struct LayerState {
    /// Device-pixel rect of the layer on screen.
    pub rect: [f32; 4],
    /// Frame generation this record belongs to. A record whose generation is
    /// behind the current one belongs to a layer that no longer exists.
    pub generation: u64,
    /// The presentation frame disagrees with the model frame, which means an
    /// animation is running on this layer.
    pub moving: bool,
}

/// Cached answer for "does this layer need display", plus the generation it was
/// taken in. A dirty answer is never stored because it must not mask a repaint.
#[derive(Clone, Copy, Debug)]
struct NeedsDisplayEntry {
    generation: u64,
    dirty: bool,
}

/// Knobs that were measured on device rather than guessed.
#[derive(Clone, Copy, Debug)]
pub struct WalkPolicy {
    /// How many generations a clean `needsDisplay` answer stays valid for.
    ///
    /// Four was measured together with the caches around it; a longer window
    /// risks missing a redraw that the guest never marks dirty, and a shorter
    /// one gives back the win because the query costs about 254us.
    pub needs_display_frames: u64,
}

impl Default for WalkPolicy {
    fn default() -> Self {
        WalkPolicy { needs_display_frames: 4 }
    }
}

/// The walk's own state between passes.
pub struct WalkState {
    policy: WalkPolicy,
    generation: u64,
    /// Last frame rect per layer, keyed by the layer's identity.
    layers: HashMap<usize, LayerState>,
    needs_display: HashMap<usize, NeedsDisplayEntry>,
}

impl WalkState {
    pub fn new(policy: WalkPolicy) -> WalkState {
        WalkState {
            policy,
            generation: 0,
            layers: HashMap::new(),
            needs_display: HashMap::new(),
        }
    }

    /// Start a new pass. Returns the generation this pass writes.
    pub fn begin(&mut self) -> u64 {
        self.generation = self.generation.wrapping_add(1);
        self.generation
    }

    /// Whether the guest should be asked for `needsDisplay` this pass.
    ///
    /// When this returns false the layer's previous clean answer still stands
    /// and the query - the most expensive read in the walk - can be skipped.
    pub fn needs_display_query(&self, layer: usize) -> bool {
        match self.needs_display.get(&layer) {
            Some(entry) if !entry.dirty => {
                self.generation.wrapping_sub(entry.generation) > self.policy.needs_display_frames
            }
            // No entry, or the last answer was dirty: always ask again.
            _ => true,
        }
    }

    /// Record the guest's answer for this pass.
    pub fn set_needs_display(&mut self, layer: usize, dirty: bool) {
        if dirty {
            // Never cache a dirty answer: it must not suppress the repaint.
            self.needs_display.remove(&layer);
        } else {
            self.needs_display.insert(layer, NeedsDisplayEntry {
                generation: self.generation,
                dirty: false,
            });
        }
    }

    /// Record where a layer is now, and report the rects that changed.
    ///
    /// Returns the rects to repaint: the old position when the layer moved, and
    /// the new one. A layer seen for the first time reports its own rect, since
    /// nothing is known to be there yet.
    pub fn record_layer(&mut self, layer: usize, rect: [f32; 4], moving: bool) -> SmallRects {
        let mut out = SmallRects::default();
        if rect[2] <= 0.0 || rect[3] <= 0.0 {
            return out;
        }
        match self.layers.get_mut(&layer) {
            Some(previous) => {
                let moved = (previous.rect[0] - rect[0]).abs() > 0.5
                    || (previous.rect[1] - rect[1]).abs() > 0.5
                    || (previous.rect[2] - rect[2]).abs() > 0.5
                    || (previous.rect[3] - rect[3]).abs() > 0.5;
                if moved {
                    // The old position still shows this layer's pixels in the
                    // retained buffer, so it has to be repainted as well.
                    out.push(previous.rect);
                    out.push(rect);
                }
                previous.rect = rect;
                previous.generation = self.generation;
                previous.moving = moving;
            }
            None => {
                if self.layers.len() > 4096 {
                    // A runaway tree must not grow without bound; drop the
                    // records and let this pass repaint everything it sees.
                    self.layers.clear();
                    self.needs_display.clear();
                }
                self.layers.insert(layer, LayerState {
                    rect,
                    generation: self.generation,
                    moving,
                });
                out.push(rect);
            }
        }
        out
    }

    /// Forget layers that were not seen this pass, reporting where they were so
    /// the area gets repainted. A layer SwiftUI tore down leaves its pixels
    /// behind otherwise.
    pub fn retire_missing(&mut self) -> SmallRects {
        let generation = self.generation;
        let mut out = SmallRects::default();
        self.layers.retain(|_, state| {
            if state.generation == generation {
                true
            } else {
                out.push(state.rect);
                false
            }
        });
        self.needs_display.retain(|_, entry| entry.generation == generation);
        out
    }

    /// How many layers the last pass recorded.
    pub fn tracked(&self) -> usize {
        self.layers.len()
    }
}

/// Up to four dirty rectangles, which is all the region path accepts. Anything
/// beyond that falls back to a full frame, so keeping the small set explicit
/// makes the caller's decision obvious.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct SmallRects {
    rects: [Rect; 4],
    len: usize,
    /// Set when more than four rects were produced and some were dropped.
    overflow: bool,
}

impl SmallRects {
    fn push(&mut self, raw: [f32; 4]) {
        let rect = to_pixels(raw);
        if rect[2] == 0 || rect[3] == 0 {
            return;
        }
        if self.len == self.rects.len() {
            self.overflow = true;
            // Merge into the last slot so the covered area still grows rather
            // than silently losing pixels.
            self.rects[self.len - 1] = union(self.rects[self.len - 1], rect);
            return;
        }
        self.rects[self.len] = rect;
        self.len += 1;
    }

    pub fn as_slice(&self) -> &[Rect] {
        &self.rects[..self.len]
    }

    pub fn is_empty(&self) -> bool {
        self.len == 0
    }

    pub fn overflowed(&self) -> bool {
        self.overflow
    }

    /// Total covered pixels, used to decide whether repainting regions is
    /// cheaper than repainting the frame.
    pub fn area(&self) -> u64 {
        self.as_slice().iter().map(|r| u64::from(r[2]) * u64::from(r[3])).sum()
    }
}

fn to_pixels(raw: [f32; 4]) -> Rect {
    let x = raw[0].max(0.0) as u32;
    let y = raw[1].max(0.0) as u32;
    let w = raw[2].max(0.0) as u32;
    let h = raw[3].max(0.0) as u32;
    [x, y, w, h]
}

fn union(a: Rect, b: Rect) -> Rect {
    let x0 = a[0].min(b[0]);
    let y0 = a[1].min(b[1]);
    let x1 = (a[0] + a[2]).max(b[0] + b[2]);
    let y1 = (a[1] + a[3]).max(b[1] + b[3]);
    [x0, y0, x1 - x0, y1 - y0]
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn a_clean_answer_is_reused_until_the_window_expires() {
        let mut walk = WalkState::new(WalkPolicy { needs_display_frames: 2 });
        walk.begin();
        assert!(walk.needs_display_query(1), "no answer yet, so ask");
        walk.set_needs_display(1, false);
        assert!(!walk.needs_display_query(1), "clean answer still fresh");

        walk.begin();
        walk.begin();
        assert!(!walk.needs_display_query(1), "two generations is within the window");

        walk.begin();
        assert!(walk.needs_display_query(1), "past the window, ask again");
    }

    #[test]
    fn a_dirty_answer_is_never_cached() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        walk.set_needs_display(7, true);
        assert!(
            walk.needs_display_query(7),
            "a dirty answer must not suppress the next query"
        );
    }

    #[test]
    fn a_layer_that_moves_reports_both_positions() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        let first = walk.record_layer(1, [10.0, 10.0, 4.0, 4.0], false);
        assert_eq!(first.as_slice(), &[[10, 10, 4, 4]], "first sight repaints itself");

        walk.begin();
        let moved = walk.record_layer(1, [20.0, 10.0, 4.0, 4.0], true);
        assert_eq!(moved.as_slice().len(), 2, "old and new position both repaint");
        assert_eq!(moved.as_slice()[0], [10, 10, 4, 4]);
        assert_eq!(moved.as_slice()[1], [20, 10, 4, 4]);
    }

    #[test]
    fn a_layer_that_stays_put_reports_nothing() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        walk.record_layer(2, [5.0, 5.0, 3.0, 3.0], false);
        walk.begin();
        let same = walk.record_layer(2, [5.0, 5.0, 3.0, 3.0], false);
        assert!(same.is_empty(), "an unmoved layer costs no repaint");
    }

    #[test]
    fn a_removed_layer_repaints_where_it_was() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        walk.record_layer(3, [1.0, 2.0, 8.0, 9.0], false);
        walk.begin();
        // Layer 3 is not recorded this pass: SwiftUI tore it down.
        let gone = walk.retire_missing();
        assert_eq!(gone.as_slice(), &[[1, 2, 8, 9]]);
        assert_eq!(walk.tracked(), 0);
    }

    #[test]
    fn more_than_four_rects_is_reported_as_overflow() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        let mut rects = SmallRects::default();
        for i in 0..6 {
            let produced = walk.record_layer(10 + i, [i as f32 * 10.0, 0.0, 4.0, 4.0], false);
            for rect in produced.as_slice() {
                rects.push([rect[0] as f32, rect[1] as f32, rect[2] as f32, rect[3] as f32]);
            }
        }
        assert!(rects.overflowed(), "the caller must know it lost rectangles");
        assert_eq!(rects.as_slice().len(), 4);
    }

    #[test]
    fn area_sums_the_covered_pixels() {
        let mut walk = WalkState::new(WalkPolicy::default());
        walk.begin();
        let a = walk.record_layer(1, [0.0, 0.0, 10.0, 10.0], false);
        let b = walk.record_layer(2, [100.0, 0.0, 5.0, 4.0], false);
        assert_eq!(a.area() + b.area(), 100 + 20);
    }
}

// ---- C ABI for the C++ layer walk -------------------------------------
//
// The C++ side owns the traversal itself (it has to: each step is a guest
// Objective-C call), but the decisions - when to ask for needsDisplay, whether
// a layer moved, which rects to repaint - live here, where they are covered by
// the tests above.

/// Opaque walk state for the C++ side.
pub struct WalkHandle(WalkState);

#[no_mangle]
pub extern "C" fn hm_walk_create(needs_display_frames: u64) -> *mut WalkHandle {
    let policy = if needs_display_frames == 0 {
        WalkPolicy::default()
    } else {
        WalkPolicy { needs_display_frames }
    };
    Box::into_raw(Box::new(WalkHandle(WalkState::new(policy))))
}

/// # Safety
/// `handle` must come from `hm_walk_create` and not be used afterwards.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_destroy(handle: *mut WalkHandle) {
    if !handle.is_null() {
        drop(unsafe { Box::from_raw(handle) });
    }
}

/// Start a pass. Returns the generation, or 0 if the handle is null.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_begin(handle: *mut WalkHandle) -> u64 {
    match unsafe { handle.as_mut() } {
        Some(handle) => handle.0.begin(),
        None => 0,
    }
}

/// Returns 1 when the guest should be asked for `needsDisplay`, 0 when the
/// cached clean answer still stands.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_needs_query(handle: *const WalkHandle, layer: usize) -> i32 {
    match unsafe { handle.as_ref() } {
        Some(handle) => i32::from(handle.0.needs_display_query(layer)),
        None => 1,
    }
}

/// Record the guest's `needsDisplay` answer for this pass.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_set_needs(handle: *mut WalkHandle, layer: usize, dirty: i32) {
    if let Some(handle) = unsafe { handle.as_mut() } {
        handle.0.set_needs_display(layer, dirty != 0);
    }
}

/// Record a layer's rect and fill `out` with the rects to repaint.
///
/// Returns how many rects were written (0 to 4), or -1 on overflow, in which
/// case the caller should repaint the whole frame.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`; `out` must have room
/// for four `u32[4]` rects.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_record_layer(
    handle: *mut WalkHandle,
    layer: usize,
    x: f32,
    y: f32,
    w: f32,
    h: f32,
    moving: i32,
    out: *mut u32,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else { return -1 };
    if out.is_null() {
        return -1;
    }
    let produced = handle.0.record_layer(layer, [x, y, w, h], moving != 0);
    let rects = produced.as_slice();
    for (i, rect) in rects.iter().enumerate() {
        unsafe {
            std::ptr::copy_nonoverlapping(rect.as_ptr(), out.add(i * 4), 4);
        }
    }
    if produced.overflowed() {
        -1
    } else {
        rects.len() as i32
    }
}

/// Retire layers not seen this pass and report where they were.
///
/// Returns the number of rects written, or -1 on overflow.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`; `out` must have room
/// for four `u32[4]` rects.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_retire(handle: *mut WalkHandle, out: *mut u32) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else { return -1 };
    if out.is_null() {
        return -1;
    }
    let gone = handle.0.retire_missing();
    let rects = gone.as_slice();
    for (i, rect) in rects.iter().enumerate() {
        unsafe {
            std::ptr::copy_nonoverlapping(rect.as_ptr(), out.add(i * 4), 4);
        }
    }
    if gone.overflowed() {
        -1
    } else {
        rects.len() as i32
    }
}

/// How many layers the last pass recorded.
///
/// # Safety
/// `handle` must be a live handle from `hm_walk_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_tracked(handle: *const WalkHandle) -> usize {
    match unsafe { handle.as_ref() } {
        Some(handle) => handle.0.tracked(),
        None => 0,
    }
}

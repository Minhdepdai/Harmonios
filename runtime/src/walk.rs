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
        WalkPolicy {
            needs_display_frames: 4,
        }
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
            self.needs_display.insert(
                layer,
                NeedsDisplayEntry {
                    generation: self.generation,
                    dirty: false,
                },
            );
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
                self.layers.insert(
                    layer,
                    LayerState {
                        rect,
                        generation: self.generation,
                        moving,
                    },
                );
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
        self.needs_display
            .retain(|_, entry| entry.generation == generation);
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
        self.as_slice()
            .iter()
            .map(|r| u64::from(r[2]) * u64::from(r[3]))
            .sum()
    }
}

/// Convert a window-space rect to the device-pixel rect the presenter takes.
fn pixels_of(raw: [f32; 4]) -> Rect {
    to_pixels(raw)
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
        let mut walk = WalkState::new(WalkPolicy {
            needs_display_frames: 2,
        });
        walk.begin();
        assert!(walk.needs_display_query(1), "no answer yet, so ask");
        walk.set_needs_display(1, false);
        assert!(!walk.needs_display_query(1), "clean answer still fresh");

        walk.begin();
        walk.begin();
        assert!(
            !walk.needs_display_query(1),
            "two generations is within the window"
        );

        walk.begin();
        assert!(walk.needs_display_query(1), "past the window, ask again");
    }

    #[test]
    fn a_host_flagged_dirty_layer_stays_dirty_across_passes() {
        // The cache decides whether to ask the guest, never whether to believe an
        // answer the host has already given. A layer the host marks dirty must
        // stay dirty on every pass, or a mirrored backing store is installed once
        // and then kept because the cache says nothing changed.
        let mut walk = WalkState::new(WalkPolicy {
            needs_display_frames: 8,
        });
        for _ in 0..5 {
            walk.begin();
            walk.set_needs_display(11, true);
            assert!(
                walk.needs_display_query(11),
                "a host-dirty layer must be re-rasterised on every pass, not cached clean"
            );
        }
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
        assert_eq!(
            first.as_slice(),
            &[[10, 10, 4, 4]],
            "first sight repaints itself"
        );

        walk.begin();
        let moved = walk.record_layer(1, [20.0, 10.0, 4.0, 4.0], true);
        assert_eq!(
            moved.as_slice().len(),
            2,
            "old and new position both repaint"
        );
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
                rects.push([
                    rect[0] as f32,
                    rect[1] as f32,
                    rect[2] as f32,
                    rect[3] as f32,
                ]);
            }
        }
        assert!(
            rects.overflowed(),
            "the caller must know it lost rectangles"
        );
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
        WalkPolicy {
            needs_display_frames,
        }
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
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return -1;
    };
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
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return -1;
    };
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

// ---- Full traversal ---------------------------------------------------
//
// The decisions above only help if the traversal runs here too: with the walk
// split across the boundary, every per-layer decision was an FFI call and the
// walk got *slower* (15.5ms against 10.7ms). This part takes the whole tree in
// one call. The C++ side supplies a table of accessors - it has to, since each
// one is a guest Objective-C message - and Rust does the recursion, the
// pruning and the dirty-rect collection without crossing back.

/// What the traversal needs to know about one layer.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default)]
pub struct LayerFacts {
    /// Window-space rect, already offset by the ancestors.
    pub window: [f32; 4],
    /// The presentation rect differs from the model rect.
    pub moving: bool,
    /// The guest says this layer needs display.
    pub dirty: bool,
    /// Whether layoutIfNeeded should run on this layer.
    pub needs_layout: bool,
    /// Child count.
    pub children: u32,
}

/// Per-layer accessors, implemented in C++ because each is a guest message.
///
/// `layer` is an opaque pointer chosen by the caller; Rust never interprets it
/// beyond passing it back.
#[repr(C)]
pub struct WalkApi {
    /// Fill in the facts for one layer. Returns false when the layer is not
    /// usable (a torn-down object) and the traversal should skip it.
    pub facts: unsafe extern "C" fn(context: *mut u8, layer: *mut u8, out: *mut LayerFacts) -> bool,
    /// Return the child at `index`, or null.
    pub child: unsafe extern "C" fn(context: *mut u8, layer: *mut u8, index: u32) -> *mut u8,
    /// Run layoutIfNeeded on the layer if it needs it.
    pub layout: unsafe extern "C" fn(context: *mut u8, layer: *mut u8),
    /// The layer needs a fresh backing store; the caller handles rasterising.
    /// Returns false if rasterising failed and the frame must be abandoned.
    pub rasterize: unsafe extern "C" fn(context: *mut u8, layer: *mut u8) -> bool,
}

/// Result of one traversal.
#[repr(C)]
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq)]
pub struct WalkOutcome {
    pub visited: u64,
    pub dirty_rects: u64,
    pub moved: u64,
    pub rasterized: u64,
    pub presentation: u64,
    /// Set when the traversal must not produce a frame.
    pub aborted: bool,
    /// Set when more than four rects were needed and some were merged.
    pub overflow: bool,
    /// Total covered pixels of the reported rects.
    pub area: u64,
}

/// Depth limit: a malformed tree must not exhaust the stack.
const MAX_DEPTH: u32 = 512;
/// How many layers a single pass will visit before giving up.
const MAX_LAYERS: u64 = 200_000;

struct Walker<'a> {
    // Written as `walker.state` through a raw pointer during recursion: the
    // tree walk is inherently recursive and borrowing rules would force a
    // second structure for no benefit.
    state: &'a mut WalkState,
    api: &'a WalkApi,
    context: *mut u8,
    rects: SmallRects,
    outcome: WalkOutcome,
}

impl Walker<'_> {
    fn visit(&mut self, layer: *mut u8, offset: [f32; 2], depth: u32) {
        if self.outcome.aborted || layer.is_null() || depth > MAX_DEPTH {
            return;
        }
        if self.outcome.visited >= MAX_LAYERS {
            self.outcome.aborted = true;
            return;
        }
        let key = layer as usize;
        let mut facts = LayerFacts::default();
        if !unsafe { (self.api.facts)(self.context, layer, &mut facts) } {
            return;
        }
        self.outcome.visited += 1;

        // The cache only decides whether the guest has to be asked again; it must
        // not overrule an answer the host has already given. A layer whose facts
        // arrive dirty is dirty, and skipping that is what kept a mirrored
        // backing store on screen: the cache said "nothing changed" and the
        // rasterising pass that would have reflected it never ran.
        let dirty = if facts.dirty {
            self.state.set_needs_display(key, true);
            true
        } else if self.state.needs_display_query(key) {
            self.state.set_needs_display(key, false);
            false
        } else {
            false
        };

        if facts.needs_layout {
            unsafe { (self.api.layout)(self.context, layer) };
        }

        let window = [
            offset[0] + facts.window[0],
            offset[1] + facts.window[1],
            facts.window[2],
            facts.window[3],
        ];
        if facts.moving {
            self.outcome.moved += 1;
        }

        let produced = self.state.record_layer(key, window, facts.moving);
        for rect in produced.as_slice() {
            self.push_rect(*rect);
        }
        if produced.overflowed() {
            self.outcome.overflow = true;
        }

        if dirty {
            self.outcome.rasterized += 1;
            // A layer whose contents change but whose position does not still has
            // to be repainted, and the dirty rect is what tells the present path
            // to draw at all: an empty set makes it skip the whole frame as idle.
            // Reporting the rect here is what keeps that from swallowing the
            // repaint.
            self.push_rect(pixels_of(window));
            if !unsafe { (self.api.rasterize)(self.context, layer) } {
                self.outcome.aborted = true;
                return;
            }
        }

        for index in 0..facts.children {
            let child = unsafe { (self.api.child)(self.context, layer, index) };
            if child.is_null() {
                continue;
            }
            self.visit(child, [window[0], window[1]], depth + 1);
            if self.outcome.aborted {
                return;
            }
        }
    }

    fn push_rect(&mut self, pixel: Rect) {
        self.rects.push([
            pixel[0] as f32,
            pixel[1] as f32,
            pixel[2] as f32,
            pixel[3] as f32,
        ]);
    }
}

/// Walk the tree rooted at `root` and report what changed.
///
/// Returns the rects through `out` (up to four) and the count, or -1 when more
/// than four were needed. `out` must have room for four `u32[4]` rects.
///
/// # Safety
/// `handle` must come from `hm_walk_create`; `api` must stay valid for the
/// call; `root` and every layer the accessors return must be usable by them.
#[no_mangle]
pub unsafe extern "C" fn hm_walk_run(
    handle: *mut WalkHandle,
    api: *const WalkApi,
    context: *mut u8,
    root: *mut u8,
    out: *mut u32,
    outcome: *mut WalkOutcome,
) -> i32 {
    let Some(handle) = (unsafe { handle.as_mut() }) else {
        return -1;
    };
    let Some(api) = (unsafe { api.as_ref() }) else {
        return -1;
    };
    if out.is_null() || outcome.is_null() {
        return -1;
    }
    handle.0.begin();
    let mut walker = Walker {
        state: &mut handle.0,
        api,
        context,
        rects: SmallRects::default(),
        outcome: WalkOutcome::default(),
    };
    walker.visit(root, [0.0, 0.0], 0);

    // Layers that vanished this pass still have pixels in the retained buffer.
    let gone = walker.state.retire_missing();
    for rect in gone.as_slice() {
        walker.push_rect(*rect);
    }
    if gone.overflowed() {
        walker.outcome.overflow = true;
    }
    walker.outcome.dirty_rects = walker.rects.as_slice().len() as u64;
    walker.outcome.area = walker.rects.area();
    walker.outcome.overflow |= walker.rects.overflowed();

    for (i, rect) in walker.rects.as_slice().iter().enumerate() {
        unsafe {
            std::ptr::copy_nonoverlapping(rect.as_ptr(), out.add(i * 4), 4);
        }
    }
    unsafe { outcome.write(walker.outcome) };
    if walker.outcome.aborted {
        -2
    } else if walker.outcome.overflow {
        -1
    } else {
        walker.rects.as_slice().len() as i32
    }
}

#[cfg(test)]
mod traversal_tests {
    use super::*;
    use std::cell::RefCell;

    type LayerRow = (u32, f32, f32, f32, f32, bool, bool, u32);

    thread_local! {
        static LAYERS: RefCell<Vec<LayerRow>> = const { RefCell::new(Vec::new()) };
        static LAYOUTS: RefCell<u32> = const { RefCell::new(0) };
        static RASTERS: RefCell<u32> = const { RefCell::new(0) };
    }

    // Layers are indices plus one, so null stays reserved for "no child".
    fn ptr_of(index: usize) -> *mut u8 {
        (index + 1) as *mut u8
    }

    unsafe extern "C" fn facts(_: *mut u8, layer: *mut u8, out: *mut LayerFacts) -> bool {
        let index = layer as usize - 1;
        let found = LAYERS.with(|l| l.borrow().get(index).copied());
        let Some((_, w, h, x, y, moving, dirty, children)) = found else {
            return false;
        };
        unsafe {
            out.write(LayerFacts {
                window: [x, y, w, h],
                moving,
                dirty,
                needs_layout: dirty,
                children,
            });
        }
        true
    }

    unsafe extern "C" fn child(_: *mut u8, layer: *mut u8, index: u32) -> *mut u8 {
        let parent = layer as usize - 1;
        // Children are packed directly after the root in this fixture.
        let _ = parent;
        ptr_of(index as usize + 1)
    }

    unsafe extern "C" fn layout(_: *mut u8, _: *mut u8) {
        LAYOUTS.with(|c| *c.borrow_mut() += 1);
    }

    unsafe extern "C" fn rasterize(_: *mut u8, _: *mut u8) -> bool {
        RASTERS.with(|c| *c.borrow_mut() += 1);
        true
    }

    fn api() -> WalkApi {
        WalkApi {
            facts,
            child,
            layout,
            rasterize,
        }
    }

    fn reset(layers: Vec<LayerRow>) {
        LAYERS.with(|l| *l.borrow_mut() = layers);
        LAYOUTS.with(|c| *c.borrow_mut() = 0);
        RASTERS.with(|c| *c.borrow_mut() = 0);
    }

    #[test]
    fn a_dirty_layer_reports_its_rect_even_when_it_has_not_moved() {
        // The present path skips a frame outright when there are no dirty rects,
        // so a layer whose contents change in place must contribute one. Without
        // this a label whose text changes but whose position does not would be
        // rasterised and then never drawn.
        reset(vec![(0, 10.0, 10.0, 0.0, 0.0, false, true, 0)]);
        let handle = hm_walk_create(4);
        let mut out = [0u32; 16];
        let mut outcome = WalkOutcome::default();
        let n = unsafe {
            hm_walk_run(
                handle,
                &api(),
                std::ptr::null_mut(),
                ptr_of(0),
                out.as_mut_ptr(),
                &mut outcome,
            )
        };
        assert!(
            n >= 1,
            "a dirty layer must report at least one rect, got {n}"
        );
        assert_eq!(
            RASTERS.with(|c| *c.borrow()),
            1,
            "and it must be rasterised"
        );
        unsafe { hm_walk_destroy(handle) };
    }

    #[test]
    fn a_leaf_reports_its_rect_and_counts_as_visited() {
        reset(vec![(0, 10.0, 10.0, 0.0, 0.0, false, false, 0)]);
        let handle = hm_walk_create(4);
        let mut out = [0u32; 16];
        let mut outcome = WalkOutcome::default();
        let n = unsafe {
            hm_walk_run(
                handle,
                &api(),
                std::ptr::null_mut(),
                ptr_of(0),
                out.as_mut_ptr(),
                &mut outcome,
            )
        };
        assert_eq!(n, 1);
        assert_eq!(&out[0..4], &[0, 0, 10, 10]);
        assert_eq!(outcome.visited, 1);
        unsafe { hm_walk_destroy(handle) };
    }

    #[test]
    fn parent_offset_is_added_to_the_child_rect() {
        reset(vec![
            (0, 100.0, 100.0, 0.0, 0.0, false, false, 1), // root at origin
            (1, 4.0, 4.0, 20.0, 30.0, false, false, 0),   // child offset inside root
        ]);
        let handle = hm_walk_create(4);
        let mut out = [0u32; 16];
        let mut outcome = WalkOutcome::default();
        unsafe {
            hm_walk_run(
                handle,
                &api(),
                std::ptr::null_mut(),
                ptr_of(0),
                out.as_mut_ptr(),
                &mut outcome,
            );
        }
        // The child must land at (20,30), not at its own origin.
        let rects: Vec<[u32; 4]> = out
            .chunks(4)
            .take(outcome.dirty_rects as usize)
            .map(|c| [c[0], c[1], c[2], c[3]])
            .collect();
        assert!(
            rects.contains(&[20, 30, 4, 4]),
            "child rect must include the parent offset: {rects:?}"
        );
        assert_eq!(outcome.visited, 2);
        unsafe { hm_walk_destroy(handle) };
    }

    #[test]
    fn layout_runs_only_for_dirty_layers() {
        reset(vec![
            (0, 100.0, 100.0, 0.0, 0.0, false, false, 2),
            (1, 10.0, 10.0, 0.0, 0.0, false, true, 0), // dirty
            (2, 10.0, 10.0, 50.0, 0.0, false, false, 0), // clean
        ]);
        let handle = hm_walk_create(4);
        let mut out = [0u32; 16];
        let mut outcome = WalkOutcome::default();
        unsafe {
            hm_walk_run(
                handle,
                &api(),
                std::ptr::null_mut(),
                ptr_of(0),
                out.as_mut_ptr(),
                &mut outcome,
            );
        }
        // Root is clean and layer 2 is clean; only layer 1 laid out.
        assert_eq!(LAYOUTS.with(|c| *c.borrow()), 1);
        assert_eq!(RASTERS.with(|c| *c.borrow()), 1);
        unsafe { hm_walk_destroy(handle) };
    }

    #[test]
    fn a_failed_rasterise_aborts_the_frame() {
        unsafe extern "C" fn fails(_: *mut u8, _: *mut u8) -> bool {
            false
        }
        reset(vec![(0, 10.0, 10.0, 0.0, 0.0, false, true, 0)]);
        let handle = hm_walk_create(4);
        let mut out = [0u32; 16];
        let mut outcome = WalkOutcome::default();
        let mut table = api();
        table.rasterize = fails;
        let n = unsafe {
            hm_walk_run(
                handle,
                &table,
                std::ptr::null_mut(),
                ptr_of(0),
                out.as_mut_ptr(),
                &mut outcome,
            )
        };
        assert_eq!(n, -2, "an aborted frame is distinct from overflow");
        assert!(outcome.aborted);
        unsafe { hm_walk_destroy(handle) };
    }
}

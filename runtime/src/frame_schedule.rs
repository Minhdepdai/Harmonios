//! Per-session decisions for the native scene's frame callbacks.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

const TOUCH_REPAINTS: u32 = 180;
const SETTLE_REPAINTS: u32 = 12;

pub struct FrameSchedule {
    remaining: AtomicU32,
    last_walk_had_dirty: AtomicBool,
    last_timer_delivery: AtomicU64,
    frame_requested: AtomicBool,
    idle_dirty_streak: AtomicU32,
    countdown_cuts: AtomicU64,
}

impl Default for FrameSchedule {
    fn default() -> Self {
        Self {
            remaining: AtomicU32::new(0),
            last_walk_had_dirty: AtomicBool::new(true),
            last_timer_delivery: AtomicU64::new(0),
            frame_requested: AtomicBool::new(false),
            idle_dirty_streak: AtomicU32::new(0),
            countdown_cuts: AtomicU64::new(0),
        }
    }
}

impl FrameSchedule {
    fn advance_update(&self) -> Option<u32> {
        self.remaining
            .fetch_update(Relaxed, Relaxed, |remaining| remaining.checked_sub(1))
            .ok()
            .map(|previous| previous - 1)
    }

    fn complete_invalidation(&self) {
        self.frame_requested.store(false, Relaxed);
    }

    fn presentation_bootstrap(&self, bootstrap_frames: u32) -> bool {
        let remaining = self.remaining.load(Relaxed);
        remaining != 0 && TOUCH_REPAINTS - remaining < bootstrap_frames
    }

    fn skip_walk(&self, post_input: bool, geometry_pending: bool, has_painted: bool) -> bool {
        !post_input
            && self.remaining.load(Relaxed) == 0
            && !self.frame_requested.load(Relaxed)
            && !geometry_pending
            && !self.last_walk_had_dirty.load(Relaxed)
            && has_painted
    }

    fn after_walk(
        &self,
        post_input: bool,
        had_dirty: bool,
        timer_deliveries: u64,
        cut_streak: u32,
        idle_skip_allowed: bool,
    ) -> bool {
        let timer_advanced =
            self.last_timer_delivery.swap(timer_deliveries, Relaxed) != timer_deliveries;
        // A producer can request another frame while this walk is running.
        self.complete_invalidation();
        if post_input || had_dirty || timer_advanced {
            self.idle_dirty_streak.store(0, Relaxed);
            if had_dirty {
                // Keep painting while continuous motion (e.g. scroll deceleration
                // or rubber-band bounce) is still producing dirty geometry past
                // the initial post-touch countdown.
                let _ = self.remaining.fetch_update(Relaxed, Relaxed, |remaining| {
                    if remaining < SETTLE_REPAINTS {
                        Some(SETTLE_REPAINTS)
                    } else {
                        None
                    }
                });
            }
        } else {
            let streak = self.idle_dirty_streak.fetch_add(1, Relaxed).wrapping_add(1);
            if streak >= cut_streak && self.remaining.swap(0, Relaxed) != 0 {
                self.complete_invalidation();
                self.countdown_cuts.fetch_add(1, Relaxed);
            }
        }

        let skip =
            idle_skip_allowed && !post_input && !had_dirty && self.remaining.load(Relaxed) == 0;
        if skip {
            self.last_walk_had_dirty.store(false, Relaxed);
        }
        skip
    }

    fn request_invalidation(&self) {
        self.frame_requested.store(true, Relaxed);
    }
}

#[repr(C)]
pub struct FrameScheduleStats {
    countdown_cuts: u64,
    idle_dirty_streak: u32,
}

// Native code keeps the handle alive until its callbacks and workers stop.
// The guest main thread runs scheduling decisions. Host diagnostics may read
// the counters concurrently, as independent relaxed snapshots.

fn ffi_catch<T>(default: T, f: impl FnOnce() -> T) -> T {
    std::panic::catch_unwind(std::panic::AssertUnwindSafe(f)).unwrap_or(default)
}

#[no_mangle]
pub extern "C" fn hm_frame_schedule_create() -> *mut FrameSchedule {
    ffi_catch(std::ptr::null_mut(), || {
        Box::into_raw(Box::new(FrameSchedule::default()))
    })
}

/// # Safety
/// `schedule` must be null or a pointer returned by `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_destroy(schedule: *mut FrameSchedule) {
    if schedule.is_null() {
        return;
    }
    ffi_catch((), || unsafe { drop(Box::from_raw(schedule)) });
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_arm_touch(schedule: *const FrameSchedule) {
    ffi_catch((), || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return;
        };
        schedule.remaining.store(TOUCH_REPAINTS, Relaxed);
        schedule.idle_dirty_streak.store(0, Relaxed);
        schedule.last_walk_had_dirty.store(true, Relaxed);
        schedule.frame_requested.store(true, Relaxed);
    });
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_arm_settle(schedule: *const FrameSchedule) {
    ffi_catch((), || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return;
        };
        schedule.remaining.fetch_max(SETTLE_REPAINTS, Relaxed);
        schedule.idle_dirty_streak.store(0, Relaxed);
        schedule.last_walk_had_dirty.store(true, Relaxed);
        schedule.frame_requested.store(true, Relaxed);
    });
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_remaining(schedule: *const FrameSchedule) -> u32 {
    ffi_catch(0, || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return 0;
        };
        schedule.remaining.load(Relaxed)
    })
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_advance_update(schedule: *const FrameSchedule) -> i32 {
    ffi_catch(-1, || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return -1;
        };
        schedule
            .advance_update()
            .map_or(-1, |remaining| remaining as i32)
    })
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[unsafe(no_mangle)]
pub unsafe extern "C" fn hm_frame_schedule_request(schedule: *const FrameSchedule) {
    ffi_catch((), || {
        if let Some(schedule) = unsafe { schedule.as_ref() } {
            schedule.request_invalidation();
        }
    });
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_presentation_bootstrap(
    schedule: *const FrameSchedule,
    bootstrap_frames: u32,
) -> bool {
    ffi_catch(false, || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return false;
        };
        schedule.presentation_bootstrap(bootstrap_frames)
    })
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_skip_walk(
    schedule: *const FrameSchedule,
    post_input: bool,
    geometry_pending: bool,
    has_painted: bool,
) -> bool {
    ffi_catch(false, || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return false;
        };
        schedule.skip_walk(post_input, geometry_pending, has_painted)
    })
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_after_walk(
    schedule: *const FrameSchedule,
    post_input: bool,
    had_dirty: bool,
    timer_deliveries: u64,
    cut_streak: u32,
    idle_skip_allowed: bool,
) -> bool {
    ffi_catch(false, || {
        let Some(schedule) = (unsafe { schedule.as_ref() }) else {
            return false;
        };
        schedule.after_walk(
            post_input,
            had_dirty,
            timer_deliveries,
            cut_streak,
            idle_skip_allowed,
        )
    })
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_record_walk(
    schedule: *const FrameSchedule,
    had_dirty: bool,
) {
    ffi_catch((), || {
        if let Some(schedule) = unsafe { schedule.as_ref() } {
            schedule.last_walk_had_dirty.store(had_dirty, Relaxed);
        }
    });
}

/// # Safety
/// `schedule` must be null or a valid pointer from `hm_frame_schedule_create`.
#[no_mangle]
pub unsafe extern "C" fn hm_frame_schedule_stats(
    schedule: *const FrameSchedule,
) -> FrameScheduleStats {
    ffi_catch(
        FrameScheduleStats {
            countdown_cuts: 0,
            idle_dirty_streak: 0,
        },
        || {
            let Some(schedule) = (unsafe { schedule.as_ref() }) else {
                return FrameScheduleStats {
                    countdown_cuts: 0,
                    idle_dirty_streak: 0,
                };
            };
            FrameScheduleStats {
                countdown_cuts: schedule.countdown_cuts.load(Relaxed),
                idle_dirty_streak: schedule.idle_dirty_streak.load(Relaxed),
            }
        },
    )
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn zero_is_the_last_paint_of_a_settle_burst() {
        let schedule = FrameSchedule::default();
        assert_eq!(schedule.advance_update(), None);
        unsafe { hm_frame_schedule_arm_settle(&schedule) };
        assert!(!schedule.presentation_bootstrap(2));
        assert_eq!(schedule.advance_update(), Some(SETTLE_REPAINTS - 1));
        for expected in (0..SETTLE_REPAINTS - 1).rev() {
            assert_eq!(schedule.advance_update(), Some(expected));
        }
        assert_eq!(schedule.advance_update(), None);
    }

    #[test]
    fn touch_arms_presentation_bootstrap_and_restarts_the_countdown() {
        let schedule = FrameSchedule::default();
        unsafe { hm_frame_schedule_arm_touch(&schedule) };
        assert!(schedule.presentation_bootstrap(2));
        assert_eq!(schedule.advance_update(), Some(TOUCH_REPAINTS - 1));
        assert!(schedule.presentation_bootstrap(2));
        assert_eq!(schedule.advance_update(), Some(TOUCH_REPAINTS - 2));
        assert!(!schedule.presentation_bootstrap(2));
        unsafe { hm_frame_schedule_arm_touch(&schedule) };
        assert_eq!(schedule.advance_update(), Some(TOUCH_REPAINTS - 1));
    }

    #[test]
    fn idle_cut_requires_consecutive_clean_walks_with_no_timer_or_input() {
        let schedule = FrameSchedule::default();
        unsafe { hm_frame_schedule_arm_touch(&schedule) };
        assert!(!schedule.after_walk(false, false, 0, 2, true));
        assert!(!schedule.after_walk(false, false, 1, 2, true));
        assert!(!schedule.after_walk(false, false, 1, 2, true));
        assert!(!schedule.after_walk(true, false, 1, 2, true));
        assert!(!schedule.after_walk(false, false, 1, 2, true));
        assert!(!schedule.after_walk(false, true, 1, 2, true));
        assert!(!schedule.after_walk(false, false, 1, 2, true));
        assert!(schedule.after_walk(false, false, 1, 2, true));
        assert_eq!(schedule.advance_update(), None);
        assert_eq!(schedule.countdown_cuts.load(Relaxed), 1);
    }

    #[test]
    fn skips_require_a_previous_frame_and_no_pending_work() {
        let schedule = FrameSchedule::default();
        assert!(!schedule.skip_walk(false, false, true));
        schedule.after_walk(false, false, 0, 8, true);
        assert!(schedule.skip_walk(false, false, true));
        assert!(!schedule.after_walk(false, false, 0, 8, false));
        assert!(schedule.after_walk(false, false, 0, 8, true));
        assert!(!schedule.skip_walk(false, false, false));
        assert!(!schedule.skip_walk(true, false, true));
        assert!(!schedule.skip_walk(false, true, true));
        assert!(schedule.skip_walk(false, false, true));
        unsafe { hm_frame_schedule_arm_settle(&schedule) };
        assert!(!schedule.skip_walk(false, false, true));
    }

    #[test]
    fn converged_clean_burst_cancels_a_redundant_invalidation() {
        let schedule = FrameSchedule::default();
        unsafe {
            hm_frame_schedule_arm_touch(&schedule);
            hm_frame_schedule_request(&schedule);
            hm_frame_schedule_after_walk(&schedule, false, false, 0, 1, true);
        }
        assert!(schedule.skip_walk(false, false, true));
    }

    #[test]
    fn new_invalidation_keeps_an_active_burst_alive() {
        let schedule = FrameSchedule::default();
        schedule.request_invalidation();
        schedule.after_walk(false, false, 0, 8, true);
        assert!(schedule.skip_walk(false, false, true));
        schedule.request_invalidation();
        assert!(!schedule.skip_walk(false, false, true));
    }

    #[test]
    fn arm_settle_resets_stale_idle_streak_for_surface_reattach() {
        let schedule = FrameSchedule::default();
        for _ in 0..10 {
            schedule.after_walk(false, false, 0, 8, true);
        }
        assert!(schedule.skip_walk(false, false, true));
        unsafe { hm_frame_schedule_arm_settle(&schedule) };
        assert!(!schedule.skip_walk(false, false, true));
        // First clean walk after arm_settle must not be immediately cut by the old streak.
        assert!(!schedule.after_walk(false, false, 0, 8, true));
        assert_eq!(schedule.remaining.load(Relaxed), SETTLE_REPAINTS);
    }

    #[test]
    fn continuous_dirty_motion_keeps_schedule_alive_past_initial_countdown() {
        let schedule = FrameSchedule::default();
        unsafe { hm_frame_schedule_arm_settle(&schedule) };
        for _ in 0..10 {
            assert!(!schedule.after_walk(false, true, 0, 8, true));
            let _ = schedule.advance_update();
        }
        assert!(schedule.remaining.load(Relaxed) >= SETTLE_REPAINTS - 1);
        // Once motion stops, clean walks cut cleanly to idle.
        for _ in 0..7 {
            assert!(!schedule.after_walk(false, false, 0, 8, true));
        }
        assert!(schedule.after_walk(false, false, 0, 8, true));
        assert_eq!(schedule.remaining.load(Relaxed), 0);
    }

    #[test]
    fn arm_settle_never_shrinks_active_touch_countdown() {
        let schedule = FrameSchedule::default();
        unsafe { hm_frame_schedule_arm_touch(&schedule) };
        assert_eq!(schedule.remaining.load(Relaxed), TOUCH_REPAINTS);
        unsafe { hm_frame_schedule_arm_settle(&schedule) };
        assert_eq!(schedule.remaining.load(Relaxed), TOUCH_REPAINTS);
    }
}

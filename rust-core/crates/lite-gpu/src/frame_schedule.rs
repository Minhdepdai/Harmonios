//! Per-session frame pacing decisions (ported from `Harmonios-standalone-rust`).
//!
//! Avoids burning Maleoon 910 GPU cycles on redundant scene walks when the
//! guest UI is idle, while keeping smooth 180-frame touch and 12-frame settle
//! bursts after input or dirty geometry.

use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering::Relaxed};

pub const TOUCH_REPAINTS: u32 = 180;
pub const SETTLE_REPAINTS: u32 = 12;

#[repr(C)]
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct FrameScheduleStats {
    pub countdown_cuts: u64,
    pub idle_dirty_streak: u32,
}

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
    pub fn arm_touch(&self) {
        self.remaining.store(TOUCH_REPAINTS, Relaxed);
        self.idle_dirty_streak.store(0, Relaxed);
        self.last_walk_had_dirty.store(true, Relaxed);
        self.frame_requested.store(true, Relaxed);
    }

    pub fn arm_settle(&self) {
        self.remaining.fetch_max(SETTLE_REPAINTS, Relaxed);
        self.idle_dirty_streak.store(0, Relaxed);
        self.last_walk_had_dirty.store(true, Relaxed);
        self.frame_requested.store(true, Relaxed);
    }

    pub fn remaining(&self) -> u32 {
        self.remaining.load(Relaxed)
    }

    pub fn advance_update(&self) -> Option<u32> {
        self.remaining
            .try_update(Relaxed, Relaxed, |remaining| remaining.checked_sub(1))
            .ok()
            .map(|previous| previous - 1)
    }

    pub fn complete_invalidation(&self) {
        self.frame_requested.store(false, Relaxed);
    }

    pub fn presentation_bootstrap(&self, bootstrap_frames: u32) -> bool {
        let remaining = self.remaining.load(Relaxed);
        remaining != 0 && TOUCH_REPAINTS - remaining < bootstrap_frames
    }

    pub fn skip_walk(&self, post_input: bool, geometry_pending: bool, has_painted: bool) -> bool {
        !post_input
            && self.remaining.load(Relaxed) == 0
            && !self.frame_requested.load(Relaxed)
            && !geometry_pending
            && !self.last_walk_had_dirty.load(Relaxed)
            && has_painted
    }

    pub fn after_walk(
        &self,
        post_input: bool,
        had_dirty: bool,
        timer_deliveries: u64,
        cut_streak: u32,
        idle_skip_allowed: bool,
    ) -> bool {
        let timer_advanced =
            self.last_timer_delivery.swap(timer_deliveries, Relaxed) != timer_deliveries;
        self.complete_invalidation();
        if post_input || had_dirty || timer_advanced {
            self.idle_dirty_streak.store(0, Relaxed);
            if had_dirty {
                let _ = self.remaining.try_update(Relaxed, Relaxed, |remaining| {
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

    pub fn request_invalidation(&self) {
        self.frame_requested.store(true, Relaxed);
    }

    pub fn stats(&self) -> FrameScheduleStats {
        FrameScheduleStats {
            countdown_cuts: self.countdown_cuts.load(Relaxed),
            idle_dirty_streak: self.idle_dirty_streak.load(Relaxed),
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn arm_touch_and_idle_countdown_cut() {
        let sched = FrameSchedule::default();
        sched.arm_touch();
        assert_eq!(sched.remaining(), TOUCH_REPAINTS);
        assert!(sched.presentation_bootstrap(4));
        assert!(!sched.skip_walk(false, false, true));

        assert_eq!(sched.advance_update(), Some(TOUCH_REPAINTS - 1));
        assert!(!sched.after_walk(false, false, 0, 2, true));
        assert!(sched.after_walk(false, false, 0, 2, true));
        assert_eq!(sched.remaining(), 0);
        assert_eq!(sched.stats().countdown_cuts, 1);
        assert!(sched.skip_walk(false, false, true));

        sched.arm_settle();
        assert_eq!(sched.remaining(), SETTLE_REPAINTS);
        sched.request_invalidation();
        assert!(!sched.skip_walk(false, false, true));
    }
}

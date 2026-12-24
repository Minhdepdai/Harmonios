//! Adaptive background reclaimer using `MADV_DONTNEED` for `CleanFileBacked` 16 KiB pages.

use crate::cache_index::{PageState, PAGE_SIZE};
use crate::pager::{LiteDataPager, PageFlags, PagerError};

/// Default memory budget in MiB before adaptive reclaim triggers.
pub const DEFAULT_BUDGET_MB: usize = 160;

/// Default idle threshold in seconds before a reclaim sweep runs.
pub const DEFAULT_IDLE_SEC: u64 = 6;

/// Configuration for [`BackgroundReclaimer`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ReclaimConfig {
    /// Target resident budget in MiB (default: 160 MiB).
    pub budget_mb: usize,
    /// Minimum idle time in seconds since last pager activity (default: 6 s).
    pub idle_sec: u64,
}

impl Default for ReclaimConfig {
    fn default() -> Self {
        Self {
            budget_mb: DEFAULT_BUDGET_MB,
            idle_sec: DEFAULT_IDLE_SEC,
        }
    }
}

impl ReclaimConfig {
    /// Converts `budget_mb` into a count of 16 KiB pages.
    #[inline]
    pub const fn budget_pages(&self) -> usize {
        (self.budget_mb * 1024 * 1024) / PAGE_SIZE
    }
}

/// Outcome of a single [`BackgroundReclaimer::sweep`] invocation.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct ReclaimReport {
    pub skipped_not_idle: bool,
    pub skipped_within_budget: bool,
    pub resident_pages_before: usize,
    pub pages_reclaimed: usize,
    pub bytes_reclaimed: usize,
    pub advise_calls: usize,
    pub rebased_pages_preserved: usize,
}

/// Abstraction over `madvise(MADV_DONTNEED)` for production Unix mappings and deterministic tests.
pub trait PageAdvisor {
    /// Advises the kernel that `[vm_addr, vm_addr + len)` is no longer needed.
    fn advise_dontneed(&mut self, vm_addr: u64, len: usize) -> Result<(), PagerError>;
}

/// Live OS advisor invoking `madvise(MADV_DONTNEED)` on Unix targets.
#[derive(Debug, Default, Clone, Copy)]
pub struct UnixMadviseAdvisor;

impl PageAdvisor for UnixMadviseAdvisor {
    fn advise_dontneed(&mut self, vm_addr: u64, len: usize) -> Result<(), PagerError> {
        #[cfg(unix)]
        {
            // SAFETY: caller ensures `vm_addr..vm_addr+len` is a valid mapped range.
            unsafe {
                crate::pager::unix_mm::madvise_dontneed(vm_addr as *mut core::ffi::c_void, len)
                    .map_err(PagerError::IoError)
            }
        }
        #[cfg(not(unix))]
        {
            let _ = (vm_addr, len);
            Ok(())
        }
    }
}

/// Test/diagnostic [`PageAdvisor`] that records every `(vm_addr, len)` `MADV_DONTNEED` call.
#[derive(Debug, Default, Clone)]
pub struct RecordingAdvisor {
    pub calls: Vec<(u64, usize)>,
}

impl PageAdvisor for RecordingAdvisor {
    fn advise_dontneed(&mut self, vm_addr: u64, len: usize) -> Result<(), PagerError> {
        self.calls.push((vm_addr, len));
        Ok(())
    }
}

/// Adaptive background reclaimer for [`LiteDataPager`].
///
/// Reclaims [`PageState::CleanFileBacked`] pages via `MADV_DONTNEED` (zero ZRAM compression)
/// when the pager has been idle for at least `idle_sec` and resident pages exceed `budget_mb`.
/// Pages are transitioned to [`PageState::Reclaimed`] so subsequent sweeps never re-advise
/// the same ranges twice.
#[derive(Debug, Clone)]
pub struct BackgroundReclaimer {
    config: ReclaimConfig,
    total_reclaimed_pages: u64,
    total_advise_calls: u64,
}

impl BackgroundReclaimer {
    /// Creates a [`BackgroundReclaimer`] with the provided [`ReclaimConfig`].
    pub const fn new(config: ReclaimConfig) -> Self {
        Self {
            config,
            total_reclaimed_pages: 0,
            total_advise_calls: 0,
        }
    }

    /// Creates a [`BackgroundReclaimer`] with `budget_mb = 160` and `idle_sec = 6`.
    pub const fn with_defaults() -> Self {
        Self::new(ReclaimConfig {
            budget_mb: DEFAULT_BUDGET_MB,
            idle_sec: DEFAULT_IDLE_SEC,
        })
    }

    /// Returns the reclaimer configuration.
    #[inline]
    pub const fn config(&self) -> ReclaimConfig {
        self.config
    }

    /// Total number of 16 KiB pages reclaimed across all sweeps.
    #[inline]
    pub const fn total_reclaimed_pages(&self) -> u64 {
        self.total_reclaimed_pages
    }

    /// Total number of `MADV_DONTNEED` advise calls issued across all sweeps.
    #[inline]
    pub const fn total_advise_calls(&self) -> u64 {
        self.total_advise_calls
    }

    /// Runs an adaptive reclaim sweep at `now_secs`.
    pub fn sweep(
        &mut self,
        pager: &mut LiteDataPager,
        now_secs: u64,
        advisor: &mut dyn PageAdvisor,
    ) -> Result<ReclaimReport, PagerError> {
        if now_secs.saturating_sub(pager.last_activity_secs()) < self.config.idle_sec {
            return Ok(ReclaimReport {
                skipped_not_idle: true,
                ..ReclaimReport::default()
            });
        }

        let mut resident_pages = 0usize;
        let mut rebased_pages = 0usize;
        for mapping in pager.index().mappings() {
            for &state in mapping.page_states() {
                match state {
                    PageState::CleanFileBacked => resident_pages += 1,
                    PageState::RebasedMemfd => {
                        resident_pages += 1;
                        rebased_pages += 1;
                    }
                    PageState::Unloaded | PageState::Reclaimed => {}
                }
            }
        }

        let budget_pages = self.config.budget_pages();
        if resident_pages <= budget_pages {
            return Ok(ReclaimReport {
                skipped_within_budget: true,
                resident_pages_before: resident_pages,
                rebased_pages_preserved: rebased_pages,
                ..ReclaimReport::default()
            });
        }

        let excess_pages = resident_pages - budget_pages;
        let mut pages_reclaimed = 0usize;
        let mut advise_calls = 0usize;

        let mapping_count = pager.index().len();
        for m_idx in 0..mapping_count {
            if pages_reclaimed >= excess_pages {
                break;
            }
            let (vm_start, page_count) = {
                let m = &pager.index().mappings()[m_idx];
                (m.vm_start, m.page_count())
            };

            let mut p = 0usize;
            while p < page_count && pages_reclaimed < excess_pages {
                let is_clean = pager.index().mappings()[m_idx].page_state(p)
                    == Some(PageState::CleanFileBacked);
                if !is_clean {
                    p += 1;
                    continue;
                }

                let run_start = p;
                let max_run = excess_pages - pages_reclaimed;
                while p < page_count
                    && (p - run_start) < max_run
                    && pager.index().mappings()[m_idx].page_state(p)
                        == Some(PageState::CleanFileBacked)
                {
                    p += 1;
                }
                let run_len = p - run_start;
                let run_addr = vm_start + (run_start as u64) * (PAGE_SIZE as u64);
                let run_bytes = run_len * PAGE_SIZE;

                advisor.advise_dontneed(run_addr, run_bytes)?;
                advise_calls += 1;

                {
                    let mapping = &mut pager.index_mut().mappings_mut()[m_idx];
                    for idx in run_start..p {
                        mapping.set_page_state(idx, PageState::Reclaimed);
                    }
                }
                if let Some(flags) = pager.page_flags_mut(m_idx) {
                    for flag in &mut flags[run_start..p] {
                        flag.remove(PageFlags::RESIDENT);
                        flag.insert(PageFlags::RECLAIMED);
                    }
                }

                pages_reclaimed += run_len;
            }
        }

        self.total_reclaimed_pages += pages_reclaimed as u64;
        self.total_advise_calls += advise_calls as u64;

        Ok(ReclaimReport {
            skipped_not_idle: false,
            skipped_within_budget: false,
            resident_pages_before: resident_pages,
            pages_reclaimed,
            bytes_reclaimed: pages_reclaimed * PAGE_SIZE,
            advise_calls,
            rebased_pages_preserved: rebased_pages,
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache_index::{CacheIndex, SegmentMapping};
    use crate::pager::PagerConfig;

    #[test]
    fn adaptive_reclaim_idle_budget_and_no_double_advise() {
        // 16 pages = 256 KiB per cluster; use 1 MiB budget (64 pages) for a compact test.
        let mut index = CacheIndex::new();
        // 80 clean pages (5 clusters of 16) + 16 rebased pages = 96 resident pages total.
        index
            .insert_mapping(SegmentMapping::new(
                0x4000_0000,
                80 * PAGE_SIZE as u64,
                0,
                0x5,
                false,
                "__TEXT",
            ))
            .unwrap();
        index
            .insert_mapping(SegmentMapping::new(
                0x4100_0000,
                16 * PAGE_SIZE as u64,
                0,
                0x3,
                true,
                "__DATA",
            ))
            .unwrap();

        let mut pager = LiteDataPager::new(index, PagerConfig { cluster_pages: 16 }).unwrap();
        for c in 0..5 {
            pager
                .fault_range(0x4000_0000 + (c * 16 * PAGE_SIZE) as u64)
                .unwrap();
        }
        pager.fault_range(0x4100_0000).unwrap();
        pager.set_last_activity_secs(100);

        let mut reclaimer = BackgroundReclaimer::new(ReclaimConfig {
            budget_mb: 1, // 64 pages
            idle_sec: 6,
        });
        let mut advisor = RecordingAdvisor::default();

        // Not idle yet (105 - 100 = 5 < 6).
        let r_early = reclaimer.sweep(&mut pager, 105, &mut advisor).unwrap();
        assert!(r_early.skipped_not_idle);
        assert!(advisor.calls.is_empty());

        // Idle at t=106: 96 resident - 64 budget = 32 clean pages should be reclaimed.
        let r1 = reclaimer.sweep(&mut pager, 106, &mut advisor).unwrap();
        assert!(!r1.skipped_not_idle);
        assert!(!r1.skipped_within_budget);
        assert_eq!(r1.resident_pages_before, 96);
        assert_eq!(r1.pages_reclaimed, 32);
        assert_eq!(r1.bytes_reclaimed, 32 * PAGE_SIZE);
        assert_eq!(r1.advise_calls, 1);
        assert_eq!(r1.rebased_pages_preserved, 16);
        assert_eq!(advisor.calls, vec![(0x4000_0000, 32 * PAGE_SIZE)]);

        // Rebased segment remains untouched.
        assert!(pager.index().mappings()[1]
            .page_states()
            .iter()
            .all(|&s| s == PageState::RebasedMemfd));

        // Second sweep at t=112 with budget_mb=0: should NOT re-advise pages 0..32!
        // Only remaining 48 clean pages (32..80) should be advised.
        let mut reclaimer_zero = BackgroundReclaimer::new(ReclaimConfig {
            budget_mb: 0,
            idle_sec: 6,
        });
        advisor.calls.clear();
        let r2 = reclaimer_zero.sweep(&mut pager, 112, &mut advisor).unwrap();
        assert_eq!(r2.pages_reclaimed, 48);
        assert_eq!(r2.advise_calls, 1);
        assert_eq!(
            advisor.calls,
            vec![(0x4000_0000 + (32 * PAGE_SIZE) as u64, 48 * PAGE_SIZE)]
        );

        // Third sweep: all clean pages are already Reclaimed -> 0 advise calls.
        advisor.calls.clear();
        let r3 = reclaimer_zero.sweep(&mut pager, 120, &mut advisor).unwrap();
        assert_eq!(r3.pages_reclaimed, 0);
        assert_eq!(r3.advise_calls, 0);
        assert!(advisor.calls.is_empty());
    }

    #[test]
    fn refault_clears_reclaimed_state_and_allows_future_reclaim() {
        let mut index = CacheIndex::new();
        index
            .insert_mapping(SegmentMapping::new(
                0x5000_0000,
                16 * PAGE_SIZE as u64,
                0,
                0x5,
                false,
                "__TEXT",
            ))
            .unwrap();

        let mut pager = LiteDataPager::with_default_config(index);
        pager.fault_range(0x5000_0000).unwrap();
        pager.set_last_activity_secs(10);

        let mut reclaimer = BackgroundReclaimer::new(ReclaimConfig {
            budget_mb: 0,
            idle_sec: 6,
        });
        let mut advisor = RecordingAdvisor::default();

        // Reclaim all 16 pages.
        let r1 = reclaimer.sweep(&mut pager, 16, &mut advisor).unwrap();
        assert_eq!(r1.pages_reclaimed, 16);
        assert!(pager.index().mappings()[0]
            .page_states()
            .iter()
            .all(|&s| s == PageState::Reclaimed));
        assert!(pager.page_flags(0).unwrap()[0].contains(PageFlags::RECLAIMED));

        // Re-fault clears Reclaimed -> CleanFileBacked and clears PageFlags::RECLAIMED.
        let refault = pager.fault_range(0x5000_0000).unwrap();
        assert_eq!(refault.pages_faulted, 16);
        assert_eq!(refault.refaulted_pages, 16);
        assert_eq!(refault.state, PageState::CleanFileBacked);
        assert_eq!(pager.stats().refaults_cleared, 16);
        assert!(!pager.page_flags(0).unwrap()[0].contains(PageFlags::RECLAIMED));
        assert!(pager.page_flags(0).unwrap()[0].contains(PageFlags::RESIDENT));

        // Subsequent sweep after idle can reclaim them again.
        pager.set_last_activity_secs(20);
        advisor.calls.clear();
        let r2 = reclaimer.sweep(&mut pager, 26, &mut advisor).unwrap();
        assert_eq!(r2.pages_reclaimed, 16);
        assert_eq!(r2.advise_calls, 1);
    }
}


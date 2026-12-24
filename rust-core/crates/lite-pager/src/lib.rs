//! `lite-pager` — 16 KiB-page `DataPager` and `dyld_shared_cache` / Mach-O segment engine.
//!
//! Designed for Linux/OHOS `mmap` + `memfd` + `MADV_DONTNEED` with zero external dependencies:
//! - [`cache_index`]: `SegmentMapping` and O(log N) `partition_point` (`upper_bound`) lookup,
//!   tracking 16 KiB page states (`Unloaded`, `CleanFileBacked`, `RebasedMemfd`, `Reclaimed`).
//! - [`pager`]: `LiteDataPager` with 16-page (256 KiB) fault clustering, per-mapping
//!   `page_flags`, clean vs rebased fault handling, and `#[cfg(unix)]` `mmap`/`madvise` helpers.
//! - [`reclaim`]: `BackgroundReclaimer` with adaptive reclaim (`budget_mb = 160`, `idle_sec = 6`)
//!   issuing `MADV_DONTNEED` on `CleanFileBacked` pages (zero ZRAM compression) and tracking
//!   `Reclaimed` state so sweeps never re-advise the same ranges twice.

pub mod cache_index;
pub mod dyld_cache;
pub mod macho;
pub mod pager;
pub mod reclaim;

pub use cache_index::{CacheIndex, PageState, SegmentMapping, PAGE_SHIFT, PAGE_SIZE};
#[cfg(unix)]
pub use pager::unix_mm;
pub use pager::{
    BackingStore, FaultOutcome, HotClusterEntry, LiteDataPager, PageFlags, PagerConfig,
    PagerError, PagerStats, SliceBackingStore, DEFAULT_CLUSTER_PAGES,
};
pub use reclaim::{
    BackgroundReclaimer, PageAdvisor, ReclaimConfig, ReclaimReport, RecordingAdvisor,
    UnixMadviseAdvisor, DEFAULT_BUDGET_MB, DEFAULT_IDLE_SEC,
};

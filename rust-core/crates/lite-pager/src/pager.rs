//! 16 KiB-page `LiteDataPager` with fault clustering and `#[cfg(unix)]` `mmap`/`madvise` helpers.

use crate::cache_index::{CacheIndex, PageState, PAGE_SHIFT, PAGE_SIZE};

/// Default fault cluster size: 16 pages (16 * 16 KiB = 256 KiB).
pub const DEFAULT_CLUSTER_PAGES: usize = 16;

/// Configuration for [`LiteDataPager`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct PagerConfig {
    /// Number of 16 KiB pages to fault per cluster (default: 16 = 256 KiB).
    pub cluster_pages: usize,
}

impl Default for PagerConfig {
    fn default() -> Self {
        Self {
            cluster_pages: DEFAULT_CLUSTER_PAGES,
        }
    }
}

/// Per-page bitflags tracked alongside [`PageState`].
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PageFlags(u8);

impl PageFlags {
    pub const NONE: Self = Self(0);
    pub const RESIDENT: Self = Self(1 << 0);
    pub const DIRTY_REBASED: Self = Self(1 << 1);
    pub const RECLAIMED: Self = Self(1 << 2);
    pub const PINNED: Self = Self(1 << 3);

    /// Returns the raw bit representation.
    #[inline]
    pub const fn bits(self) -> u8 {
        self.0
    }

    /// Checks whether all bits in `other` are set in `self`.
    #[inline]
    pub const fn contains(self, other: Self) -> bool {
        (self.0 & other.0) == other.0
    }

    /// Sets all bits in `other`.
    #[inline]
    pub fn insert(&mut self, other: Self) {
        self.0 |= other.0;
    }

    /// Clears all bits in `other`.
    #[inline]
    pub fn remove(&mut self, other: Self) {
        self.0 &= !other.0;
    }
}

/// Errors returned by [`LiteDataPager`] and reclaim operations.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PagerError {
    /// Address is not covered by any [`crate::SegmentMapping`].
    UnmappedAddress(u64),
    /// `cluster_pages` must be at least 1.
    InvalidClusterSize,
    /// Underlying OS or backing-store I/O error (`errno` on Unix).
    IoError(i32),
}

/// Summary of a single `fault_range` call.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct FaultOutcome {
    pub mapping_index: usize,
    pub cluster_start_page: usize,
    pub pages_faulted: usize,
    pub refaulted_pages: usize,
    pub state: PageState,
}

/// Descriptor for a contiguous hot page cluster in `dyld_shared_cache` or a Mach-O segment
/// to be pre-faulted in a single batched pass at app launch.
#[repr(C)]
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct HotClusterEntry {
    pub mapping_idx: u32,
    pub start_page: u32,
    pub page_count: u16,
}

/// Cumulative paging statistics.
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct PagerStats {
    pub total_faults: u64,
    pub clean_pages_faulted: u64,
    pub rebased_pages_faulted: u64,
    pub refaults_cleared: u64,
    pub bytes_read: u64,
}

/// Backing byte source for clean file-backed or rebased segment reads.
pub trait BackingStore {
    /// Reads bytes starting at `offset` into `buf`, returning the number of bytes read.
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, PagerError>;
}

/// In-memory slice-backed [`BackingStore`] useful for embedded caches and unit tests.
#[derive(Debug, Clone, Copy)]
pub struct SliceBackingStore<'a> {
    data: &'a [u8],
}

impl<'a> SliceBackingStore<'a> {
    /// Creates a new [`SliceBackingStore`] over `data`.
    pub const fn new(data: &'a [u8]) -> Self {
        Self { data }
    }
}

impl BackingStore for SliceBackingStore<'_> {
    fn read_at(&self, offset: u64, buf: &mut [u8]) -> Result<usize, PagerError> {
        let start = usize::try_from(offset).unwrap_or(usize::MAX);
        if start >= self.data.len() {
            buf.fill(0);
            return Ok(0);
        }
        let avail = self.data.len() - start;
        let to_copy = avail.min(buf.len());
        buf[..to_copy].copy_from_slice(&self.data[start..start + to_copy]);
        if to_copy < buf.len() {
            buf[to_copy..].fill(0);
        }
        Ok(to_copy)
    }
}

/// 16 KiB-page `DataPager` managing fault clustering and per-mapping `page_flags`.
#[derive(Debug, Clone)]
pub struct LiteDataPager {
    config: PagerConfig,
    index: CacheIndex,
    page_flags: Vec<Vec<PageFlags>>,
    last_activity_secs: u64,
    stats: PagerStats,
}

impl LiteDataPager {
    /// Creates a new [`LiteDataPager`] with the given [`CacheIndex`] and [`PagerConfig`].
    pub fn new(index: CacheIndex, config: PagerConfig) -> Result<Self, PagerError> {
        if config.cluster_pages == 0 {
            return Err(PagerError::InvalidClusterSize);
        }
        let page_flags = index
            .mappings()
            .iter()
            .map(|m| vec![PageFlags::NONE; m.page_count()])
            .collect();
        Ok(Self {
            config,
            index,
            page_flags,
            last_activity_secs: 0,
            stats: PagerStats::default(),
        })
    }

    /// Creates a [`LiteDataPager`] with [`PagerConfig::default`] (`cluster_pages = 16`).
    pub fn with_default_config(index: CacheIndex) -> Self {
        Self::new(index, PagerConfig::default()).expect("default cluster_pages is non-zero")
    }

    /// Returns the pager configuration.
    #[inline]
    pub fn config(&self) -> PagerConfig {
        self.config
    }

    /// Returns a reference to the underlying [`CacheIndex`].
    #[inline]
    pub fn index(&self) -> &CacheIndex {
        &self.index
    }

    /// Returns a mutable reference to the underlying [`CacheIndex`].
    #[inline]
    pub fn index_mut(&mut self) -> &mut CacheIndex {
        &mut self.index
    }

    /// Inserts a [`crate::SegmentMapping`] into the index and allocates its `page_flags` vector.
    pub fn insert_mapping(
        &mut self,
        mapping: crate::cache_index::SegmentMapping,
    ) -> Result<(), &'static str> {
        let vm_start = mapping.vm_start;
        let page_count = mapping.page_count();
        self.index.insert_mapping(mapping)?;
        if let Some(pos) = self.index.find_mapping_index(vm_start, 1) {
            self.page_flags.insert(pos, vec![PageFlags::NONE; page_count]);
        } else {
            self.sync_page_flags();
        }
        Ok(())
    }

    fn sync_page_flags(&mut self) {
        let mappings = self.index.mappings();
        if self.page_flags.len() != mappings.len() {
            self.page_flags = mappings
                .iter()
                .map(|m| vec![PageFlags::NONE; m.page_count()])
                .collect();
        }
    }

    /// Returns cumulative paging statistics.
    #[inline]
    pub fn stats(&self) -> PagerStats {
        self.stats
    }

    /// Returns the per-page flags slice for `mapping_index`.
    #[inline]
    pub fn page_flags(&self, mapping_index: usize) -> Option<&[PageFlags]> {
        self.page_flags.get(mapping_index).map(Vec::as_slice)
    }

    /// Returns the mutable per-page flags slice for `mapping_index`.
    #[inline]
    pub fn page_flags_mut(&mut self, mapping_index: usize) -> Option<&mut [PageFlags]> {
        self.page_flags.get_mut(mapping_index).map(Vec::as_mut_slice)
    }

    /// Returns the timestamp (in seconds) of the last recorded pager activity.
    #[inline]
    pub fn last_activity_secs(&self) -> u64 {
        self.last_activity_secs
    }

    /// Updates the last recorded pager activity timestamp (in seconds).
    #[inline]
    pub fn set_last_activity_secs(&mut self, secs: u64) {
        self.last_activity_secs = secs;
    }

    /// Faults the 16 KiB cluster containing `addr`, updating page states and `page_flags`.
    ///
    /// Clean segments transition `Unloaded | Reclaimed -> CleanFileBacked`; rebased segments
    /// transition `Unloaded | Reclaimed -> RebasedMemfd`. Re-faulting a `Reclaimed` page
    /// clears [`PageFlags::RECLAIMED`] so future reclaim sweeps can consider it again.
    pub fn fault_range(&mut self, addr: u64) -> Result<FaultOutcome, PagerError> {
        self.fault_range_inner(addr, None)
    }

    /// Faults the 16 KiB cluster containing `addr` and populates `dst` from `store`.
    ///
    /// `dst` is filled with up to `cluster_pages * PAGE_SIZE` bytes corresponding to the
    /// faulted cluster (clamped to the mapping boundary).
    pub fn fault_range_with_store(
        &mut self,
        addr: u64,
        store: &dyn BackingStore,
        dst: &mut [u8],
    ) -> Result<FaultOutcome, PagerError> {
        self.fault_range_inner(addr, Some((store, dst)))
    }

    fn fault_range_inner(
        &mut self,
        addr: u64,
        mut backing: Option<(&dyn BackingStore, &mut [u8])>,
    ) -> Result<FaultOutcome, PagerError> {
        let mapping_index = self
            .index
            .find_mapping_index(addr, 1)
            .ok_or(PagerError::UnmappedAddress(addr))?;

        let cluster = self.config.cluster_pages;
        let mapping = &mut self.index.mappings_mut()[mapping_index];
        let page_idx = ((addr - mapping.vm_start) >> PAGE_SHIFT) as usize;
        let page_count = mapping.page_count();
        let cluster_start = (page_idx / cluster) * cluster;
        let cluster_end = (cluster_start + cluster).min(page_count);
        let target_state = if mapping.is_rebased {
            PageState::RebasedMemfd
        } else {
            PageState::CleanFileBacked
        };

        let flags_slice = &mut self.page_flags[mapping_index];
        let mut pages_faulted = 0usize;
        let mut refaulted_pages = 0usize;

        for p in cluster_start..cluster_end {
            let cur = mapping.page_state(p).unwrap_or(PageState::Unloaded);
            match cur {
                PageState::Unloaded | PageState::Reclaimed => {
                    if cur == PageState::Reclaimed {
                        refaulted_pages += 1;
                        self.stats.refaults_cleared += 1;
                        flags_slice[p].remove(PageFlags::RECLAIMED);
                    }
                    mapping.set_page_state(p, target_state);
                    flags_slice[p].insert(PageFlags::RESIDENT);
                    if mapping.is_rebased {
                        flags_slice[p].insert(PageFlags::DIRTY_REBASED);
                        self.stats.rebased_pages_faulted += 1;
                    } else {
                        self.stats.clean_pages_faulted += 1;
                    }
                    pages_faulted += 1;
                    self.stats.bytes_read += PAGE_SIZE as u64;

                    if let Some((store, ref mut dst)) = backing {
                        let rel_page = p - cluster_start;
                        let dst_start = rel_page * PAGE_SIZE;
                        if dst_start < dst.len() {
                            let dst_end = (dst_start + PAGE_SIZE).min(dst.len());
                            let file_off = mapping.page_file_offset(p).unwrap_or(0);
                            store.read_at(file_off, &mut dst[dst_start..dst_end])?;
                        }
                    }
                }
                PageState::CleanFileBacked | PageState::RebasedMemfd => {}
            }
        }

        self.stats.total_faults += 1;

        Ok(FaultOutcome {
            mapping_index,
            cluster_start_page: cluster_start,
            pages_faulted,
            refaulted_pages,
            state: target_state,
        })
    }

    /// Pre-faults a batch of hot `dyld_shared_cache` / Mach-O page clusters in a single pass
    /// at launch instead of paying hundreds of individual `SIGSEGV` traps.
    ///
    /// Out-of-bounds `mapping_idx`, `start_page`, or zero-length entries are safely skipped;
    /// already-resident pages are not double-counted. Returns the total number of pages
    /// newly faulted across all valid clusters.
    pub fn prefault_hot_clusters(
        &mut self,
        clusters: &[HotClusterEntry],
        store: &dyn BackingStore,
    ) -> usize {
        if clusters.is_empty() {
            return 0;
        }

        let mut total_faulted = 0usize;
        let mut scratch = vec![0u8; PAGE_SIZE];
        let mappings = self.index.mappings_mut();

        for entry in clusters {
            let mapping_idx = entry.mapping_idx as usize;
            let Some(mapping) = mappings.get_mut(mapping_idx) else {
                continue;
            };
            let total_pages = mapping.page_count();
            let start = entry.start_page as usize;
            if start >= total_pages || entry.page_count == 0 {
                continue;
            }
            let end = start.saturating_add(entry.page_count as usize).min(total_pages);
            let target_state = if mapping.is_rebased {
                PageState::RebasedMemfd
            } else {
                PageState::CleanFileBacked
            };
            let flags_slice = &mut self.page_flags[mapping_idx];

            for p in start..end {
                let cur = mapping.page_state(p).unwrap_or(PageState::Unloaded);
                match cur {
                    PageState::Unloaded | PageState::Reclaimed => {
                        let file_off = mapping.page_file_offset(p).unwrap_or(0);
                        if store.read_at(file_off, &mut scratch).is_err() {
                            continue;
                        }
                        if cur == PageState::Reclaimed {
                            self.stats.refaults_cleared += 1;
                            flags_slice[p].remove(PageFlags::RECLAIMED);
                        }
                        mapping.set_page_state(p, target_state);
                        flags_slice[p].insert(PageFlags::RESIDENT);
                        if mapping.is_rebased {
                            flags_slice[p].insert(PageFlags::DIRTY_REBASED);
                            self.stats.rebased_pages_faulted += 1;
                        } else {
                            self.stats.clean_pages_faulted += 1;
                        }
                        self.stats.bytes_read += PAGE_SIZE as u64;
                        total_faulted += 1;
                    }
                    PageState::CleanFileBacked | PageState::RebasedMemfd => {}
                }
            }
        }

        total_faulted
    }
}

/// Low-level `#[cfg(unix)]` `mmap` / `munmap` / `madvise(MADV_DONTNEED)` / `memfd_create` helpers.
#[cfg(unix)]
pub mod unix_mm {
    use core::ffi::{c_char, c_int, c_void, CStr};
    use std::io;

    pub const PROT_READ: c_int = 0x1;
    pub const PROT_WRITE: c_int = 0x2;
    pub const PROT_EXEC: c_int = 0x4;

    pub const MAP_PRIVATE: c_int = 0x02;
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub const MAP_ANONYMOUS: c_int = 0x20;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub const MAP_ANONYMOUS: c_int = 0x1000;
    pub const MAP_FIXED: c_int = 0x10;

    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub const MADV_DONTNEED: c_int = 4;
    #[cfg(not(any(target_os = "linux", target_os = "android")))]
    pub const MADV_DONTNEED: c_int = 4;

    pub const MFD_CLOEXEC: u32 = 0x0001;

    const MAP_FAILED: *mut c_void = !0usize as *mut c_void;

    extern "C" {
        fn mmap(
            addr: *mut c_void,
            len: usize,
            prot: c_int,
            flags: c_int,
            fd: c_int,
            offset: i64,
        ) -> *mut c_void;
        fn munmap(addr: *mut c_void, len: usize) -> c_int;
        fn madvise(addr: *mut c_void, len: usize, advice: c_int) -> c_int;
        #[cfg(any(target_os = "linux", target_os = "android"))]
        fn memfd_create(name: *const c_char, flags: u32) -> c_int;
    }

    #[inline]
    fn last_errno() -> i32 {
        io::Error::last_os_error().raw_os_error().unwrap_or(-1)
    }

    /// Maps `len` anonymous private bytes, optionally at `addr_hint` with `MAP_FIXED`.
    ///
    /// # Safety
    /// Caller must ensure `addr_hint` and `len` are page-aligned and safe to map (especially if `fixed`).
    pub unsafe fn mmap_anonymous(
        addr_hint: *mut c_void,
        len: usize,
        prot: c_int,
        fixed: bool,
    ) -> Result<*mut c_void, i32> {
        let mut flags = MAP_PRIVATE | MAP_ANONYMOUS;
        if fixed {
            flags |= MAP_FIXED;
        }
        let ptr = mmap(addr_hint, len, prot, flags, -1, 0);
        if ptr == MAP_FAILED {
            Err(last_errno())
        } else {
            Ok(ptr)
        }
    }

    /// Maps `len` bytes from `fd` at `offset` using `MAP_PRIVATE`.
    ///
    /// # Safety
    /// Caller must ensure `fd` is valid and `addr_hint`/`len`/`offset` are page-aligned.
    pub unsafe fn mmap_file_private(
        addr_hint: *mut c_void,
        len: usize,
        prot: c_int,
        fd: c_int,
        offset: i64,
        fixed: bool,
    ) -> Result<*mut c_void, i32> {
        let mut flags = MAP_PRIVATE;
        if fixed {
            flags |= MAP_FIXED;
        }
        let ptr = mmap(addr_hint, len, prot, flags, fd, offset);
        if ptr == MAP_FAILED {
            Err(last_errno())
        } else {
            Ok(ptr)
        }
    }

    /// Unmaps `[addr, addr + len)`.
    ///
    /// # Safety
    /// Caller must ensure `[addr, addr + len)` is a valid mapped region.
    pub unsafe fn munmap_range(addr: *mut c_void, len: usize) -> Result<(), i32> {
        if munmap(addr, len) == 0 {
            Ok(())
        } else {
            Err(last_errno())
        }
    }

    /// Issues `madvise(addr, len, MADV_DONTNEED)` to drop clean pages without ZRAM compression.
    ///
    /// # Safety
    /// Caller must ensure `[addr, addr + len)` is a valid mapped region.
    pub unsafe fn madvise_dontneed(addr: *mut c_void, len: usize) -> Result<(), i32> {
        if madvise(addr, len, MADV_DONTNEED) == 0 {
            Ok(())
        } else {
            Err(last_errno())
        }
    }

    /// Creates an anonymous `memfd` for rebased/slide-patched segments.
    ///
    /// # Safety
    /// `name` must be a valid NUL-terminated C string.
    #[cfg(any(target_os = "linux", target_os = "android"))]
    pub unsafe fn memfd_create_anon(name: &CStr) -> Result<c_int, i32> {
        let fd = memfd_create(name.as_ptr(), MFD_CLOEXEC);
        if fd < 0 {
            Err(last_errno())
        } else {
            Ok(fd)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::cache_index::SegmentMapping;

    #[test]
    fn cluster_fault_16_pages_256_kib_and_tail_clamp() {
        let mut index = CacheIndex::new();
        // 20 pages = 320 KiB: cluster 0 is pages 0..16, cluster 1 is pages 16..20.
        index
            .insert_mapping(SegmentMapping::new(
                0x2000_0000,
                20 * PAGE_SIZE as u64,
                0,
                0x5,
                false,
                "__TEXT",
            ))
            .unwrap();

        let mut pager = LiteDataPager::with_default_config(index);
        assert_eq!(pager.config().cluster_pages, 16);

        // Fault page 5 (middle of cluster 0).
        let addr_p5 = 0x2000_0000 + 5 * PAGE_SIZE as u64 + 42;
        let out0 = pager.fault_range(addr_p5).unwrap();
        assert_eq!(out0.cluster_start_page, 0);
        assert_eq!(out0.pages_faulted, 16);
        assert_eq!(out0.state, PageState::CleanFileBacked);

        // Verify pages 0..16 are CleanFileBacked + RESIDENT, and 16..20 remain Unloaded.
        let states = pager.index().mappings()[0].page_states();
        assert!(states[..16].iter().all(|&s| s == PageState::CleanFileBacked));
        assert!(states[16..].iter().all(|&s| s == PageState::Unloaded));

        let flags = pager.page_flags(0).unwrap();
        assert!(flags[..16].iter().all(|f| f.contains(PageFlags::RESIDENT)));
        assert!(flags[16..].iter().all(|f| *f == PageFlags::NONE));

        // Faulting another page in cluster 0 is a no-op for page count.
        let out_dup = pager.fault_range(0x2000_0000 + 12 * PAGE_SIZE as u64).unwrap();
        assert_eq!(out_dup.pages_faulted, 0);

        // Faulting page 17 clamps cluster 1 to 4 pages (16..20).
        let out1 = pager.fault_range(0x2000_0000 + 17 * PAGE_SIZE as u64).unwrap();
        assert_eq!(out1.cluster_start_page, 16);
        assert_eq!(out1.pages_faulted, 4);
    }

    #[test]
    fn clean_vs_rebased_fault_and_backing_store_read() {
        let mut index = CacheIndex::new();
        index
            .insert_mapping(SegmentMapping::new(
                0x3000_0000,
                2 * PAGE_SIZE as u64,
                0,
                0x5,
                false,
                "__TEXT",
            ))
            .unwrap();
        index
            .insert_mapping(SegmentMapping::new(
                0x3001_0000,
                2 * PAGE_SIZE as u64,
                2 * PAGE_SIZE as u64,
                0x3,
                true,
                "__DATA",
            ))
            .unwrap();

        let mut backing = vec![0u8; 4 * PAGE_SIZE];
        backing[0] = 0xAA;
        backing[PAGE_SIZE] = 0xBB;
        backing[2 * PAGE_SIZE] = 0xCC;
        backing[3 * PAGE_SIZE] = 0xDD;
        let store = SliceBackingStore::new(&backing);

        let mut pager = LiteDataPager::new(index, PagerConfig { cluster_pages: 2 }).unwrap();
        let mut buf = vec![0u8; 2 * PAGE_SIZE];

        let clean_out = pager
            .fault_range_with_store(0x3000_0000, &store, &mut buf)
            .unwrap();
        assert_eq!(clean_out.state, PageState::CleanFileBacked);
        assert_eq!(buf[0], 0xAA);
        assert_eq!(buf[PAGE_SIZE], 0xBB);
        assert!(!pager.page_flags(0).unwrap()[0].contains(PageFlags::DIRTY_REBASED));

        let rebased_out = pager
            .fault_range_with_store(0x3001_0000, &store, &mut buf)
            .unwrap();
        assert_eq!(rebased_out.state, PageState::RebasedMemfd);
        assert_eq!(buf[0], 0xCC);
        assert_eq!(buf[PAGE_SIZE], 0xDD);
        assert!(pager.page_flags(1).unwrap()[0].contains(PageFlags::DIRTY_REBASED));

        assert_eq!(
            pager.fault_range(0x9999_0000),
            Err(PagerError::UnmappedAddress(0x9999_0000))
        );
    }

    #[test]
    fn prefault_hot_clusters_loads_pages_in_batch() {
        let mut index = CacheIndex::new();
        // Mapping 0: 8 clean pages (__TEXT)
        index
            .insert_mapping(SegmentMapping::new(
                0x4000_0000,
                8 * PAGE_SIZE as u64,
                0,
                0x5,
                false,
                "__TEXT",
            ))
            .unwrap();
        // Mapping 1: 4 rebased pages (__DATA)
        index
            .insert_mapping(SegmentMapping::new(
                0x4010_0000,
                4 * PAGE_SIZE as u64,
                8 * PAGE_SIZE as u64,
                0x3,
                true,
                "__DATA",
            ))
            .unwrap();

        let backing = vec![0x5Au8; 12 * PAGE_SIZE];
        let store = SliceBackingStore::new(&backing);
        let mut pager = LiteDataPager::with_default_config(index);

        let clusters = [
            HotClusterEntry {
                mapping_idx: 0,
                start_page: 1,
                page_count: 3,
            },
            // Overlapping page 3 + page 4
            HotClusterEntry {
                mapping_idx: 0,
                start_page: 3,
                page_count: 2,
            },
            // Rebased mapping, clamped beyond page_count (2 + 10 -> 2..4 = 2 pages)
            HotClusterEntry {
                mapping_idx: 1,
                start_page: 2,
                page_count: 10,
            },
            // Out-of-bounds mapping and zero-count entries should be ignored
            HotClusterEntry {
                mapping_idx: 99,
                start_page: 0,
                page_count: 4,
            },
            HotClusterEntry {
                mapping_idx: 0,
                start_page: 0,
                page_count: 0,
            },
        ];

        // Pages faulted: mapping 0 pages {1, 2, 3, 4} = 4, mapping 1 pages {2, 3} = 2 -> total 6.
        let loaded = pager.prefault_hot_clusters(&clusters, &store);
        assert_eq!(loaded, 6);

        let m0_states = pager.index().mappings()[0].page_states();
        assert_eq!(m0_states[0], PageState::Unloaded);
        assert!(m0_states[1..5]
            .iter()
            .all(|&s| s == PageState::CleanFileBacked));
        assert!(m0_states[5..].iter().all(|&s| s == PageState::Unloaded));

        let m1_states = pager.index().mappings()[1].page_states();
        assert_eq!(m1_states[0], PageState::Unloaded);
        assert_eq!(m1_states[1], PageState::Unloaded);
        assert_eq!(m1_states[2], PageState::RebasedMemfd);
        assert_eq!(m1_states[3], PageState::RebasedMemfd);

        let m1_flags = pager.page_flags(1).unwrap();
        assert!(m1_flags[2].contains(PageFlags::RESIDENT));
        assert!(m1_flags[2].contains(PageFlags::DIRTY_REBASED));

        let stats = pager.stats();
        assert_eq!(stats.clean_pages_faulted, 4);
        assert_eq!(stats.rebased_pages_faulted, 2);
        assert_eq!(stats.bytes_read, 6 * PAGE_SIZE as u64);

        // Re-running the same batch is a no-op (0 newly faulted pages).
        assert_eq!(pager.prefault_hot_clusters(&clusters, &store), 0);
    }
}


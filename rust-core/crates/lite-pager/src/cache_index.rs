//! Segment mapping index and 16 KiB page state tracking.

/// 16 KiB page size used by the `dyld_shared_cache` / Mach-O segment pager.
pub const PAGE_SIZE: usize = 16 * 1024;

/// Bit shift corresponding to [`PAGE_SIZE`] (`1 << 14 == 16384`).
pub const PAGE_SHIFT: u32 = 14;

/// Lifecycle state of a single 16 KiB page within a [`SegmentMapping`].
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum PageState {
    /// Page has never been faulted into memory.
    Unloaded,
    /// Page is backed by a clean file mapping (reclaimable via `MADV_DONTNEED` with zero ZRAM).
    CleanFileBacked,
    /// Page contains rebased/slide-patched data backed by `memfd` / anonymous COW.
    RebasedMemfd,
    /// Clean page was advised with `MADV_DONTNEED`; must not be re-advised until re-faulted.
    Reclaimed,
}

/// A contiguous virtual memory mapping for a `dyld_shared_cache` or Mach-O segment.
#[derive(Debug, Clone)]
pub struct SegmentMapping {
    pub vm_start: u64,
    pub vm_size: u64,
    pub file_offset: u64,
    pub prot: u32,
    pub is_rebased: bool,
    pub name: String,
    page_states: Vec<PageState>,
}

impl SegmentMapping {
    /// Creates a new segment mapping, initializing all 16 KiB pages to [`PageState::Unloaded`].
    pub fn new(
        vm_start: u64,
        vm_size: u64,
        file_offset: u64,
        prot: u32,
        is_rebased: bool,
        name: impl Into<String>,
    ) -> Self {
        let page_count = vm_size.div_ceil(PAGE_SIZE as u64) as usize;
        Self {
            vm_start,
            vm_size,
            file_offset,
            prot,
            is_rebased,
            name: name.into(),
            page_states: vec![PageState::Unloaded; page_count],
        }
    }

    /// Exclusive virtual end address (`vm_start + vm_size`).
    #[inline]
    pub fn vm_end(&self) -> u64 {
        self.vm_start.saturating_add(self.vm_size)
    }

    /// Number of 16 KiB pages covered by this mapping.
    #[inline]
    pub fn page_count(&self) -> usize {
        self.page_states.len()
    }

    /// Returns `true` if `[addr, addr + size)` falls completely within `[vm_start, vm_end)`.
    #[inline]
    pub fn contains(&self, addr: u64, size: u64) -> bool {
        if addr < self.vm_start {
            return false;
        }
        if size == 0 {
            return addr < self.vm_end();
        }
        match addr.checked_add(size) {
            Some(end) => end <= self.vm_end(),
            None => false,
        }
    }

    /// Returns the 16 KiB page index for `addr` if it lies within this mapping.
    #[inline]
    pub fn page_index_of(&self, addr: u64) -> Option<usize> {
        if !self.contains(addr, 1) {
            return None;
        }
        Some(((addr - self.vm_start) >> PAGE_SHIFT) as usize)
    }

    /// Returns the virtual address of `page_idx`.
    #[inline]
    pub fn page_vm_addr(&self, page_idx: usize) -> Option<u64> {
        if page_idx >= self.page_states.len() {
            return None;
        }
        Some(self.vm_start + (page_idx as u64) * (PAGE_SIZE as u64))
    }

    /// Returns the backing file offset of `page_idx`.
    #[inline]
    pub fn page_file_offset(&self, page_idx: usize) -> Option<u64> {
        if page_idx >= self.page_states.len() {
            return None;
        }
        Some(self.file_offset + (page_idx as u64) * (PAGE_SIZE as u64))
    }

    /// Returns the state of `page_idx`.
    #[inline]
    pub fn page_state(&self, page_idx: usize) -> Option<PageState> {
        self.page_states.get(page_idx).copied()
    }

    /// Sets the state of `page_idx`. Returns `false` if `page_idx` is out of bounds.
    #[inline]
    pub fn set_page_state(&mut self, page_idx: usize, state: PageState) -> bool {
        if let Some(slot) = self.page_states.get_mut(page_idx) {
            *slot = state;
            true
        } else {
            false
        }
    }

    /// Read-only slice of all 16 KiB page states in this mapping.
    #[inline]
    pub fn page_states(&self) -> &[PageState] {
        &self.page_states
    }

    /// Mutable slice of all 16 KiB page states in this mapping.
    #[inline]
    pub fn page_states_mut(&mut self) -> &mut [PageState] {
        &mut self.page_states
    }
}

/// Sorted, non-overlapping index of [`SegmentMapping`] entries supporting O(log N) lookup.
#[derive(Debug, Default, Clone)]
pub struct CacheIndex {
    mappings: Vec<SegmentMapping>,
}

impl CacheIndex {
    /// Creates an empty [`CacheIndex`].
    pub fn new() -> Self {
        Self {
            mappings: Vec::new(),
        }
    }

    /// Builds a [`CacheIndex`] from an unsorted list of mappings, validating non-overlap.
    pub fn from_mappings(mut mappings: Vec<SegmentMapping>) -> Result<Self, &'static str> {
        mappings.sort_by_key(|m| m.vm_start);
        for pair in mappings.windows(2) {
            if pair[0].vm_size == 0 || pair[1].vm_size == 0 {
                return Err("segment mapping must have non-zero vm_size");
            }
            if pair[0].vm_end() > pair[1].vm_start {
                return Err("segment mappings must not overlap");
            }
        }
        if mappings.len() == 1 && mappings[0].vm_size == 0 {
            return Err("segment mapping must have non-zero vm_size");
        }
        Ok(Self { mappings })
    }

    /// Inserts a mapping in sorted `vm_start` order, rejecting empty or overlapping ranges.
    pub fn insert_mapping(&mut self, mapping: SegmentMapping) -> Result<(), &'static str> {
        if mapping.vm_size == 0 {
            return Err("segment mapping must have non-zero vm_size");
        }
        let pos = self.mappings.partition_point(|m| m.vm_start < mapping.vm_start);
        if pos > 0 && self.mappings[pos - 1].vm_end() > mapping.vm_start {
            return Err("segment mapping overlaps with previous mapping");
        }
        if pos < self.mappings.len() && mapping.vm_end() > self.mappings[pos].vm_start {
            return Err("segment mapping overlaps with next mapping");
        }
        self.mappings.insert(pos, mapping);
        Ok(())
    }

    /// O(log N) binary-search lookup matching the `upper_bound` (`partition_point`) optimization.
    #[inline]
    pub fn find_mapping_index(&self, addr: u64, size: u64) -> Option<usize> {
        let idx = self.mappings.partition_point(|m| m.vm_start <= addr);
        if idx == 0 {
            return None;
        }
        let candidate_idx = idx - 1;
        if self.mappings[candidate_idx].contains(addr, size) {
            Some(candidate_idx)
        } else {
            None
        }
    }

    /// Finds the [`SegmentMapping`] containing `[addr, addr + size)` in O(log N) time.
    #[inline]
    pub fn find_mapping(&self, addr: u64, size: u64) -> Option<&SegmentMapping> {
        self.find_mapping_index(addr, size)
            .map(|idx| &self.mappings[idx])
    }

    /// Mutably finds the [`SegmentMapping`] containing `[addr, addr + size)` in O(log N) time.
    #[inline]
    pub fn find_mapping_mut(&mut self, addr: u64, size: u64) -> Option<&mut SegmentMapping> {
        self.find_mapping_index(addr, size)
            .map(|idx| &mut self.mappings[idx])
    }

    /// Returns all mappings in sorted `vm_start` order.
    #[inline]
    pub fn mappings(&self) -> &[SegmentMapping] {
        &self.mappings
    }

    /// Returns mutable access to all mappings in sorted `vm_start` order.
    #[inline]
    pub fn mappings_mut(&mut self) -> &mut [SegmentMapping] {
        &mut self.mappings
    }

    /// Number of mappings in the index.
    #[inline]
    pub fn len(&self) -> usize {
        self.mappings.len()
    }

    /// Returns `true` if the index contains no mappings.
    #[inline]
    pub fn is_empty(&self) -> bool {
        self.mappings.is_empty()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn find_mapping_binary_search_and_boundaries() {
        let mut mappings = Vec::new();
        // Create 1024 non-overlapping 64 KiB segments separated by 64 KiB gaps.
        for i in 0u64..1024 {
            let start = 0x1000_0000 + i * 0x2_0000;
            mappings.push(SegmentMapping::new(
                start,
                4 * PAGE_SIZE as u64,
                i * 4 * PAGE_SIZE as u64,
                0x5,
                i % 7 == 0,
                format!("__SEG_{i}"),
            ));
        }
        // Reverse order to verify sorting in `from_mappings`.
        mappings.reverse();
        let index = CacheIndex::from_mappings(mappings).expect("valid non-overlapping mappings");
        assert_eq!(index.len(), 1024);

        // Lookup first, middle, and last segments.
        let m0 = index.find_mapping(0x1000_0000, 1).expect("first segment");
        assert_eq!(m0.name, "__SEG_0");

        let mid_addr = 0x1000_0000 + 512 * 0x2_0000 + PAGE_SIZE as u64 + 123;
        let m_mid = index.find_mapping(mid_addr, 64).expect("middle segment");
        assert_eq!(m_mid.name, "__SEG_512");
        assert_eq!(m_mid.page_index_of(mid_addr), Some(1));

        let last_start = 0x1000_0000 + 1023 * 0x2_0000;
        let last_end = last_start + 4 * PAGE_SIZE as u64;
        assert!(index.find_mapping(last_end - 1, 1).is_some());
        // Exactly at vm_end is outside.
        assert!(index.find_mapping(last_end, 1).is_none());
        // Spanning past vm_end is outside.
        assert!(index.find_mapping(last_end - 8, 16).is_none());
        // Below first vm_start is outside.
        assert!(index.find_mapping(0x0FFF_FFFF, 1).is_none());
        // Inside gap between segments is outside.
        assert!(index.find_mapping(0x1000_0000 + 0x1_0000, 1).is_none());
    }

    #[test]
    fn reject_overlapping_mappings() {
        let mut index = CacheIndex::new();
        index
            .insert_mapping(SegmentMapping::new(0x1000, 0x8000, 0, 1, false, "__TEXT"))
            .unwrap();
        let err = index
            .insert_mapping(SegmentMapping::new(0x5000, 0x4000, 0, 1, false, "__OVERLAP"))
            .unwrap_err();
        assert!(err.contains("overlaps"));
    }
}


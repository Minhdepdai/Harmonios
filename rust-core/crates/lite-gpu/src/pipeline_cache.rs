//! Bounded GPU pipeline and shader function caches with partial LRU eviction.
//!
//! Full cache wipes cause severe frame-time hitches on mobile GPUs when shaders
//! must be recompiled en masse. Both `RenderPipelineCache` and
//! `ComputePipelineCache` evict only a bounded batch of least-recently-used
//! entries when full.

use std::collections::HashMap;
use std::hash::Hash;

/// Maximum entries retained in `RenderPipelineCache`.
pub const RENDER_PIPELINE_CACHE_CAP: usize = 8192;
/// Number of least-recently-used entries evicted per partial eviction pass.
pub const RENDER_PIPELINE_EVICT_COUNT: usize = 2048;

/// Maximum entries retained in `ComputePipelineCache`.
pub const COMPUTE_PIPELINE_CACHE_CAP: usize = 2048;
/// Number of least-recently-used entries evicted per partial eviction pass.
pub const COMPUTE_PIPELINE_EVICT_COUNT: usize = 512;

#[derive(Debug, Clone)]
struct LruSlot<V> {
    value: V,
    last_used: u64,
}

/// Bounded render pipeline cache (default cap 8192, partial eviction of 2048).
/// Never wipes the entire cache on overflow.
#[derive(Debug)]
pub struct RenderPipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    entries: HashMap<K, LruSlot<V>>,
    capacity: usize,
    evict_count: usize,
    clock: u64,
    total_evictions: usize,
}

impl<K, V> RenderPipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    /// Creates a cache with the default Maleoon bounds (cap 8192, evict 2048).
    pub fn new() -> Self {
        Self::with_bounds(RENDER_PIPELINE_CACHE_CAP, RENDER_PIPELINE_EVICT_COUNT)
    }

    /// Creates a cache with custom capacity and partial eviction batch size.
    pub fn with_bounds(capacity: usize, evict_count: usize) -> Self {
        let capacity = capacity.max(2);
        let evict_count = evict_count.clamp(1, capacity - 1);
        Self {
            entries: HashMap::with_capacity(capacity.min(1024)),
            capacity,
            evict_count,
            clock: 0,
            total_evictions: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn evict_batch_size(&self) -> usize {
        self.evict_count
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_evictions(&self) -> usize {
        self.total_evictions
    }

    /// Looks up a pipeline and refreshes its LRU timestamp.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(slot) = self.entries.get_mut(key) {
            slot.last_used = tick;
            Some(&slot.value)
        } else {
            None
        }
    }

    /// Inserts or updates a pipeline. If inserting a new key would exceed
    /// `capacity`, evicts `evict_count` least-recently-used entries first.
    /// Returns the number of evicted entries (0 or `evict_count`).
    pub fn insert(&mut self, key: K, value: V) -> usize {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;

        if let Some(slot) = self.entries.get_mut(&key) {
            slot.value = value;
            slot.last_used = tick;
            return 0;
        }

        let evicted = if self.entries.len() >= self.capacity {
            self.evict_partial()
        } else {
            0
        };

        self.entries.insert(
            key,
            LruSlot {
                value,
                last_used: tick,
            },
        );
        evicted
    }

    /// Removes a specific pipeline entry by key.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.entries.remove(key).map(|slot| slot.value)
    }

    fn evict_partial(&mut self) -> usize {
        let count = self.evict_count.min(self.entries.len().saturating_sub(1));
        if count == 0 {
            return 0;
        }
        let mut keys_by_age: Vec<(u64, K)> = self
            .entries
            .iter()
            .map(|(k, slot)| (slot.last_used, k.clone()))
            .collect();
        keys_by_age.select_nth_unstable_by_key(count - 1, |item| item.0);
        for (_, key) in keys_by_age.into_iter().take(count) {
            self.entries.remove(&key);
        }
        self.total_evictions += count;
        count
    }
}

impl<K, V> Default for RenderPipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    fn default() -> Self {
        Self::new()
    }
}

#[derive(Debug, Clone)]
struct ComputeSlot<V> {
    function_id: u64,
    value: V,
    last_used: u64,
}

/// Bounded compute pipeline cache (default cap 2048, partial eviction of 512)
/// with safe invalidation when an underlying shader/kernel function is released.
#[derive(Debug)]
pub struct ComputePipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    entries: HashMap<K, ComputeSlot<V>>,
    capacity: usize,
    evict_count: usize,
    clock: u64,
    total_evictions: usize,
}

impl<K, V> ComputePipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    /// Creates a cache with the default Maleoon bounds (cap 2048, evict 512).
    pub fn new() -> Self {
        Self::with_bounds(COMPUTE_PIPELINE_CACHE_CAP, COMPUTE_PIPELINE_EVICT_COUNT)
    }

    /// Creates a cache with custom capacity and partial eviction batch size.
    pub fn with_bounds(capacity: usize, evict_count: usize) -> Self {
        let capacity = capacity.max(2);
        let evict_count = evict_count.clamp(1, capacity - 1);
        Self {
            entries: HashMap::with_capacity(capacity.min(512)),
            capacity,
            evict_count,
            clock: 0,
            total_evictions: 0,
        }
    }

    pub fn capacity(&self) -> usize {
        self.capacity
    }

    pub fn evict_batch_size(&self) -> usize {
        self.evict_count
    }

    pub fn len(&self) -> usize {
        self.entries.len()
    }

    pub fn is_empty(&self) -> bool {
        self.entries.is_empty()
    }

    pub fn total_evictions(&self) -> usize {
        self.total_evictions
    }

    /// Looks up a compute pipeline and refreshes its LRU timestamp.
    pub fn get(&mut self, key: &K) -> Option<&V> {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;
        if let Some(slot) = self.entries.get_mut(key) {
            slot.last_used = tick;
            Some(&slot.value)
        } else {
            None
        }
    }

    /// Inserts or updates a compute pipeline associated with `function_id`.
    /// Evicts `evict_count` least-recently-used entries if at capacity.
    pub fn insert(&mut self, key: K, function_id: u64, value: V) -> usize {
        self.clock = self.clock.wrapping_add(1);
        let tick = self.clock;

        if let Some(slot) = self.entries.get_mut(&key) {
            slot.function_id = function_id;
            slot.value = value;
            slot.last_used = tick;
            return 0;
        }

        let evicted = if self.entries.len() >= self.capacity {
            self.evict_partial()
        } else {
            0
        };

        self.entries.insert(
            key,
            ComputeSlot {
                function_id,
                value,
                last_used: tick,
            },
        );
        evicted
    }

    /// Removes a specific compute pipeline by key.
    pub fn remove(&mut self, key: &K) -> Option<V> {
        self.entries.remove(key).map(|slot| slot.value)
    }

    /// Safely removes all compute pipelines referencing `function_id` when
    /// that shader/kernel function is released. Returns the removed entries.
    pub fn remove_by_function(&mut self, function_id: u64) -> Vec<V> {
        let doomed: Vec<K> = self
            .entries
            .iter()
            .filter_map(|(k, slot)| {
                if slot.function_id == function_id {
                    Some(k.clone())
                } else {
                    None
                }
            })
            .collect();

        let mut removed = Vec::with_capacity(doomed.len());
        for key in doomed {
            if let Some(slot) = self.entries.remove(&key) {
                removed.push(slot.value);
            }
        }
        removed
    }

    fn evict_partial(&mut self) -> usize {
        let count = self.evict_count.min(self.entries.len().saturating_sub(1));
        if count == 0 {
            return 0;
        }
        let mut keys_by_age: Vec<(u64, K)> = self
            .entries
            .iter()
            .map(|(k, slot)| (slot.last_used, k.clone()))
            .collect();
        keys_by_age.select_nth_unstable_by_key(count - 1, |item| item.0);
        for (_, key) in keys_by_age.into_iter().take(count) {
            self.entries.remove(&key);
        }
        self.total_evictions += count;
        count
    }
}

impl<K, V> Default for ComputePipelineCache<K, V>
where
    K: Eq + Hash + Clone,
{
    fn default() -> Self {
        Self::new()
    }
}

/// Shader stage for cached compiled functions.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum ShaderStage {
    Vertex,
    Fragment,
    Compute,
}

/// Metadata for a cached shader/kernel function.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FunctionEntry {
    pub id: u64,
    pub name: String,
    pub stage: ShaderStage,
    pub spirv_hash: u64,
}

/// Cache of compiled shader/kernel functions indexed by function ID and SPIR-V hash.
#[derive(Debug, Default)]
pub struct FunctionCache {
    next_id: u64,
    by_id: HashMap<u64, FunctionEntry>,
    by_key: HashMap<(ShaderStage, u64), u64>,
}

impl FunctionCache {
    pub fn new() -> Self {
        Self {
            next_id: 1,
            by_id: HashMap::new(),
            by_key: HashMap::new(),
        }
    }

    pub fn len(&self) -> usize {
        self.by_id.len()
    }

    pub fn is_empty(&self) -> bool {
        self.by_id.is_empty()
    }

    /// Inserts or returns an existing function ID for `(stage, spirv_hash)`.
    pub fn get_or_insert(
        &mut self,
        name: impl Into<String>,
        stage: ShaderStage,
        spirv_hash: u64,
    ) -> u64 {
        if let Some(&existing_id) = self.by_key.get(&(stage, spirv_hash)) {
            return existing_id;
        }
        let id = self.next_id;
        self.next_id += 1;
        let entry = FunctionEntry {
            id,
            name: name.into(),
            stage,
            spirv_hash,
        };
        self.by_id.insert(id, entry);
        self.by_key.insert((stage, spirv_hash), id);
        id
    }

    pub fn get(&self, id: u64) -> Option<&FunctionEntry> {
        self.by_id.get(&id)
    }

    /// Releases a cached function by ID. Callers should pair this with
    /// `ComputePipelineCache::remove_by_function(id)` for compute kernels.
    pub fn release(&mut self, id: u64) -> Option<FunctionEntry> {
        let entry = self.by_id.remove(&id)?;
        self.by_key.remove(&(entry.stage, entry.spirv_hash));
        Some(entry)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn render_pipeline_cache_partial_eviction_never_wipes_all() {
        let mut cache: RenderPipelineCache<u64, u64> = RenderPipelineCache::new();
        assert_eq!(cache.capacity(), 8192);
        assert_eq!(cache.evict_batch_size(), 2048);

        for i in 0..8192u64 {
            assert_eq!(cache.insert(i, i * 10), 0);
        }
        assert_eq!(cache.len(), 8192);

        // Touch key 0 so it becomes most-recently-used and survives eviction.
        assert_eq!(cache.get(&0), Some(&0));

        // 8193rd insert triggers partial eviction of 2048 entries.
        let evicted = cache.insert(99999, 999990);
        assert_eq!(evicted, 2048);
        assert_eq!(cache.len(), 8192 - 2048 + 1);
        assert_eq!(cache.total_evictions(), 2048);

        // Hot key 0 and newly inserted key 99999 must still be present.
        assert_eq!(cache.get(&0), Some(&0));
        assert_eq!(cache.get(&99999), Some(&999990));
        // Cold key 1 should have been evicted.
        assert_eq!(cache.get(&1), None);
    }

    #[test]
    fn compute_pipeline_cache_partial_eviction_and_function_release() {
        let mut cache: ComputePipelineCache<u64, String> = ComputePipelineCache::new();
        assert_eq!(cache.capacity(), 2048);
        assert_eq!(cache.evict_batch_size(), 512);

        let mut funcs = FunctionCache::new();
        let fn_a = funcs.get_or_insert("kernel_a", ShaderStage::Compute, 0xAAAA);
        let fn_b = funcs.get_or_insert("kernel_b", ShaderStage::Compute, 0xBBBB);

        for i in 0..2048u64 {
            let fid = if i < 10 { fn_a } else { fn_b };
            assert_eq!(cache.insert(i, fid, format!("pso_{i}")), 0);
        }
        assert_eq!(cache.len(), 2048);

        // Trigger partial eviction of 512 entries.
        let evicted = cache.insert(5000, fn_a, "pso_5000".to_string());
        assert_eq!(evicted, 512);
        assert_eq!(cache.len(), 2048 - 512 + 1);

        // Safely release fn_a and purge any surviving pipelines referencing it.
        assert!(funcs.release(fn_a).is_some());
        let removed = cache.remove_by_function(fn_a);
        assert!(removed.contains(&"pso_5000".to_string()));
        assert_eq!(cache.get(&5000), None);
        // Pipelines referencing fn_b remain intact.
        assert!(cache.get(&2047).is_some());
        // Calling remove_by_function again is a safe no-op.
        assert!(cache.remove_by_function(fn_a).is_empty());
    }
}

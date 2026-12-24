//! Shared `cache-info.json`, `HMDATA01` (`cache-data.pack`), and raw
//! `dyld_shared_cache_arm64e*` loader in the common Rust kernel.
//!
//! Reads the exact metadata format produced by
//! `tools/converter/src/toolkit/data_pack.rs` and consumed by
//! `native/platform/data_pager.cpp`, and maps a real multi-subcache Apple
//! `dyld_shared_cache` into the host process with slide rebases, instruction
//! bridging (`svc #0x80`, `mrs tpidrro_el0`, `mrs tpidr_el0`), and `arm64e`
//! PAC stripping.

use crate::cache::{self, slide, CacheSet};
use crate::host::bridge_instruction;
use crate::host::memory::{flush_instruction_cache, map_fixed, protect, reserve};
use crate::macho::pacstrip;
use serde::Deserialize;
use std::ffi::c_void;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::Path;

pub const HMDATA_MAGIC: &[u8; 8] = b"HMDATA01";

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheInfo {
    pub architecture: String,
    pub platform: u32,
    pub os_version: u32,
    pub preferred_base: u64,
    pub region_size: u64,
    pub dyld_header_address: u64,
    pub dyld_entry_address: u64,
    pub files: Vec<CacheFileInfo>,
}

#[derive(Clone, Debug, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CacheFileInfo {
    pub path: String,
    pub uuid: String,
    pub size: u64,
}

impl CacheInfo {
    pub fn load(path: &Path) -> Result<Self, String> {
        let bytes = std::fs::read(path).map_err(|e| format!("read {}: {e}", path.display()))?;
        serde_json::from_slice(&bytes).map_err(|e| format!("parse {}: {e}", path.display()))
    }

    pub fn os_version_string(&self) -> String {
        let major = (self.os_version >> 16) & 0xff;
        let minor = (self.os_version >> 8) & 0xff;
        let patch = self.os_version & 0xff;
        format!("{major}.{minor}.{patch}")
    }

    pub fn primary_uuid(&self) -> Option<&str> {
        self.files.first().map(|f| f.uuid.as_str())
    }
}

#[derive(Clone, Debug)]
pub struct DataMapping {
    pub start: u64,
    pub size: u64,
    pub data_offset: u64,
    pub max_prot: u32,
    pub init_prot: u32,
    pub slide_page: u64,
    pub value_add: u64,
    pub starts_offset: u64,
    pub crc_offset: u64,
    pub starts_count: u64,
}

#[derive(Clone, Debug)]
pub struct CacheDataPackHeader {
    pub uuid_hex: String,
    pub preferred_base: u64,
    pub region_size: u64,
    pub total_bytes: u64,
    pub metadata_end: u32,
    pub metadata_crc: u32,
    pub mappings: Vec<DataMapping>,
}

impl CacheDataPackHeader {
    /// Parse the `HMDATA01` header and mapping table from a `cache-data.pack` file.
    pub fn open(path: &Path) -> Result<Self, String> {
        let mut file = File::open(path).map_err(|e| format!("open {}: {e}", path.display()))?;
        let mut hdr = [0u8; 64];
        file.read_exact(&mut hdr)
            .map_err(|e| format!("read header {}: {e}", path.display()))?;
        if &hdr[0..8] != HMDATA_MAGIC {
            return Err("invalid cache-data.pack magic (expected HMDATA01)".into());
        }
        let mut uuid_hex = String::with_capacity(32);
        for b in &hdr[8..24] {
            uuid_hex.push_str(&format!("{b:02x}"));
        }
        let preferred_base = u64_le(&hdr, 24);
        let region_size = u64_le(&hdr, 32);
        let mapping_count = u64_le(&hdr, 40) as usize;
        let total_bytes = u64_le(&hdr, 48);
        let metadata_end = u32_le(&hdr, 56);
        let metadata_crc = u32_le(&hdr, 60);

        if mapping_count == 0 || mapping_count > 16384 {
            return Err(format!("invalid HMDATA01 mapping count {mapping_count}"));
        }
        let table_bytes = mapping_count * 80;
        let mut table = vec![0u8; table_bytes];
        file.seek(SeekFrom::Start(64))
            .map_err(|e| format!("seek {}: {e}", path.display()))?;
        file.read_exact(&mut table)
            .map_err(|e| format!("read mapping table {}: {e}", path.display()))?;

        let mut mappings = Vec::with_capacity(mapping_count);
        for i in 0..mapping_count {
            let off = i * 80;
            mappings.push(DataMapping {
                start: u64_le(&table, off),
                size: u64_le(&table, off + 8),
                data_offset: u64_le(&table, off + 16),
                max_prot: u64_le(&table, off + 24) as u32,
                init_prot: u64_le(&table, off + 32) as u32,
                slide_page: u64_le(&table, off + 40),
                value_add: u64_le(&table, off + 48),
                starts_offset: u64_le(&table, off + 56),
                crc_offset: u64_le(&table, off + 64),
                starts_count: u64_le(&table, off + 72),
            });
        }
        Ok(Self {
            uuid_hex,
            preferred_base,
            region_size,
            total_bytes,
            metadata_end,
            metadata_crc,
            mappings,
        })
    }
}

/// A live, slid `dyld_shared_cache_arm64e*` mapped in the current host process.
pub struct LoadedSharedCache {
    pub base: u64,
    pub preferred_base: u64,
    pub region_size: u64,
    pub dyld_header: u64,
    pub dyld_entry: u64,
    pub cache_file_device: u64,
    pub cache_file_inode: u64,
    pub subcache_count: usize,
    pub mapping_count: usize,
    pub bridged_instructions: u64,
    pub pac_stripped: u64,
    pub rebased_pointers: u64,
    /// `(start, end, writable)` ranges for publishing into `RegionTable`.
    pub regions: Vec<(u64, u64, bool)>,
}

/// Guest virtual path for the primary iOS `dyld_shared_cache`.
pub const GUEST_CACHE_PATH: &[u8] =
    b"/System/Library/Caches/com.apple.dyld/dyld_shared_cache_arm64e\0";

impl LoadedSharedCache {
    /// Load and prepare a raw Apple `dyld_shared_cache_arm64e` (plus all subcaches)
    /// into the current process:
    /// 1. Reserves `region_size` bytes via `mmap(PROT_NONE)`.
    /// 2. Copies every subcache mapping RW.
    /// 3. Applies version-5 slide rebases against the slid `base`.
    /// 4. Bridges `svc #0x80` / `mrs tpidrro_el0` / `mrs tpidr_el0` and strips
    ///    `arm64e` PAC instructions across executable mappings.
    /// 5. Sets final W^X protections and flushes the instruction cache.
    pub fn load(primary_path: &Path, info: &CacheInfo) -> Result<Self, String> {
        let set: CacheSet = cache::read(primary_path)?;
        let preferred_base = set.preferred_base;
        let region_size = set.region_size;
        let base = reserve(region_size)?;
        let mut rollback = CacheRollback {
            base,
            size: region_size,
            armed: true,
        };

        let mut regions = Vec::new();
        let mut exec_ranges = Vec::new();
        let mut mapping_count = 0usize;

        for file in &set.files {
            let mut src = File::open(&file.path)
                .map_err(|e| format!("open subcache {}: {e}", file.path.display()))?;
            for m in &file.mappings {
                if m.size == 0 {
                    continue;
                }
                let Some(rel) = m.address.checked_sub(preferred_base) else {
                    continue;
                };
                if rel + m.size > region_size {
                    continue;
                }
                let dest = base + rel;
                let writable = (m.protection & 2) != 0;
                let executable = (m.protection & 4) != 0;
                let ptr = map_fixed(dest, m.size, true)?;
                src.seek(SeekFrom::Start(m.file_offset))
                    .map_err(|e| format!("seek {}: {e}", file.path.display()))?;
                let slice = unsafe { std::slice::from_raw_parts_mut(ptr as *mut u8, m.size as usize) };
                src.read_exact(slice)
                    .map_err(|e| format!("read {}: {e}", file.path.display()))?;
                regions.push((dest, dest + m.size, writable));
                if executable {
                    exec_ranges.push((dest, dest + m.size));
                }
                mapping_count += 1;
            }
        }

        // Apply v5 slide rebases so internal pointers reference the slid base.
        let mut rebased_pointers = 0u64;
        for file in &set.files {
            for m in &file.mappings {
                if m.slide_info_size == 0 || m.slide_version != Some(5) {
                    continue;
                }
                slide::walk(file, m, preferred_base, |rebase| {
                    let loc = base + rebase.location_offset;
                    let target = base + rebase.target_offset;
                    let encoded = target | ((rebase.high8 as u64) << 56);
                    unsafe { std::ptr::write_volatile(loc as *mut u64, encoded) };
                    rebased_pointers += 1;
                    Ok(())
                })?;
            }
        }

        // Bridge svc/TLS instructions and strip arm64e PAC in executable mappings.
        let mut bridged_instructions = 0u64;
        let mut pac_stripped = 0u64;
        for &(start, end) in &exec_ranges {
            let mut addr = start;
            while addr + 4 <= end {
                let word = unsafe { std::ptr::read_volatile(addr as *const u32) };
                if let Some((replacement, _)) = bridge_instruction(word) {
                    unsafe { std::ptr::write_volatile(addr as *mut u32, replacement) };
                    bridged_instructions += 1;
                } else if pacstrip::may_contain_pac(word) {
                    if let (Some(replacement), Some(_)) = pacstrip::rewrite_word(word) {
                        unsafe { std::ptr::write_volatile(addr as *mut u32, replacement) };
                        pac_stripped += 1;
                    }
                }
                addr += 4;
            }
            flush_instruction_cache(start, end);
        }

        // Set final page protections (W^X).
        for file in &set.files {
            for m in &file.mappings {
                if m.size == 0 {
                    continue;
                }
                let Some(rel) = m.address.checked_sub(preferred_base) else {
                    continue;
                };
                if rel + m.size > region_size {
                    continue;
                }
                let dest = base + rel;
                let executable = (m.protection & 4) != 0;
                // Keep non-executable RW-capable mappings (e.g. TPRO / .dylddata
                // with max=3, init=1) writable for user-space execution without
                // hardware TPRO keys.
                let writable = (m.protection & 2) != 0
                    || (!executable && (m.max_protection & 2) != 0);
                unsafe { protect(dest as *mut c_void, m.size, executable, writable)? };
            }
        }
        // Ensure the trailing dynamicConfig page (dyld_cache_header+0x1f0) is
        // mapped with the exact "dyld_data    v4" layout matching
        // native/platform/cache_image.cpp.
        let mut cache_file_device = 1u64;
        let mut cache_file_inode = 1u64;
        if let Ok(meta) = std::fs::metadata(primary_path) {
            use std::os::unix::fs::MetadataExt;
            cache_file_device = (meta.dev() as u32) as u64;
            cache_file_inode = meta.ino();
            if cache_file_device == 0 {
                cache_file_device = 1;
            }
            if cache_file_inode == 0 {
                cache_file_inode = 1;
            }
        }
        if let Some(last_end) = regions.iter().map(|r| r.1).max() {
            if last_end < base + region_size {
                if let Ok(tail_ptr) = map_fixed(last_end, (base + region_size) - last_end, true) {
                    let page = tail_ptr as *mut u8;
                    let magic = b"dyld_data    v4";
                    let path_offset = 112u32;
                    let path_size = GUEST_CACHE_PATH.len() as u32;
                    unsafe {
                        std::ptr::copy_nonoverlapping(magic.as_ptr(), page, magic.len());
                        std::ptr::copy_nonoverlapping(
                            cache_file_device.to_le_bytes().as_ptr(),
                            page.add(16),
                            8,
                        );
                        std::ptr::copy_nonoverlapping(
                            cache_file_inode.to_le_bytes().as_ptr(),
                            page.add(24),
                            8,
                        );
                        std::ptr::copy_nonoverlapping(
                            path_offset.to_le_bytes().as_ptr(),
                            page.add(36),
                            4,
                        );
                        std::ptr::copy_nonoverlapping(
                            path_size.to_le_bytes().as_ptr(),
                            page.add(92),
                            4,
                        );
                        std::ptr::copy_nonoverlapping(
                            GUEST_CACHE_PATH.as_ptr(),
                            page.add(path_offset as usize),
                            GUEST_CACHE_PATH.len(),
                        );
                        let _ = protect(tail_ptr, (base + region_size) - last_end, false, false);
                    }
                }
            }
        }

        let dyld_header = base + (info.dyld_header_address - preferred_base);
        let dyld_entry = base + (info.dyld_entry_address - preferred_base);

        rollback.armed = false;
        Ok(Self {
            base,
            preferred_base,
            region_size,
            dyld_header,
            dyld_entry,
            cache_file_device,
            cache_file_inode,
            subcache_count: set.files.len(),
            mapping_count,
            bridged_instructions,
            pac_stripped,
            rebased_pointers,
            regions,
        })
    }

    pub fn host_address(&self, vm_address: u64) -> u64 {
        self.base + vm_address.wrapping_sub(self.preferred_base)
    }

    pub fn guest_address(&self, host: u64) -> u64 {
        host.wrapping_sub(self.base).wrapping_add(self.preferred_base)
    }

    /// Check if `[address, address + size)` falls inside this cache reservation.
    pub fn contains(&self, address: u64, size: u64) -> bool {
        let Some(end) = address.checked_add(size) else {
            return false;
        };
        address >= self.base && end <= self.base + self.region_size
    }
}

/// Host `VmProtect` callback backed by a live `LoadedSharedCache`.
///
/// Allows `dyld` and guest frameworks to change page protections (e.g.
/// Host `VmProtect` callback for page protection transitions (e.g. malloc
/// guard pages and `dyld` `__DATA_CONST` RW <-> RO).
///
/// # Safety
/// `context` must point to a live `LoadedSharedCache`.
pub unsafe extern "C" fn cache_vm_protect(
    context: *const c_void,
    address: u64,
    size: u64,
    _set_maximum: u32,
    new_protection: u32,
) -> u32 {
    if context.is_null() || size == 0 {
        return 22;
    }
    let cache = unsafe { &*(context as *const LoadedSharedCache) };
    if !cache.contains(address, size) {
        return 14; // EFAULT
    }
    let writable = (new_protection & 2) != 0;
    let executable = (new_protection & 4) != 0;
    if executable && writable {
        return 13; // refuse W+X
    }
    let down = address & !(crate::host::memory::PAGE_SIZE - 1);
    let mapped = crate::host::memory::round_up_page(address - down + size);
    let prot = crate::host::host_protection(new_protection);
    if unsafe { libc::mprotect(down as *mut c_void, mapped as usize, prot) } == 0 {
        0
    } else {
        crate::host::darwin_errno()
    }
}

/// Host `ResolveFileId` callback returning the guest cache path when `(device, inode)`
/// matches the loaded primary `dyld_shared_cache`.
///
/// # Safety
/// `context` must point to a live `LoadedSharedCache`.
pub unsafe extern "C" fn cache_resolve_file_id(
    context: *const c_void,
    device: u64,
    inode: u64,
    path: *mut u8,
    size: *mut usize,
) -> u32 {
    if context.is_null() || path.is_null() || size.is_null() {
        return 14;
    }
    let cache = unsafe { &*(context as *const LoadedSharedCache) };
    if device != cache.cache_file_device || inode != cache.cache_file_inode {
        return 2; // ENOENT
    }
    if unsafe { *size } < GUEST_CACHE_PATH.len() {
        return 34; // ERANGE
    }
    unsafe {
        std::ptr::copy_nonoverlapping(GUEST_CACHE_PATH.as_ptr(), path, GUEST_CACHE_PATH.len());
        *size = GUEST_CACHE_PATH.len();
    }
    0
}

impl Drop for LoadedSharedCache {
    fn drop(&mut self) {
        if self.base != 0 && self.region_size > 0 {
            unsafe { libc::munmap(self.base as *mut c_void, self.region_size as usize) };
        }
    }
}

struct CacheRollback {
    base: u64,
    size: u64,
    armed: bool,
}

impl Drop for CacheRollback {
    fn drop(&mut self) {
        if self.armed && self.base != 0 && self.size > 0 {
            unsafe { libc::munmap(self.base as *mut c_void, self.size as usize) };
        }
    }
}

#[inline]
fn u32_le(buf: &[u8], off: usize) -> u32 {
    u32::from_le_bytes([buf[off], buf[off + 1], buf[off + 2], buf[off + 3]])
}

#[inline]
fn u64_le(buf: &[u8], off: usize) -> u64 {
    u64::from_le_bytes([
        buf[off],
        buf[off + 1],
        buf[off + 2],
        buf[off + 3],
        buf[off + 4],
        buf[off + 5],
        buf[off + 6],
        buf[off + 7],
    ])
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn formats_ios_27_3_os_version() {
        let info = CacheInfo {
            architecture: "arm64e".into(),
            platform: 2,
            os_version: 1_770_240, // 0x1B0300
            preferred_base: 0x1_8000_0000,
            region_size: 0x1_9e31_8000,
            dyld_header_address: 0x1_8048_3000,
            dyld_entry_address: 0x1_8048_89f0,
            files: vec![],
        };
        assert_eq!(info.os_version_string(), "27.3.0");
    }
}

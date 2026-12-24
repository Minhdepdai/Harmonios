//! In-process Darwin/Mach-O symbol resolver for `lite-runtime` (WP2 + P1).
//!
//! Resolves `LC_DYLD_CHAINED_FIXUPS` and legacy bind imports against:
//! 1. Registered `liblite_runtime.a` C-ABI / ObjC / Darwin thunks (highest precedence)
//! 2. Indexed `dyld_shared_cache` `LC_DYLD_EXPORTS_TRIE` symbols (`index_shared_cache`)
//! 3. Non-garbage undefined-symbol trap fallback (`hm_lite_undefined_symbol_trap`)

use lite_ipc::{FxHashMap, FxHashSet};
use lite_pager::dyld_cache::CacheSet;
use lite_pager::macho::fixups::Import;
use std::collections::HashMap;
use std::fs::File;
use std::io::{Read, Seek, SeekFrom};
use std::path::{Path, PathBuf};
use std::sync::RwLock;

const LC_SEGMENT_64: u32 = 0x19;
const LC_DYLD_INFO_ONLY: u32 = 0x8000_0022;
const LC_DYLD_EXPORTS_TRIE: u32 = 0x8000_0033;
const EXPORT_SYMBOL_FLAGS_REEXPORT: u64 = 0x08;
const MAX_TRIE_BYTES: usize = 16 * 1024 * 1024;
const MAX_TRIE_DEPTH: usize = 128;

#[no_mangle]
pub extern "C" fn hm_lite_undefined_symbol_trap() -> ! {
    eprintln!("[HarmoniosLite][TRAP] invoked unresolved guest import stub");
    #[cfg(target_arch = "aarch64")]
    unsafe {
        core::arch::asm!("brk #0xC000", options(noreturn));
    }
    #[cfg(not(target_arch = "aarch64"))]
    {
        std::process::abort();
    }
}

pub struct SymbolResolver {
    table: RwLock<FxHashMap<String, u64>>,
    unresolved_log: RwLock<Vec<String>>,
    cache: RwLock<Option<CacheSet>>,
    cache_slide: RwLock<u64>,
}

impl Default for SymbolResolver {
    fn default() -> Self {
        Self::new()
    }
}

impl SymbolResolver {
    pub fn new() -> Self {
        let resolver = Self {
            table: RwLock::new(FxHashMap::default()),
            unresolved_log: RwLock::new(Vec::new()),
            cache: RwLock::new(None),
            cache_slide: RwLock::new(0),
        };
        resolver.register_builtin_runtime_symbols();
        resolver
    }

    fn insert_both(map: &mut FxHashMap<String, u64>, name: &str, addr: u64, overwrite: bool) {
        if overwrite {
            map.insert(name.to_string(), addr);
            if let Some(stripped) = name.strip_prefix('_') {
                map.insert(stripped.to_string(), addr);
            }
        } else {
            map.entry(name.to_string()).or_insert(addr);
            if let Some(stripped) = name.strip_prefix('_') {
                map.entry(stripped.to_string()).or_insert(addr);
            }
        }
    }

    fn register_builtin_runtime_symbols(&self) {
        let mut map = self.table.write().unwrap();
        let entries: [(&str, u64); 33] = [
            ("_hm_lite_unfair_lock_wait", crate::hm_lite_unfair_lock_wait as *const () as usize as u64),
            ("_hm_lite_unfair_lock_wake", crate::hm_lite_unfair_lock_wake as *const () as usize as u64),
            ("_os_unfair_lock_lock", crate::hm_lite_unfair_lock_wait as *const () as usize as u64),
            ("_os_unfair_lock_unlock", crate::hm_lite_unfair_lock_wake as *const () as usize as u64),
            ("_hm_lite_dispatch_session_syscall", crate::hm_lite_dispatch_session_syscall as *const () as usize as u64),
            ("_bootstrap_look_up", crate::hm_lite_bootstrap_lookup as *const () as usize as u64),
            ("_CFPreferencesCopyAppValue", crate::hm_lite_prefs_get as *const () as usize as u64),
            ("_CFPreferencesSetAppValue", crate::hm_lite_prefs_set as *const () as usize as u64),
            ("_SecItemAdd", crate::hm_lite_keychain_set as *const () as usize as u64),
            ("_SecItemCopyMatching", crate::hm_lite_keychain_get as *const () as usize as u64),
            ("_objc_msgSend", crate::objc_rt::hm_lite_objc_msg_send_stub as *const () as usize as u64),
            ("_objc_msgSendSuper", crate::objc_rt::hm_lite_objc_msg_send_stub as *const () as usize as u64),
            ("_objc_msgSendSuper2", crate::objc_rt::hm_lite_objc_msg_send_stub as *const () as usize as u64),
            ("_objc_msgSend_stret", crate::objc_rt::hm_lite_objc_msg_send_stub as *const () as usize as u64),
            ("_objc_getClass", crate::objc_rt::hm_lite_objc_get_class as *const () as usize as u64),
            ("_objc_lookUpClass", crate::objc_rt::hm_lite_objc_get_class as *const () as usize as u64),
            ("_objc_alloc", crate::objc_rt::hm_lite_objc_alloc as *const () as usize as u64),
            ("_objc_allocWithZone", crate::objc_rt::hm_lite_objc_alloc_with_zone as *const () as usize as u64),
            ("_class_getName", crate::objc_rt::hm_lite_class_get_name as *const () as usize as u64),
            ("_object_getClass", crate::objc_rt::hm_lite_object_get_class as *const () as usize as u64),
            ("_class_getInstanceMethod", crate::objc_rt::hm_lite_class_get_instance_method as *const () as usize as u64),
            ("_method_getName", crate::objc_rt::hm_lite_method_get_name as *const () as usize as u64),
            ("_sel_registerName", crate::objc_rt::hm_lite_sel_register_name as *const () as usize as u64),
            ("_sel_getName", crate::objc_rt::hm_lite_sel_get_name as *const () as usize as u64),
            ("_objc_retain", crate::objc_rt::hm_lite_objc_retain as *const () as usize as u64),
            ("_objc_release", crate::objc_rt::hm_lite_objc_release as *const () as usize as u64),
            ("_objc_autorelease", crate::objc_rt::hm_lite_objc_autorelease as *const () as usize as u64),
            ("_objc_autoreleasePoolPush", crate::objc_rt::hm_lite_objc_autorelease_pool_push as *const () as usize as u64),
            ("_objc_autoreleasePoolPop", crate::objc_rt::hm_lite_objc_autorelease_pool_pop as *const () as usize as u64),
            ("_objc_retainAutoreleasedReturnValue", crate::objc_rt::hm_lite_objc_retain as *const () as usize as u64),
            ("_objc_unsafeClaimAutoreleasedReturnValue", crate::objc_rt::hm_lite_objc_retain as *const () as usize as u64),
            ("_dispatch_once_f", crate::dispatch_rt::hm_lite_dispatch_once_f as *const () as usize as u64),
            ("_dispatch_get_main_queue", crate::dispatch_rt::hm_lite_dispatch_get_main_queue as *const () as usize as u64),
        ];
        for (name, addr) in entries {
            Self::insert_both(&mut map, name, addr, true);
        }
    }

    /// Registers the live ARM64 assembly `objc_msgSend` thunks from `native-shim`.
    pub fn register_objc_thunks(
        &self,
        msg_send: u64,
        msg_send_super: u64,
        msg_send_super2: u64,
        msg_send_stret: u64,
    ) {
        let mut map = self.table.write().unwrap();
        if msg_send != 0 {
            Self::insert_both(&mut map, "_objc_msgSend", msg_send, true);
        }
        if msg_send_super != 0 {
            Self::insert_both(&mut map, "_objc_msgSendSuper", msg_send_super, true);
        }
        if msg_send_super2 != 0 {
            Self::insert_both(&mut map, "_objc_msgSendSuper2", msg_send_super2, true);
        }
        if msg_send_stret != 0 {
            Self::insert_both(&mut map, "_objc_msgSend_stret", msg_send_stret, true);
        }
    }

    pub fn register_symbol(&self, name: impl Into<String>, address: u64) {
        let key = name.into();
        let mut map = self.table.write().unwrap();
        Self::insert_both(&mut map, &key, address, true);
    }

    pub fn resolve(&self, name: &str) -> Option<u64> {
        let map = self.table.read().unwrap();
        map.get(name)
            .copied()
            .or_else(|| name.strip_prefix('_').and_then(|s| map.get(s).copied()))
    }

    /// Walks every image in `cache`, parses its `LC_DYLD_EXPORTS_TRIE` (`0x8000_0033`)
    /// or legacy `LC_DYLD_INFO_ONLY` (`0x8000_0022`) exports trie from disk without loading
    /// the whole multi-GB cache into memory, and inserts `(name -> mapped address)` with
    /// builtin runtime symbols retaining precedence.
    pub fn index_shared_cache(&self, cache: &CacheSet, mapped_base: u64) -> Result<usize, String> {
        let slide = mapped_base.wrapping_sub(cache.preferred_base);
        let mut open_files: HashMap<PathBuf, File> = HashMap::new();
        let mut discovered: Vec<(String, u64)> = Vec::new();

        for img in &cache.images {
            let Some((file_path, hdr_off)) = cache.file_location(img.address, 32) else {
                continue;
            };
            let trie = match read_image_exports_trie(
                cache,
                file_path,
                hdr_off,
                &mut open_files,
            ) {
                Ok(Some(bytes)) => bytes,
                Ok(None) | Err(_) => continue,
            };
            let base_addr = img.address.wrapping_add(slide);
            walk_export_trie(&trie, base_addr, &mut discovered);
        }

        let mut inserted = 0usize;
        {
            let mut map = self.table.write().unwrap();
            for (name, addr) in discovered {
                if !map.contains_key(&name) {
                    map.insert(name.clone(), addr);
                    if let Some(stripped) = name.strip_prefix('_') {
                        map.entry(stripped.to_string()).or_insert(addr);
                    }
                    inserted += 1;
                }
            }
        }

        *self.cache.write().unwrap() = Some(cache.clone());
        *self.cache_slide.write().unwrap() = slide;
        Ok(inserted)
    }

    pub fn cache_slide(&self) -> u64 {
        *self.cache_slide.read().unwrap()
    }

    pub fn has_indexed_cache(&self) -> bool {
        self.cache.read().unwrap().is_some()
    }

    /// Resolves every import in `imports` to a concrete target address.
    /// Strong imports that are not yet backed by cache/runtime fall back to
    /// `fallback_trap` (when non-zero) and are recorded in `unresolved_symbols()`.
    pub fn resolve_imports(&self, imports: &[Import], fallback_trap: u64) -> Vec<Option<u64>> {
        let mut missing = Vec::new();
        let mut out = Vec::with_capacity(imports.len());
        for imp in imports {
            if let Some(addr) = self.resolve(&imp.name) {
                out.push(Some(addr));
            } else if imp.weak {
                out.push(None);
            } else {
                missing.push(imp.name.clone());
                out.push((fallback_trap != 0).then_some(fallback_trap));
            }
        }
        if !missing.is_empty() {
            let mut log = self.unresolved_log.write().unwrap();
            log.extend(missing);
        }
        out
    }

    pub fn unresolved_symbols(&self) -> Vec<String> {
        self.unresolved_log.read().unwrap().clone()
    }
}

fn read_exact_at(
    path: &Path,
    offset: u64,
    buf: &mut [u8],
    files: &mut HashMap<PathBuf, File>,
) -> Result<(), String> {
    if !files.contains_key(path) {
        let f = File::open(path).map_err(|e| format!("{}: {e}", path.display()))?;
        files.insert(path.to_path_buf(), f);
    }
    let file = files.get_mut(path).unwrap();
    file.seek(SeekFrom::Start(offset))
        .map_err(|e| e.to_string())?;
    file.read_exact(buf).map_err(|e| e.to_string())
}

fn read_image_exports_trie(
    cache: &CacheSet,
    header_file: &Path,
    hdr_off: u64,
    files: &mut HashMap<PathBuf, File>,
) -> Result<Option<Vec<u8>>, String> {
    let mut header = [0u8; 32];
    read_exact_at(header_file, hdr_off, &mut header, files)?;
    let magic = u32::from_le_bytes(header[0..4].try_into().unwrap());
    if magic != 0xfeed_facf {
        return Ok(None);
    }
    let ncmds = u32::from_le_bytes(header[16..20].try_into().unwrap()) as usize;
    let sizeofcmds = u32::from_le_bytes(header[20..24].try_into().unwrap()) as usize;
    if sizeofcmds == 0 || sizeofcmds > 4 * 1024 * 1024 || ncmds > sizeofcmds / 8 {
        return Ok(None);
    }

    let mut cmds = vec![0u8; sizeofcmds];
    read_exact_at(header_file, hdr_off + 32, &mut cmds, files)?;

    let mut linkedit: Option<(u64, u64)> = None; // (vmaddr, fileoff)
    let mut export_range: Option<(u64, usize)> = None;
    let mut pos = 0usize;
    for _ in 0..ncmds {
        if pos + 8 > cmds.len() {
            break;
        }
        let cmd = u32::from_le_bytes(cmds[pos..pos + 4].try_into().unwrap());
        let cmdsize = u32::from_le_bytes(cmds[pos + 4..pos + 8].try_into().unwrap()) as usize;
        if cmdsize < 8 || pos + cmdsize > cmds.len() {
            break;
        }
        match cmd {
            LC_SEGMENT_64 if cmdsize >= 72 => {
                if &cmds[pos + 8..pos + 18] == b"__LINKEDIT" {
                    let vmaddr = u64::from_le_bytes(cmds[pos + 24..pos + 32].try_into().unwrap());
                    let fileoff = u64::from_le_bytes(cmds[pos + 40..pos + 48].try_into().unwrap());
                    linkedit = Some((vmaddr, fileoff));
                }
            }
            LC_DYLD_EXPORTS_TRIE if cmdsize >= 16 => {
                let dataoff = u32::from_le_bytes(cmds[pos + 8..pos + 12].try_into().unwrap()) as u64;
                let datasize = u32::from_le_bytes(cmds[pos + 12..pos + 16].try_into().unwrap()) as usize;
                if datasize > 0 && datasize <= MAX_TRIE_BYTES {
                    export_range = Some((dataoff, datasize));
                }
            }
            LC_DYLD_INFO_ONLY if cmdsize >= 48 && export_range.is_none() => {
                let dataoff = u32::from_le_bytes(cmds[pos + 40..pos + 44].try_into().unwrap()) as u64;
                let datasize = u32::from_le_bytes(cmds[pos + 44..pos + 48].try_into().unwrap()) as usize;
                if datasize > 0 && datasize <= MAX_TRIE_BYTES {
                    export_range = Some((dataoff, datasize));
                }
            }
            _ => {}
        }
        pos += cmdsize;
    }

    let Some((dataoff, datasize)) = export_range else {
        return Ok(None);
    };

    let (trie_file, trie_off): (&Path, u64) = if let Some((le_vm, le_fileoff)) = linkedit {
        if let Some(rel) = dataoff.checked_sub(le_fileoff) {
            if let Some(vm) = le_vm.checked_add(rel) {
                if let Some((f, off)) = cache.file_location(vm, datasize as u64) {
                    (f, off)
                } else {
                    (header_file, dataoff)
                }
            } else {
                (header_file, dataoff)
            }
        } else {
            (header_file, dataoff)
        }
    } else if dataoff < hdr_off {
        (header_file, hdr_off + dataoff)
    } else {
        (header_file, dataoff)
    };

    let mut trie = vec![0u8; datasize];
    if read_exact_at(trie_file, trie_off, &mut trie, files).is_err() {
        // Fallback: relative to Mach-O header offset if standalone synthetic image
        read_exact_at(header_file, hdr_off + dataoff, &mut trie, files)?;
    }
    Ok(Some(trie))
}

fn read_uleb128(data: &[u8], pos: &mut usize) -> Option<u64> {
    let mut result = 0u64;
    let mut shift = 0u32;
    while *pos < data.len() {
        let byte = data[*pos];
        *pos += 1;
        if shift >= 63 && byte > 1 {
            return None;
        }
        result |= u64::from(byte & 0x7f) << shift;
        if (byte & 0x80) == 0 {
            return Some(result);
        }
        shift += 7;
    }
    None
}

fn walk_export_trie(trie: &[u8], image_base: u64, out: &mut Vec<(String, u64)>) {
    let mut visited = FxHashSet::default();
    let mut prefix = String::new();
    walk_node(trie, 0, 0, &mut prefix, image_base, &mut visited, out);
}

fn walk_node(
    trie: &[u8],
    node_off: usize,
    depth: usize,
    prefix: &mut String,
    image_base: u64,
    visited: &mut FxHashSet<usize>,
    out: &mut Vec<(String, u64)>,
) {
    if depth >= MAX_TRIE_DEPTH || node_off >= trie.len() || !visited.insert(node_off) {
        return;
    }
    let mut pos = node_off;
    let Some(terminal_size) = read_uleb128(trie, &mut pos) else {
        return;
    };
    let children_start = pos.saturating_add(terminal_size as usize);
    if terminal_size > 0 && children_start <= trie.len() {
        let mut tpos = pos;
        if let Some(flags) = read_uleb128(trie, &mut tpos) {
            if (flags & EXPORT_SYMBOL_FLAGS_REEXPORT) == 0 {
                if let Some(sym_off) = read_uleb128(trie, &mut tpos) {
                    if !prefix.is_empty() {
                        out.push((prefix.clone(), image_base.wrapping_add(sym_off)));
                    }
                }
            }
        }
    }

    pos = children_start;
    if pos >= trie.len() {
        return;
    }
    let child_count = trie[pos] as usize;
    pos += 1;
    let orig_len = prefix.len();
    for _ in 0..child_count {
        let edge_start = pos;
        while pos < trie.len() && trie[pos] != 0 {
            pos += 1;
        }
        if pos >= trie.len() {
            break;
        }
        let Ok(edge) = std::str::from_utf8(&trie[edge_start..pos]) else {
            break;
        };
        pos += 1; // skip NUL
        let Some(next_off) = read_uleb128(trie, &mut pos) else {
            break;
        };
        prefix.push_str(edge);
        walk_node(
            trie,
            next_off as usize,
            depth + 1,
            prefix,
            image_base,
            visited,
            out,
        );
        prefix.truncate(orig_len);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use lite_pager::dyld_cache::{CacheFile, CachedImage, Mapping};
    use std::fs;
    use std::time::{SystemTime, UNIX_EPOCH};

    fn write_uleb(buf: &mut Vec<u8>, mut val: u64) {
        loop {
            let mut b = (val & 0x7f) as u8;
            val >>= 7;
            if val != 0 {
                b |= 0x80;
            }
            buf.push(b);
            if val == 0 {
                break;
            }
        }
    }

    #[test]
    fn resolves_builtin_and_registered_symbols_with_fallback_trap() {
        let resolver = SymbolResolver::new();
        assert!(resolver.resolve("_os_unfair_lock_lock").is_some());
        assert!(resolver.resolve("bootstrap_look_up").is_some());
        assert!(resolver.resolve("_objc_msgSend").is_some());

        resolver.register_symbol("_UIApplicationMain", 0x1_9000_1234);
        let imports = vec![
            Import {
                name: "_UIApplicationMain".to_string(),
                library_ordinal: 1,
                weak: false,
                addend: 0,
            },
            Import {
                name: "_OptionalWeakSym".to_string(),
                library_ordinal: 1,
                weak: true,
                addend: 0,
            },
            Import {
                name: "_UnknownStrongSym".to_string(),
                library_ordinal: 1,
                weak: false,
                addend: 0,
            },
        ];

        let trap = 0xdead_0000u64;
        let bound = resolver.resolve_imports(&imports, trap);
        assert_eq!(bound, vec![Some(0x1_9000_1234), None, Some(trap)]);
        assert_eq!(resolver.unresolved_symbols(), vec!["_UnknownStrongSym".to_string()]);
    }

    #[test]
    fn indexes_synthetic_dyld_cache_exports_trie_and_preserves_builtin_precedence() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("lite_sym_cache_{nanos}"));
        fs::create_dir_all(&dir).unwrap();
        let cache_file_path = dir.join("dyld_shared_cache_arm64");

        // Build a synthetic export trie containing `_UIApplicationMain` @ 0x4560
        // and `_objc_msgSend` @ 0x9990 (which must NOT override builtin `_objc_msgSend`).
        // Root node @0: terminal=0, children=1, edge="_" -> node @child1
        let mut child1 = Vec::new();
        write_uleb(&mut child1, 0); // non-terminal
        child1.push(2); // 2 children: "UIApplicationMain", "objc_msgSend"

        let mut leaf_ui = Vec::new();
        let mut ui_payload = Vec::new();
        write_uleb(&mut ui_payload, 0); // flags = 0
        write_uleb(&mut ui_payload, 0x4560); // offset = 0x4560
        write_uleb(&mut leaf_ui, ui_payload.len() as u64);
        leaf_ui.extend_from_slice(&ui_payload);
        leaf_ui.push(0); // 0 children

        let mut leaf_msg = Vec::new();
        let mut msg_payload = Vec::new();
        write_uleb(&mut msg_payload, 0);
        write_uleb(&mut msg_payload, 0x9990);
        write_uleb(&mut leaf_msg, msg_payload.len() as u64);
        leaf_msg.extend_from_slice(&msg_payload);
        leaf_msg.push(0);

        // Compute root size (5 bytes: 0, 1, '_', 0, child1_off=5)
        let root_len = 5usize;
        let child1_off = root_len;
        // Rough layout: fix child1 offsets directly
        // child1 has: 0x00, 0x02, "UIApplicationMain\0" (18), uleb(off_ui), "objc_msgSend\0" (13), uleb(off_msg)
        let approx_child1_len = 2 + 18 + 1 + 13 + 1;
        let off_ui = child1_off + approx_child1_len;
        let off_msg = off_ui + leaf_ui.len();

        let mut trie = Vec::new();
        trie.push(0); // root terminal = 0
        trie.push(1); // root 1 child
        trie.extend_from_slice(b"_\0");
        write_uleb(&mut trie, child1_off as u64);
        assert_eq!(trie.len(), child1_off);

        trie.push(0); // child1 terminal = 0
        trie.push(2); // 2 children
        trie.extend_from_slice(b"UIApplicationMain\0");
        write_uleb(&mut trie, off_ui as u64);
        trie.extend_from_slice(b"objc_msgSend\0");
        write_uleb(&mut trie, off_msg as u64);
        assert_eq!(trie.len(), off_ui);

        trie.extend_from_slice(&leaf_ui);
        assert_eq!(trie.len(), off_msg);
        trie.extend_from_slice(&leaf_msg);

        // Build synthetic cache file: Mach-O header @ 0x0, LC_DYLD_EXPORTS_TRIE @ 0x20..0x30, trie @ 0x100
        let trie_off = 0x100u32;
        let mut file_bytes = vec![0u8; trie_off as usize + trie.len()];
        file_bytes[0..4].copy_from_slice(&0xfeed_facfu32.to_le_bytes());
        file_bytes[4..8].copy_from_slice(&0x0100_000cu32.to_le_bytes()); // ARM64
        file_bytes[12..16].copy_from_slice(&6u32.to_le_bytes()); // MH_DYLIB
        file_bytes[16..20].copy_from_slice(&1u32.to_le_bytes()); // ncmds = 1
        file_bytes[20..24].copy_from_slice(&16u32.to_le_bytes()); // sizeofcmds = 16
        // Load command 0: LC_DYLD_EXPORTS_TRIE
        file_bytes[32..36].copy_from_slice(&LC_DYLD_EXPORTS_TRIE.to_le_bytes());
        file_bytes[36..40].copy_from_slice(&16u32.to_le_bytes());
        file_bytes[40..44].copy_from_slice(&trie_off.to_le_bytes());
        file_bytes[44..48].copy_from_slice(&(trie.len() as u32).to_le_bytes());
        file_bytes[trie_off as usize..].copy_from_slice(&trie);
        fs::write(&cache_file_path, &file_bytes).unwrap();

        let preferred_base = 0x1_8000_0000u64;
        let cache = CacheSet {
            architecture: "arm64".to_string(),
            platform: 2,
            os_version: 0,
            preferred_base,
            region_size: 0x10_0000,
            dyld_header_address: preferred_base,
            dyld_entry_address: 0,
            files: vec![CacheFile {
                path: cache_file_path,
                uuid: "00".repeat(16),
                size: file_bytes.len() as u64,
                mappings: vec![Mapping {
                    address: preferred_base,
                    size: file_bytes.len() as u64,
                    file_offset: 0,
                    max_protection: 5,
                    protection: 5,
                    slide_info_offset: 0,
                    slide_info_size: 0,
                    flags: 0,
                    slide_version: None,
                }],
            }],
            images: vec![CachedImage {
                address: preferred_base,
                path: "/System/Library/Frameworks/UIKit.framework/UIKit".to_string(),
            }],
        };

        let resolver = SymbolResolver::new();
        let builtin_msg_send = resolver.resolve("_objc_msgSend").unwrap();
        let mapped_base = preferred_base + 0x2000_0000;
        let count = resolver.index_shared_cache(&cache, mapped_base).unwrap();
        assert_eq!(count, 1); // Only _UIApplicationMain added; _objc_msgSend kept builtin
        assert_eq!(
            resolver.resolve("_UIApplicationMain"),
            Some(mapped_base + 0x4560)
        );
        assert_eq!(resolver.resolve("_objc_msgSend"), Some(builtin_msg_send));

        let _ = fs::remove_dir_all(&dir);
    }
}

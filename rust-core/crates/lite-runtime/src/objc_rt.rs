//! Objective-C runtime primitives (WP3):
//! - Selector interning (`sel_registerName`, `sel_getName`)
//! - Autorelease pool frames & ARC refcounting stubs
//! - `hm_lite_objc_lookup_imp` / `hm_lite_objc_lookup_imp_super` walking
//!   `class_t -> class_rw_t/class_ro_t -> method_list_t` (classic & small/relative)
//!   with lock-protected `FxHashMap<(usize, usize), usize>` cache.

use lite_ipc::FxHashMap;
use std::cell::RefCell;
use std::ffi::{c_char, c_void, CStr, CString};
use std::sync::{OnceLock, RwLock};

const FLAG_SMALL_METHOD_LIST: u32 = 0x8000_0000;
const RW_REALIZED_OR_RO_FLAG: usize = 0x1;
const MAX_SUPERCLASS_DEPTH: usize = 64;
const MAX_METHODS_PER_LIST: u32 = 65_536;

static SEL_TABLE: OnceLock<RwLock<FxHashMap<String, &'static CStr>>> = OnceLock::new();
static IMP_CACHE: OnceLock<RwLock<FxHashMap<(usize, usize), usize>>> = OnceLock::new();

fn sel_table() -> &'static RwLock<FxHashMap<String, &'static CStr>> {
    SEL_TABLE.get_or_init(|| RwLock::new(FxHashMap::default()))
}

fn imp_cache() -> &'static RwLock<FxHashMap<(usize, usize), usize>> {
    IMP_CACHE.get_or_init(|| RwLock::new(FxHashMap::default()))
}

thread_local! {
    static AUTORELEASE_POOLS: RefCell<Vec<usize>> = const { RefCell::new(Vec::new()) };
}

/// Abstract memory reader so `lookup_imp_with_reader` can operate on both live
/// process memory (`ProcessMemory`) and host synthetic buffers in unit tests.
pub trait ObjCMemory {
    fn read_u32(&self, addr: usize) -> Option<u32>;
    fn read_i32(&self, addr: usize) -> Option<i32>;
    fn read_u64(&self, addr: usize) -> Option<u64>;
    fn cstr_eq(&self, addr: usize, target: &str) -> bool;
}

struct LiveProcessMemory;

impl ObjCMemory for LiveProcessMemory {
    #[inline]
    fn read_u32(&self, addr: usize) -> Option<u32> {
        if addr < 0x1000 || (addr & 3) != 0 {
            return None;
        }
        Some(unsafe { std::ptr::read(addr as *const u32) })
    }

    #[inline]
    fn read_i32(&self, addr: usize) -> Option<i32> {
        if addr < 0x1000 || (addr & 3) != 0 {
            return None;
        }
        Some(unsafe { std::ptr::read(addr as *const i32) })
    }

    #[inline]
    fn read_u64(&self, addr: usize) -> Option<u64> {
        if addr < 0x1000 || (addr & 7) != 0 {
            return None;
        }
        Some(unsafe { std::ptr::read(addr as *const u64) })
    }

    #[inline]
    fn cstr_eq(&self, addr: usize, target: &str) -> bool {
        if addr < 0x1000 {
            return false;
        }
        let Ok(s) = (unsafe { CStr::from_ptr(addr as *const c_char) }).to_str() else {
            return false;
        };
        s == target
    }
}

/// Resolves `class_ro_t*` from `class_t.data` (handling either direct `class_ro_t*`
/// or realized `class_rw_t*` at `data + 8`).
fn resolve_class_ro(mem: &dyn ObjCMemory, data_bits: usize) -> Option<usize> {
    let data_ptr = data_bits & !0x7usize;
    if data_ptr == 0 {
        return None;
    }
    // On realized arm64 class_rw_t: flags(u32@0), version(u32@4), ro(u64@8).
    // Heuristic: if data_bits has low tag bits cleared or points to class_rw_t whose @8 is a valid
    // ro pointer with a valid baseMethodList, inspect @8 when `(data_bits & RW_REALIZED_OR_RO_FLAG) != 0`.
    if (data_bits & RW_REALIZED_OR_RO_FLAG) != 0 {
        if let Some(ro) = mem.read_u64(data_ptr + 8) {
            if ro != 0 {
                return Some((ro as usize) & !0x7usize);
            }
        }
    }
    Some(data_ptr)
}

fn find_imp_in_method_list(mem: &dyn ObjCMemory, list_addr: usize, sel_name: &str) -> Option<usize> {
    if list_addr == 0 {
        return None;
    }
    let entsize_and_flags = mem.read_u32(list_addr)?;
    let count = mem.read_u32(list_addr + 4)?.min(MAX_METHODS_PER_LIST);
    let is_small = (entsize_and_flags & FLAG_SMALL_METHOD_LIST) != 0;
    let entsize = (entsize_and_flags & 0x00FF_FFFF) as usize;
    let entries_base = list_addr + 8;

    if is_small {
        let stride = if entsize >= 12 { entsize } else { 12 };
        for i in 0..(count as usize) {
            let entry = entries_base + i * stride;
            let name_rel = mem.read_i32(entry)?;
            // In small method lists, name_rel points either to a SEL ref slot or directly to C string.
            let name_target = (entry as isize).wrapping_add(name_rel as isize) as usize;
            let matched = mem.cstr_eq(name_target, sel_name)
                || mem
                    .read_u64(name_target)
                    .is_some_and(|deref| mem.cstr_eq(deref as usize, sel_name));
            if matched {
                let imp_field = entry + 8;
                let imp_rel = mem.read_i32(imp_field)?;
                let imp = (imp_field as isize).wrapping_add(imp_rel as isize) as usize;
                if imp != 0 {
                    return Some(imp);
                }
            }
        }
    } else {
        let stride = if entsize >= 24 { entsize } else { 24 };
        for i in 0..(count as usize) {
            let entry = entries_base + i * stride;
            let name_ptr = mem.read_u64(entry)? as usize;
            if mem.cstr_eq(name_ptr, sel_name) {
                let imp = mem.read_u64(entry + 16)? as usize;
                if imp != 0 {
                    return Some(imp);
                }
            }
        }
    }
    None
}

/// Walks the Objective-C `class_t -> superclass` chain to resolve `sel_name`.
pub fn lookup_imp_for_class(
    mem: &dyn ObjCMemory,
    start_class: usize,
    sel_key: usize,
    sel_name: &str,
    cache: &RwLock<FxHashMap<(usize, usize), usize>>,
) -> usize {
    if start_class == 0 || sel_name.is_empty() {
        return 0;
    }

    if let Some(&cached) = cache.read().unwrap().get(&(start_class, sel_key)) {
        return cached;
    }

    let mut cur_class = start_class;
    let mut found_imp = 0usize;
    for _ in 0..MAX_SUPERCLASS_DEPTH {
        if cur_class == 0 {
            break;
        }
        let Some(data_bits) = mem.read_u64(cur_class + 32) else {
            break;
        };
        if let Some(ro_addr) = resolve_class_ro(mem, data_bits as usize) {
            if let Some(method_list_addr) = mem.read_u64(ro_addr + 32) {
                if let Some(imp) = find_imp_in_method_list(mem, method_list_addr as usize, sel_name) {
                    found_imp = imp;
                    break;
                }
            }
        }
        cur_class = mem.read_u64(cur_class + 8).unwrap_or(0) as usize;
    }

    if found_imp != 0 {
        cache
            .write()
            .unwrap()
            .insert((start_class, sel_key), found_imp);
    }
    found_imp
}

/// Looks up the IMP for `(obj, sel)` in live memory (called by `objc_msg_send.S`).
/// Returns `0` for `nil` objects or unresolved selectors.
#[no_mangle]
pub unsafe extern "C" fn hm_lite_objc_lookup_imp(
    obj: *const u8,
    sel: *const c_char,
) -> *const c_void {
    if obj.is_null() || sel.is_null() {
        return std::ptr::null();
    }
    let Ok(sel_name) = CStr::from_ptr(sel).to_str() else {
        return std::ptr::null();
    };
    let mem = LiveProcessMemory;
    let Some(isa_raw) = mem.read_u64(obj as usize) else {
        return std::ptr::null();
    };
    let class_ptr = (isa_raw as usize) & 0x0000_FFFF_FFFF_FFF8;
    let imp = lookup_imp_for_class(&mem, class_ptr, sel as usize, sel_name, imp_cache());
    imp as *const c_void
}

/// Looks up the IMP for `objc_msgSendSuper(struct objc_super*, sel)` where
/// `objc_super` is `{ id receiver @0, Class super_class @8 }`.
#[no_mangle]
pub unsafe extern "C" fn hm_lite_objc_lookup_imp_super(
    super_info: *const u8,
    sel: *const c_char,
) -> *const c_void {
    if super_info.is_null() || sel.is_null() {
        return std::ptr::null();
    }
    let Ok(sel_name) = CStr::from_ptr(sel).to_str() else {
        return std::ptr::null();
    };
    let mem = LiveProcessMemory;
    let receiver = mem.read_u64(super_info as usize).unwrap_or(0);
    if receiver == 0 {
        return std::ptr::null();
    }
    let super_class = mem.read_u64(super_info as usize + 8).unwrap_or(0) as usize;
    let imp = lookup_imp_for_class(&mem, super_class, sel as usize, sel_name, imp_cache());
    imp as *const c_void
}

/// Fallback C-ABI `objc_msgSend` stub used in host tests or before asm thunks register.
#[no_mangle]
pub extern "C" fn hm_lite_objc_msg_send_stub(_obj: *mut c_void, _sel: *const c_char) -> *mut c_void {
    std::ptr::null_mut()
}

#[no_mangle]
pub unsafe extern "C" fn hm_lite_sel_register_name(name: *const c_char) -> *const c_char {
    if name.is_null() {
        return std::ptr::null();
    }
    let Ok(s) = CStr::from_ptr(name).to_str() else {
        return std::ptr::null();
    };
    {
        let guard = sel_table().read().unwrap();
        if let Some(existing) = guard.get(s) {
            return existing.as_ptr();
        }
    }
    let mut guard = sel_table().write().unwrap();
    if let Some(existing) = guard.get(s) {
        return existing.as_ptr();
    }
    let leaked: &'static CStr = Box::leak(CString::new(s).unwrap().into_boxed_c_str());
    let ptr = leaked.as_ptr();
    guard.insert(s.to_string(), leaked);
    ptr
}

#[no_mangle]
pub extern "C" fn hm_lite_sel_get_name(sel: *const c_char) -> *const c_char {
    if sel.is_null() {
        return c"<null selector>".as_ptr();
    }
    sel
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_retain(obj: *mut c_void) -> *mut c_void {
    obj
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_release(_obj: *mut c_void) {}

#[no_mangle]
pub extern "C" fn hm_lite_objc_autorelease(obj: *mut c_void) -> *mut c_void {
    obj
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_autorelease_pool_push() -> *mut c_void {
    AUTORELEASE_POOLS.with(|pools| {
        let mut p = pools.borrow_mut();
        let depth = p.len() + 1;
        p.push(depth);
        depth as *mut c_void
    })
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_autorelease_pool_pop(token: *mut c_void) {
    let target_depth = token as usize;
    AUTORELEASE_POOLS.with(|pools| {
        let mut p = pools.borrow_mut();
        if target_depth == 0 {
            p.pop();
        } else {
            while let Some(&top) = p.last() {
                p.pop();
                if top <= target_depth {
                    break;
                }
            }
        }
    });
}

#[no_mangle]
pub unsafe extern "C" fn hm_lite_objc_get_class(name: *const c_char) -> *const c_void {
    if !name.is_null() {
        if let Ok(s) = CStr::from_ptr(name).to_str() {
            eprintln!("[HarmoniosLite][ObjC] objc_getClass/lookUpClass stub miss: {s}");
        }
    }
    std::ptr::null()
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_alloc(_cls: *const c_void) -> *mut c_void {
    std::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn hm_lite_objc_alloc_with_zone(_cls: *const c_void, _zone: *mut c_void) -> *mut c_void {
    std::ptr::null_mut()
}

#[no_mangle]
pub extern "C" fn hm_lite_object_get_class(obj: *const u8) -> *const c_void {
    if obj.is_null() {
        return std::ptr::null();
    }
    let mem = LiveProcessMemory;
    mem.read_u64(obj as usize)
        .map(|isa| ((isa as usize) & 0x0000_FFFF_FFFF_FFF8) as *const c_void)
        .unwrap_or(std::ptr::null())
}

#[no_mangle]
pub extern "C" fn hm_lite_class_get_name(cls: *const u8) -> *const c_char {
    if cls.is_null() {
        return c"nil".as_ptr();
    }
    let mem = LiveProcessMemory;
    if let Some(data_bits) = mem.read_u64(cls as usize + 32) {
        if let Some(ro_addr) = resolve_class_ro(&mem, data_bits as usize) {
            if let Some(name_ptr) = mem.read_u64(ro_addr + 24) {
                if name_ptr >= 0x1000 {
                    return name_ptr as *const c_char;
                }
            }
        }
    }
    c"UnknownClass".as_ptr()
}

#[no_mangle]
pub extern "C" fn hm_lite_class_get_instance_method(
    _cls: *const c_void,
    _sel: *const c_char,
) -> *const c_void {
    std::ptr::null()
}

#[no_mangle]
pub extern "C" fn hm_lite_method_get_name(method: *const u8) -> *const c_char {
    if method.is_null() {
        return std::ptr::null();
    }
    let mem = LiveProcessMemory;
    mem.read_u64(method as usize)
        .map(|p| p as *const c_char)
        .unwrap_or(std::ptr::null())
}

#[cfg(test)]
mod tests {
    use super::*;

    struct SliceMemory {
        base: usize,
        buf: Vec<u8>,
    }

    impl SliceMemory {
        fn new(base: usize, size: usize) -> Self {
            Self {
                base,
                buf: vec![0u8; size],
            }
        }

        fn write_u32(&mut self, addr: usize, val: u32) {
            let off = addr - self.base;
            self.buf[off..off + 4].copy_from_slice(&val.to_le_bytes());
        }

        fn write_u64(&mut self, addr: usize, val: u64) {
            let off = addr - self.base;
            self.buf[off..off + 8].copy_from_slice(&val.to_le_bytes());
        }

        fn write_cstr(&mut self, addr: usize, s: &str) {
            let off = addr - self.base;
            let bytes = s.as_bytes();
            self.buf[off..off + bytes.len()].copy_from_slice(bytes);
            self.buf[off + bytes.len()] = 0;
        }
    }

    impl ObjCMemory for SliceMemory {
        fn read_u32(&self, addr: usize) -> Option<u32> {
            let off = addr.checked_sub(self.base)?;
            let slice = self.buf.get(off..off + 4)?;
            Some(u32::from_le_bytes(slice.try_into().unwrap()))
        }

        fn read_i32(&self, addr: usize) -> Option<i32> {
            self.read_u32(addr).map(|v| v as i32)
        }

        fn read_u64(&self, addr: usize) -> Option<u64> {
            let off = addr.checked_sub(self.base)?;
            let slice = self.buf.get(off..off + 8)?;
            Some(u64::from_le_bytes(slice.try_into().unwrap()))
        }

        fn cstr_eq(&self, addr: usize, target: &str) -> bool {
            let Some(off) = addr.checked_sub(self.base) else {
                return false;
            };
            let Some(tail) = self.buf.get(off..) else {
                return false;
            };
            let Some(nul) = tail.iter().position(|&b| b == 0) else {
                return false;
            };
            std::str::from_utf8(&tail[..nul]).is_ok_and(|s| s == target)
        }
    }

    #[test]
    fn selector_interning_returns_canonical_pointer() {
        let a = CString::new("viewDidLoad").unwrap();
        let b = CString::new("viewDidLoad").unwrap();
        let s1 = unsafe { hm_lite_sel_register_name(a.as_ptr()) };
        let s2 = unsafe { hm_lite_sel_register_name(b.as_ptr()) };
        assert_eq!(s1, s2);
        let name = unsafe { CStr::from_ptr(hm_lite_sel_get_name(s1)) }
            .to_str()
            .unwrap();
        assert_eq!(name, "viewDidLoad");
    }

    #[test]
    fn autorelease_pool_push_pop_roundtrip() {
        let t1 = hm_lite_objc_autorelease_pool_push();
        let t2 = hm_lite_objc_autorelease_pool_push();
        assert_ne!(t1, t2);
        hm_lite_objc_autorelease_pool_pop(t1);
    }

    #[test]
    fn lookup_imp_resolves_direct_superclass_and_cache() {
        let base = 0x1_0000_0000usize;
        let mut mem = SliceMemory::new(base, 0x2000);

        let sel_init = base + 0x100;
        let sel_draw = base + 0x120;
        let sel_missing = base + 0x140;
        mem.write_cstr(sel_init, "init");
        mem.write_cstr(sel_draw, "drawRect:");
        mem.write_cstr(sel_missing, "missingMethod");

        // Superclass (NSObject) @ base+0x200 -> ro @ base+0x300 -> method_list @ base+0x400
        let super_cls = base + 0x200;
        let super_ro = base + 0x300;
        let super_ml = base + 0x400;
        mem.write_u64(super_cls + 8, 0); // superclass = nil
        mem.write_u64(super_cls + 32, super_ro as u64); // direct class_ro_t*
        mem.write_u64(super_ro + 32, super_ml as u64);
        mem.write_u32(super_ml, 24); // classic entsize=24
        mem.write_u32(super_ml + 4, 1); // count=1
        mem.write_u64(super_ml + 8, sel_init as u64);
        mem.write_u64(super_ml + 24, 0x1_0000_AAA0);

        // Subclass (UIView) @ base+0x500 -> rw @ base+0x600 (data|=1) -> ro @ base+0x700 -> ml @ base+0x800
        let sub_cls = base + 0x500;
        let sub_rw = base + 0x600;
        let sub_ro = base + 0x700;
        let sub_ml = base + 0x800;
        mem.write_u64(sub_cls + 8, super_cls as u64);
        mem.write_u64(sub_cls + 32, (sub_rw | 1) as u64);
        mem.write_u64(sub_rw + 8, sub_ro as u64);
        mem.write_u64(sub_ro + 32, sub_ml as u64);
        mem.write_u32(sub_ml, 24);
        mem.write_u32(sub_ml + 4, 1);
        mem.write_u64(sub_ml + 8, sel_draw as u64);
        mem.write_u64(sub_ml + 24, 0x1_0000_BBB0);

        let local_cache: RwLock<FxHashMap<(usize, usize), usize>> =
            RwLock::new(FxHashMap::default());

        // Direct method on subclass
        assert_eq!(
            lookup_imp_for_class(&mem, sub_cls, 1, "drawRect:", &local_cache),
            0x1_0000_BBB0
        );
        // Inherited method via superclass walk
        assert_eq!(
            lookup_imp_for_class(&mem, sub_cls, 2, "init", &local_cache),
            0x1_0000_AAA0
        );
        // Cache hit verified by removing superclass pointer on a repeat call
        mem.write_u64(sub_cls + 8, 0);
        assert_eq!(
            lookup_imp_for_class(&mem, sub_cls, 2, "init", &local_cache),
            0x1_0000_AAA0
        );
        // Missing method and nil class return 0
        assert_eq!(
            lookup_imp_for_class(&mem, sub_cls, 3, "missingMethod", &local_cache),
            0
        );
        assert_eq!(
            lookup_imp_for_class(&mem, 0, 1, "drawRect:", &local_cache),
            0
        );
    }
}

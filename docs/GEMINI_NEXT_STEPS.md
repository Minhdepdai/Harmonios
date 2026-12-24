# HarmoniosLite — Next Steps for Gemini (v2)

> Read `docs/GEMINI_TECH_SPEC.md` first — it is still valid for overall architecture.
> This file only covers **the 3 blockers to fix next**, with exact APIs/data layouts taken from the current repo (verified).

**Baseline to keep green at all times:** `cargo test --workspace` currently passes **91/91**. Do not break it; add tests for every step.

---

## Where things stand after Gemini's first pass

| Item | Status |
|---|---|
| `launchGuest` wired ArkTS → C++ | ✅ Done (`StandalonePage.ets`, `Index.ets`, `index.d.ts`, 4-slide fallback in `guest_exec_shim.cpp`) |
| `SymbolResolver` (21 builtin thunks + trap fallback) | ✅ Exists — but **does NOT index dyld_shared_cache** |
| `objc_rt.rs` (sel_registerName, ARC no-op, pool) | ✅ Exists — but **no `objc_msgSend`** |
| `dispatch_rt.rs` (`dispatch_once_f`, main_queue stub) | ✅ Exists |
| `FxHashMap` in bootstrap | ✅ Done |
| `Cargo.toml`: `panic="abort"`, `strip=true` | ✅ Done |
| Cache mmap, exports-trie index, objc_msgSend, UIKit/render, network, deeper perf | ❌ Not started |

**Bottom line:** the next 3 tasks below are independent and can be done in parallel.

---

## Priority 1 — Index dyld_shared_cache symbols into `SymbolResolver` (finish WP2)

### What already exists (do not rewrite)

`rust-core/crates/lite-pager/src/dyld_cache.rs`:

```rust
pub struct CacheSet {
    pub architecture: String,
    pub platform: u32,
    pub os_version: u32,
    pub preferred_base: u64,
    pub region_size: u64,
    pub dyld_header_address: u64,
    pub dyld_entry_address: u64,
    pub files: Vec<CacheFile>,     // primary + subcaches
    pub images: Vec<CachedImage>,  // { address: u64, path: String }
}
pub struct CachedImage { pub address: u64, pub path: String }
impl CacheSet {
    pub fn contains(&self, address: u64, size: u64, protection: u32) -> bool;
    pub fn file_location(&self, address: u64, size: u64) -> Option<(&Path, u64)>; // file + file offset for a VM range
}
pub fn read(path: &Path) -> Result<CacheSet, String>;   // already parses mappings, subcaches, images
```

`rust-core/crates/lite-pager/src/macho/fixups.rs`:

```rust
pub struct Import { pub library_ordinal: i32, pub name: String, pub weak: bool, pub addend: i64 }
pub struct Plan { pub preferred_base: u64, pub imports: Vec<Import>, pub fixups: Vec<Fixup>, ... }
```

### What to do

**A. Add cache state + index API to `SymbolResolver`** (`rust-core/crates/lite-runtime/src/symbols.rs`):

```rust
use lite_pager::dyld_cache::CacheSet;

pub struct SymbolResolver {
    table: RwLock<FxHashMap<String, u64>>,
    unresolved_log: RwLock<Vec<String>>,
    cache: RwLock<Option<CacheSet>>,   // NEW
    cache_slide: RwLock<u64>,          // NEW: actual mapped_base - preferred_base
}

impl SymbolResolver {
    /// Walk every image in `cache`, parse its LC_DYLD_EXPORTS_TRIE (0x8000_0033),
    /// and insert (name -> mapped address) into `table`.
    pub fn index_shared_cache(&self, cache: &CacheSet, mapped_base: u64) -> Result<usize, String>;
}
```

- Precedence: builtin thunks (already in `table`) must win over cache entries. Easiest: index cache with `map.entry(name).or_insert(addr)`.
- Address of a symbol = `image.address + trie_offset + (mapped_base - cache.preferred_base)`. Use the same slide you used in P3 when mmap'ing.

**B. Read the exports trie.** For each `CachedImage`:
1. Locate the image's Mach-O header via `cache.file_location(image.address, 4)` → (file path, file offset of image).
2. Read Mach-O header + load commands from that file at that offset; find `LC_DYLD_EXPORTS_TRIE` (cmd `0x8000_0033`): fields `dataoff` (u32 @ +8), `datasize` (u32 @ +12). (Also accept `LC_DYLD_INFO_ONLY` `0x80000022` `export_off`/`export_size` at +40/+44 — legacy.)
3. Read `datasize` bytes at `dataoff` from the same file and walk the trie:
   - node: `terminalSize = uleb128`, then if terminalSize > 0: terminal flags = uleb128; flags & 0x08 (EXPORT_SYMBOL_FLAGS_REEXPORT) → skip (or recurse later); else address = uleb128 (offset from image base).
   - `childCount = u8`; repeat childCount times: `edge` = NUL-terminated string; `nodeOffset = uleb128` (relative to start of trie data).
   - recursion with a visited-set / depth limit (trie can be deep; guard malformed data).
4. Symbol name is the concatenation of edges from root. Insert `name -> mapped_base_of_image + address`.

**C. Do NOT read multi-GB cache into memory.** Use `File` + `seek`/`read_exact` (or `read_at`) for just the header, load commands, and trie bytes of each image. 7 GB cache → hundreds of images → keep it fast: read the minimal slices.

**D. Where to call it.** In `hm_lite_load_shared_cache` (`lite-runtime/src/lib.rs`, currently ~line 400), after `dyld_cache::read(path)?` succeeds, call:
```rust
let mapped_base = self.ensure_shared_cache_mapped(&cache)?; // see Priority 3
self.symbols.index_shared_cache(&cache, mapped_base)?;
```
(Until Priority 3 is done, you may pass `cache.preferred_base` and index only for tests.)

**E. Tests (host, no device needed):**
- Build a tiny synthetic `CacheSet` (construct `CacheSet { .. }` directly — all fields are `pub`) + a temp Mach-O file with a minimal exports trie; assert `index_shared_cache` returns N and `resolve("_mySymbol")` returns `image.address + offset`.
- Assert builtin precedence: `resolve("_objc_msgSend")` still returns the builtin thunk after indexing.

---

## Priority 2 — Implement `objc_msgSend` + minimal class/method lookup (WP3 core)

### Why

Every real ObjC app calls `objc_msgSend(id, SEL, ...)` constantly. It is **not in the builtin list** and not in cache yet → the guest hits `brk #0xC000` at the first message send. You need:

1. An `objc_msgSend` thunk with correct arm64 ABI (x0=self, x1=sel, x2..=args; result in x0; **must preserve x2..x7 and x8** across any C helper call because they are caller-saved in AAPCS64).
2. `lookup_imp(self, sel) -> usize` in Rust that reads class/method data from guest Mach-O `__objc_*` sections.

### 2.1 Thunk (assembly — put in a new file `native-shim/src/objc_msg_send.S`, add to CMake `harmonios_lite` target)

```asm
// void *objc_msgSend(id self, SEL sel, ...)
    .text
    .p2align 2
    .global _objc_msgSend
    .type _objc_msgSend, %function
_objc_msgSend:
    // save x0..x8 (args + struct-return pointer) — 9 regs x 16-byte slots
    sub  sp, sp, #144
    stp  x0, x1, [sp, #0]
    stp  x2, x3, [sp, #16]
    stp  x4, x5, [sp, #32]
    stp  x6, x7, [sp, #48]
    stp  x8, x9, [sp, #64]

    bl   hm_lite_objc_lookup_imp   // C ABI: x0 = self, x1 = sel -> x0 = IMP

    mov  x9, x0                    // IMP
    ldp  x0, x1, [sp, #0]
    ldp  x2, x3, [sp, #16]
    ldp  x4, x5, [sp, #32]
    ldp  x6, x7, [sp, #48]
    ldp  x8, x9_dummy, [sp, #64]   // (use two regs carefully; see note)
    add  sp, sp, #144
    br   x9                        // tail-call IMP with original args intact
```

> Note: `ldp x8, x9, [sp, #64]` would clobber the IMP in x9 — load IMP into a callee-saved register instead (save/restore x19), or load x8 with a single `ldr x8, [sp, #64]` after moving IMP to x19. Keep it simple: save x19, `mov x19, x0` after helper, restore args, `br x19`, restore x19 is not needed because `br` never returns — just `br x19`.
> Also expose alias `_objc_msgSendSuper`, `_objc_msgSendSuper2`, `_objc_msgSend_stret` (initially route all to the same helper; `objc_msgSendSuper` passes a `struct objc_super*` in x0 — you can pass x0=super->receiver, x1=sel for the minimal version).

### 2.2 `lookup_imp` in Rust (`rust-core/crates/lite-runtime/src/objc_rt.rs`)

```rust
#[no_mangle]
pub extern "C" fn hm_lite_objc_lookup_imp(obj: *const u8, sel: *const c_char) -> *const c_void
```

Reads (arm64 64-bit pointers, little-endian):

- `self == null` → return 0 (nil messaging returns nil; a stub that returns 0 is fine).
- `isa = *(u64*)self`.
- `class_t` (64 bytes): `isa @0, superclass @8, cache @16, vtable @24, data @32 (class_rw_t*)`.
- To find the method list you need `class_ro_t`. On modern arm64, `class_t.data` points to `class_rw_t` whose `ro` field is at a fixed offset (on 64-bit `class_rw_t`: `flags u32 @0, version u32 @4, ro* @8`). If `data` is not a pointer (low bits flagged, i.e. `data & ~7 == data` with low flags), then `data` is a direct `class_ro_t*` (clean-memory case). Handle both.
- `class_ro_t` (64-bit arm64): `flags u32 @0, instanceStart u32 @4, instanceSize u32 @8, reserved u32 @12, ivarLayout* @16, name* @24, baseMethodList* @32`.
- Method list: `method_list_t { entsizeAndFlags u32 @0, count u32 @4, methods[] }`.
  - Relative ("small") method lists (entsize & 0x80000000 != 0): each entry is 3 x i32: `name_offset` (from address of that i32), `types_offset`, `imp_offset` (from its own field address).
  - Classic method list (entsize & 0x80000000 == 0): each entry is 3 x u64: `name*`, `types*`, `imp*`; entsize = 24 (sometimes 16 if relative on older fmt — check entsize & ~0x80000000 == 24/16).
- `sel` is a `const char*` in this minimal runtime (since `sel_registerName` returns interned C strings — already implemented that way). Compare with `CStr`: `name_cstr == sel_cstr`.
- Walk `superclass` chain until found; return `imp`.
- Cache: `FxHashMap<(usize, usize), usize>` keyed by (class_ptr, sel_ptr) — or a small per-process `RwLock<FxHashMap>`.

**Minimal acceptable version**: support classic (non-small) lists first (simplest), add small lists if needed.

### 2.3 Add builtin symbols (`symbols.rs`)

```
_objc_msgSend, _objc_msgSendSuper, _objc_msgSendSuper2, _objc_msgSend_stret  -> thunk addresses (export from native-shim; declare extern)
_objc_getClass, _objc_lookUpClass, _objc_alloc, _objc_allocWithZone           -> Rust stubs (log + return null/zeroed)
_class_getName, _object_getClass, _class_getInstanceMethod, _method_getName  -> minimal stubs
```

Note: the thunk lives in `native-shim` (assembly), but `symbols.rs` is in Rust and can't reference a symbol that only exists in the C++ .so — expose the thunk address via a C function or pass it in at session init. Cleanest: define the thunk in a small C file in `native-shim` and have Rust register it through a callback/global set by `napi_entry` at init. Alternatively implement `hm_lite_objc_lookup_imp` in Rust and the asm thunk in `native-shim`, with a simple `extern "C" { fn objc_msgSend(); }` symbol reference resolved at link time (both are in the same final `libharmonios_lite.so`, so this works).

### 2.4 Tests (host)

- Test `hm_lite_objc_lookup_imp` logic (extract pure-Rust lookup that takes a `&[u8]` memory slice for tests):
  - build a fake `class_t`/`ro_t`/`method_list` in a `Vec<u8>`, put sel string in a buffer; call lookup with pointers into it; assert IMP found, superclass fallback works, cache hits.

---

## Priority 3 — Map the shared cache with real file-backed `mmap` (WP4)

### Status

`hm_lite_load_shared_cache` only registers metadata into `CacheIndex`; no `mmap`. The guest/resolver can't read cache data.

### What to do (`lite-runtime/src/lib.rs`)

1. `let cache = dyld_cache::read(path)?;` (already there).
2. Pick base: `cache.preferred_base`; if mmap fails, try slides `+0x10000000`, `+0x20000000`, `+0x40000000` (same set `guest_exec_shim.cpp` already uses for the guest).
3. For every `CacheFile` → open file → for every `Mapping` → `lite_pager::unix_mm::mmap_file_private(addr_hint = mapped_base + (m.address - cache.preferred_base), m.size, prot_from(m.protection), fd, m.file_offset, fixed = true)`.
   - Register each mapping in `CacheIndex` with the **mapped** vm_start.
4. Store `mapped_base` + `CacheSet` in `LiteSession`.
5. Call `self.symbols.index_shared_cache(&cache, mapped_base)` (Priority 1).

**Care:**
- Map cache **before** guest binary mapping (already the order: `hm_lite_init_session` → `load_shared_cache` runs before `launchGuest`).
- If the cache file is absent or mmap fails: log + continue, do **not** fail session init (keep current `if let Some(cache_str)...` behavior).
- `PROT_READ` is enough for cache (file-backed, read-only). Use `MAP_PRIVATE`.
- Log: base chosen, slide, mapping count, total bytes.
- `lites-pager/src/pager.rs` already has `unix_mm::mmap_file_private(addr_hint, len, prot, fd, offset, fixed)` — use it.

### Tests

- On a Unix host (Linux), create a small synthetic cache file and assert `mmap` lands at `preferred_base` and bytes read back match.
- On Windows host, gate the mmap test with `#[cfg(unix)]` and just verify metadata path.

---

## Order & definition of done

| Step | Done when |
|---|---|
| P1 cache index | `cargo test --workspace` passes (91 + new); new test: synthetic cache indexed, `resolve("_UIApplicationMain")` returns an address inside the cache range; builtin still wins for `_objc_msgSend` |
| P2 objc_msgSend | `cargo test --workspace` passes (new tests for lookup_imp); `cargo check --target aarch64-unknown-linux-ohos` passes with the new asm file compiled |
| P3 mmap cache | `cargo test --workspace` passes; new test: synthetic cache file mapped at base, bytes match |

After these 3, the guest can:
- be launched (`launchGuest` already wired),
- resolve builtin ObjC/Darwin thunks via `table`,
- resolve cache symbols (e.g. `_UIApplicationMain` if cache contains UIKit),
- read cache data (mmap),
- dispatch `objc_msgSend` to real methods when class data is present.

**Stop here for this round.** Do not start UIKit render (WP5) or Foundation (WP7) in this pass — that is the next round and would expand scope too much.

---

## Appendix — verified anchor points in the repo

| File | Anchor | Notes |
|---|---|---|
| `rust-core/crates/lite-runtime/src/lib.rs` | `prepare_guest_macho` ~line 308-380 | already uses `self.symbols.resolve_imports(&plan.imports, trap_addr)`; keep |
| `rust-core/crates/lite-runtime/src/lib.rs` | `hm_lite_load_shared_cache` ~line 395-430 | extend here for mmap + index |
| `rust-core/crates/lite-runtime/src/symbols.rs` | `SymbolResolver` | add `cache` field + `index_shared_cache` |
| `rust-core/crates/lite-pager/src/dyld_cache.rs` | `CacheSet`, `CachedImage`, `file_location` | use for image file offsets + mmap |
| `rust-core/crates/lite-pager/src/macho.rs` | `Section { name, segment_name, vm_address, size, file_offset, flags }` | needed to locate `__objc_*` sections |
| `rust-core/crates/lite-pager/src/macho.rs` | `Image.exports_trie`, `legacy_dyld_info_data` | trie flag exists — add trie bytes reading |
| `rust-core/crates/lite-pager/src/macho/fixups.rs` | `Import`, `Plan.imports` | used by resolver — unchanged |
| `native-shim/src/guest_exec_shim.cpp` | `kArm64Brk0x80` SIGTRAP handler, slide candidates | already done — unchanged |
| `rust-core/Cargo.toml` | `panic="abort"`, `strip=true` | already added — unchanged |
| `scripts/build_all.ps1` | build/test script | already added |

*End of document.*

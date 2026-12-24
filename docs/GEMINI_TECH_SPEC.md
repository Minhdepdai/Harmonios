# HarmoniosLite — Bản Đặc Tả Kỹ Thuật Cho Triển Khai Tiếp (Handoff cho Gemini)

> **Mục đích tài liệu này**: Bàn giao toàn bộ trạng thái repo, kiến trúc mục tiêu, các lỗ hổng đã xác minh bằng code, và **danh sách công việc kỹ thuật chi tiết** (work packages) để AI khác (Gemini) tiếp tục implement. Mọi khẳng định trong tài liệu này đều được đối chiếu với code thật trong repo `D:\workspace\HarmoniosLite` — không phải mô tả lý thuyết.
>
> **Phần cứng mục tiêu**: Huawei **Mate 60 Pro (ALN-AL80)** — Kirin 9000S (12 luồng: little [0..3], perf [4..11] gồm 2 prime [10..11]), GPU **Maleoon 910** (Vulkan 1.2), 12 GB RAM, HarmonyOS NEXT API 24 / SDK `6.1.1(24)`.
>
> **Mục tiêu sản phẩm cuối cùng**: Chạy được **ứng dụng iOS đơn giản thật** (không phải hello-world giả lập): dùng **Foundation thật** (NSString/NSArray/NSDictionary/NSUserDefaults/NSFileManager), **UIKit thật** (UIView/CALayer/UIWindow/CADisplayLink — render qua Vulkan lên màn hình), **Objective-C runtime thật** (objc_msgSend), **kqueue/runloop/dispatch thật**, network thật (socket). Kèm theo: tối ưu hiệu suất sâu (RSS thấp, FPS 60, khởi động nhanh).

---

## Mục lục

1. [Hiện trạng repo — đã kiểm chứng bằng code](#1-hiện-trạng-repo)
2. [Kiến trúc mục tiêu (end-to-end)](#2-kiến-trúc-mục-tiêu)
3. [Các lỗ hổng tới hạn (critical gaps) — bằng chứng trong code](#3-các-lỗ-hổng-tới-hạn)
4. [Công việc triển khai — 12 Work Packages](#4-công-việc-triển-khai)
5. [Tối ưu hiệu suất sâu — danh sách cụ thể](#5-tối-ưu-hiệu-suất-sâu)
6. [Môi trường, lệnh build & kiểm thử](#6-môi-trường-build--kiểm-thử)
7. [Kế hoạch kiểm thử trên thiết bị thật](#7-kiểm-thử-trên-thiết-bị)
8. [Rủi ro & giảm thiểu](#8-rủi-ro)
9. [Nguyên tắc cho AI triển khai](#9-nguyên-tắc-cho-ai)

---

## 1. Hiện trạng repo

Cấu trúc (đã đọc và xác minh):

```
HarmoniosLite/
├── README.md
├── docs/
│   ├── ARCHITECTURE.md          # Thiết kế 3 tầng
│   └── BUILD_AND_HANDOFF.md     # Hướng dẫn build (có lỗi thời về FFI, xem §3.5)
├── rust-core/                    # Rust workspace (edition 2021), 8 crates, ~15.3k dòng
│   ├── Cargo.toml                # profile.release: opt-level=3, lto=thin, codegen-units=2
│   ├── target/                   # Đã build sẵn
│   │   ├── aarch64-unknown-linux-ohos/release/liblite_runtime.a   # 29,395,830 bytes
│   │   └── release/lite-pack.exe                                 # 553,021 bytes
│   └── crates/
│       ├── lite-ipc/             # Mach port table, XPC codec (w00t), bootstrap namespace
│       ├── lite-services/        # cfprefsd, securityd, containermanager, lsd, system_stubs
│       ├── lite-darwin/          # syscall router, ulock (unfair lock), kqueue engine
│       ├── lite-pager/           # 16KiB pager, CacheIndex O(log N), dyld cache reader, Mach-O parse/fixups/pacstrip
│       ├── lite-kits/            # FoundationBridge, SecurityBridge, NetworkConfig, HmosAudioSpec (chỉ là specs)
│       ├── lite-gpu/             # Maleoon caps, pipeline cache (HMVKPC01), swapchain config, frame_schedule
│       ├── lite-runtime/         # LiteSession + C-ABI FFI (liblite_runtime.a)
│       └── lite-pack/            # CLI: init-app, verify, inspect-opt
├── native-shim/                  # C++17 N-API + QoS + guest exec shim
│   ├── CMakeLists.txt            # Build libharmonios_lite.so, link liblite_runtime.a
│   ├── include/lite_runtime_shim.h
│   └── src/
│       ├── napi_entry.cpp        # N-API exports + Vulkan prewarm + surface
│       ├── guest_exec_shim.cpp   # SIGTRAP brk#0x80 syscall handler + fixed-VA mmap loader
│       ├── pager_qos_shim.cpp   # Kirin9000S topology + OH_QoS + MADV_DONTNEED
│       └── enter_guest.S         # Assembly trampoline vào guest
└── ohos/                          # Project DevEco Studio 6.1.1 / SDK 6.1.1(24)
    ├── build-profile.json5       # modules: base_runtime, base_ioscache, app_template (+ marker GENERATED GUEST MODULES)
    ├── base-runtime/             # HSP: libharmonios_lite.so + ArkTS bridge (LiteRuntimeBridge)
    ├── base-ioscache/            # HSP: SharedCacheLocator (tìm dyld_shared_cache / ios-root)
    └── app-template/             # HAP entry: AppEntryAbility (specified) + StandalonePage.ets
```

### 1.1 Trạng thái build (đã chạy thử)

| Hạng mục | Trạng thái | Ghi chú |
|---|---|---|
| `cargo test --workspace` (host Windows) | ✅ Pass 87/87 | `lite-darwin 13, lite_gpu 13, lite_ipc 10, lite_kits 5, lite_pack 11, lite_pager 21, lite_runtime 5, lite_services 9` |
| `cargo check --target aarch64-unknown-linux-ohos` | ✅ Có artifact | `liblite_runtime.a` đã build ngày 2026-12-24 14:23 |
| `lite-pack.exe` | ✅ Đã build | CLI chạy trên host |
| `base_runtime-default-unsigned.hsp` | ✅ Có | `ohos/base-runtime/build/default/outputs/default/` |
| `base_ioscache-default-unsigned.hsp` | ✅ Có | `ohos/base-ioscache/build/default/outputs/default/` |
| `app_template-default-unsigned.hap` | ✅ Có | `ohos/app-template/build/default/outputs/default/` (218 KB, chứa `resources/base/media/background.png`, `foreground.png`, `layered_image.json`) |
| Ký signing (p12/p7b) | ❌ Chưa | Chưa có keystore/profile; CẤM commit secrets |

### 1.2 Các symbol C-ABI đã export từ `liblite_runtime.a` (xác minh bằng `nm`)

```
hm_lite_attach_surface          hm_lite_bootstrap_lookup
hm_lite_dispatch_session_syscall hm_lite_dispatch_syscall
hm_lite_free_prepared_macho     hm_lite_get_hud_stats
hm_lite_gpu_clamp_workgroup     hm_lite_gpu_supports_memoryless
hm_lite_handle_page_fault       hm_lite_init_session
hm_lite_init_session_simple     hm_lite_keychain_get / set
hm_lite_load_guest_image        hm_lite_load_shared_cache
hm_lite_on_background           hm_lite_pop_touch
hm_lite_prefault_hot_clusters   hm_lite_prefs_get / set
hm_lite_prepare_macho_image     hm_lite_prepared_macho_segment
hm_lite_send_touch              hm_lite_unfair_lock_wait / wake
```

### 1.3 FFI contracts đã thống nhất (không cần đổi nữa)

- `HmLiteSessionConfig` — giống hệt nhau giữa `native-shim/include/lite_runtime_shim.h`, `rust-core/crates/lite-runtime/include/hm_lite_ffi.h` và Rust `HmLiteSessionConfig`.
- `hm_lite_init_session(const HmLiteSessionConfig*, uint64_t* out_handle) -> i32` (đã có impl thật, không còn weak fallback được dùng).
- `hm_lite_prepare_macho_image(handle, binary_path, slide, out_prepared, out_entry_vm, out_header_vm, out_seg_count) -> i32` — **đã có impl Rust đầy đủ**:
  1. đọc toàn bộ file Mach-O vào `Vec<u8>`;
  2. `pacstrip::strip_macho_code` (PAC strip arm64e→arm64);
  3. `pacstrip::patch_svc_0x80_to_brk` (đổi `svc #0x80` thành `brk #0x80` để bị SIGTRAP bắt);
  4. `fixups::parse` + `plan.resolve(target_base, &[], closure)` — **LƯU Ý §3.1**: closure hiện trả `Ok(target)` (bind đến chính địa chỉ đang patch — placeholder, SAI về mặt logic);
  5. đăng ký segments vào `LiteDataPager.insert_mapping`, trả về `HmLitePreparedMacho` (bytes + segments + entry_vm + header_vm).
- `hm_lite_prepared_macho_segment(prepared, index, out_seg, out_bytes_ptr, out_bytes_len)` — trả segment descriptor + con trỏ tới toàn bộ buffer bytes.
- `hm_lite_free_prepared_macho` — `Box::from_raw`.
- `hm_lite_dispatch_session_syscall(sysno, args, argc) -> i64` — đã route tới `DarwinSyscallRouter::dispatch` (sandbox-confined open/read/write/stat/access/kqueue/kevent/ulock/...).
- `guest_exec_shim.cpp` đã: cài `SIGSEGV`/`SIGBUS` → `hm_lite_handle_page_fault`; cài `SIGTRAP` → đọc `uc_mcontext.regs[16]` làm sysno, `regs[0..7]` làm args (8 args), gọi `hm_lite_dispatch_session_syscall`, ghi kết quả vào `regs[0]`, set `pstate` carry bit nếu errno, `pc += 4`; map segments bằng `mmap(MAP_FIXED_NOREPLACE)` + `memcpy` bytes (từ segment file_offset) + `mprotect` theo prot cuối (đã clear I-cache).
- `napi_entry.cpp` đã: `startStandaloneApp` (prewarm Vulkan trước `hm_lite_init_session`), `attachSurface` (resolve `OHNativeWindow` từ surfaceId + tạo `VkSurfaceKHR` qua `vkCreateSurfaceOHOS`), `sendTouch`, `getHudStats`, `launchGuest(handle, binaryPath)` → `hm_lite_exec_guest_thread`, `onBackground`.
- `StandalonePage.ets` hiện chỉ gọi `LiteRuntimeBridge.startStandaloneApp(...)` + `attachSurface(...)` — **CHƯA gọi `launchGuest`**.

### 1.4 Điểm chạy hiện tại (dự đoán dựa trên code)

Chuỗi hiện tại khi chạy HAP trên máy:
1. `AppEntryAbility.onCreate` → `StandalonePage.ets` → `startStandaloneApp` (prewarm Vulkan → session init → load shared cache nếu có file, load hot clusters nếu có file).
2. `attachSurface` (tạo VkSurfaceKHR).
3. **Không có bước nào gọi `launchGuest`** → guest binary chưa bao giờ được nạp.
4. Ngay cả khi gọi `launchGuest`: `prepare_guest_macho` bind symbol theo kiểu placeholder (§3.1) → crash khi chạm symbol đầu tiên (objc_msgSend...) nếu không có loader thay thế.

---

## 2. Kiến trúc mục tiêu

```
[Launcher: app icon -> AppEntryAbility (specified, instanceKey=bundleId)]
   |
   v
[StandalonePage.ets]
   | 1. startStandaloneApp(config)   — prewarm Vulkan, init LiteSession (Rust)
   | 2. attachSurface(handle, surfaceId, w, h, dpr, ppi) — tạo VkSurfaceKHR
   | 3. launchGuest(handle, binaryPath)  ← PHẢI THÊM (hiện chưa gọi)
   v
[libharmonios_lite.so (native-shim C++)]
   ├── prepare_guest_macho (Rust): PAC strip + svc→brk + fixups (bind THẬT) ==> HmLitePreparedMacho
   ├── map_prepared_macho_segments (C++): mmap MAP_FIXED_NOREPLACE + mprotect
   ├── enter_guest.S: chuyển SP sang guest stack, blr entry
   ├── SIGTRAP handler: brk #0x80 -> hm_lite_dispatch_session_syscall (Rust dispatcher)
   ├── SIGSEGV/SIGBUS handler: hm_lite_handle_page_fault -> LiteDataPager
   └── guest thread: QoS(5) + perf affinity [4..11]
        |
        v
[Guest: main executable (arm64)]   — code được PAC-strip, svc→brk
   ├── dyld-style: resolve symbol qua dyld_shared_cache (THẬT) + ObjC runtime
   ├── ObjC runtime (objc_msgSend...) — cần implement/liên kết
   ├── Foundation (NSString, NSUserDefaults, NSFileManager...) — từ cache + bridge HMOS
   ├── UIKit (UIApplication, UIView, CALayer, UIWindow, CADisplayLink) — từ cache + bridge render
   └── XPC/Mach calls -> BootstrapNamespace -> lite-services (in-process)
        |
        v
[Render path — MỚI]
   UIKit view tree -> CoreAnimation capture -> (draw) -> Vulkan command buffer
   -> VkSwapchainKHR (tạo từ VkSurfaceKHR đã có) -> QueuePresent -> màn hình
```

**Mô hình process**: 1 OS process cho mỗi app iOS (SpecifiedAbility). Guest chạy trên 1 thread riêng (guest thread) trong cùng process; render có thể là thread riêng thứ 2. Tất cả service iOS là in-process Rust.

---

## 3. Các lỗ hổng tới hạn (critical gaps) — bằng chứng trong code

### 3.1 ❌ Symbol binding đang là placeholder (quan trọng nhất — chặn mọi thứ)

`rust-core/crates/lite-runtime/src/lib.rs`, trong `prepare_guest_macho` (~dòng 322):

```rust
if let Ok(writes) = plan.resolve(target_base, &[], |target, _storage, _auth| Ok(target)) {
```

Closure trả `Ok(target)` — tức là **mọi import (vd `_objc_msgSend`, `_NSLog`, `_UIApplicationMain`) được patch thành địa chỉ của chính chỗ đang patch**, không phải địa chỉ thật của symbol. Kết quả: khi guest gọi bất kỳ function nào qua GOT/stub → trỏ vào garbage → crash.

**Việc phải làm**:
- Thay closure bằng **symbol resolver thật**: tìm symbol trong (a) dyld_shared_cache (trie export hoặc bảng symbol của image trong cache), (b) danh sách stub do runtime export (objc_msgSend, ...), (c) các dylib root (`/usr/lib/libSystem.B.dylib`, `libobjc.A.dylib`, `/System/Library/Frameworks/*`), (d) fallback stub trả lỗi rõ ràng (SIGILL với log tên symbol).
- Đầu vào cần có: cache image list (đã có `dyld_cache::image_paths`), export trie parser, và **cơ chế lookup**.
- Output: `(address, auth)` — nếu dùng PAC auth thì cần code/address-auth đúng; nhưng vì toàn bộ cache đã được PAC-strip khi load, có thể trả `(addr, None)`.

### 3.2 ❌ dyld_shared_cache chưa được nạp thật sự (chỉ là metadata)

- `dyld_cache::read(path)` đọc header/mappings của cache (metadata), rồi `load_shared_cache` chỉ `insert_mapping` vào `CacheIndex`. **Không có `mmap` file, không có phân trang thật, không load images, không apply slide.**
- `LiteDataPager` hiện là bộ đếm trạng thái trang (Unloaded/CleanFileBacked/RebasedMemfd/Reclaimed) — không thực sự map RAM. `fault_range_inner` chỉ đổi state + (tùy chọn) copy qua `BackingStore`.
- `pager_backing: Mutex<Vec<u8>>` trong `LiteSession` — vùng nhớ giả cho guest; **không thể** đặt Mach-O tại VA cố định (phần này đã được giải quyết đúng hướng ở C++ `guest_exec_shim.cpp` với `MAP_FIXED_NOREPLACE`).
- Hệ quả: để chạy:
  - Cache phải được map **file-backed mmap** (đọc-only) ở preferred base (hoặc slide hợp lệ), và chỉ mục hoá để symbol lookup + page fault được.
  - Guest executable: giữ pipeline C++ hiện tại (map bằng `MAP_FIXED_NOREPLACE`), nhưng cần **hỗ trợ slide** cho main executable (chọn slide ngẫu nhiên/0, page-aligned) và cache (slide theo `dyld_cache::slide::walk` nếu cần).

### 3.3 ❌ Chưa có Objective-C runtime

- Trong repo KHÔNG có `objc_msgSend` trampoline, class registry, method lookup cache, nil handling, autorelease pool.
- `fixups.rs` và `pacstrip.rs` có nhắc `_objc_msgSend` (test), nhưng không có runtime.
- **Việc phải làm**: implement 1 ObjC runtime tối thiểu nhưng thật (host-side, trong Rust hoặc C++):
  - `objc_msgSend` dispatcher: đọc isa → class → method list (hoặc cache) → call IMP.
  - `sel_registerName`, `class_getName`, `object_getClass`, `class_getInstanceMethod`,...
  - `objc_alloc`, `objc_retain`/`objc_release` (ARC), `objc_autoreleasePoolPush/Pop`.
  - Runtime data structures đọc từ Mach-O `__objc_*` sections của cache/guest (class structures, method lists, protocol lists, category).
  - Nguyên tắc: nếu class/method có trong cache → dùng data thật (đọc trực tiếp từ cache đã map); nếu không → stub.
  - ARM64 x86_64 host test: phần lớn logic là thuần data-structure, có thể test trên host (mô phỏng memory layout).

### 3.4 ❌ UIKit / CoreAnimation / CoreGraphics chưa có render thật

- Hiện chỉ có `CARenderServerService` (stub cấp context ID) trong `lite-services/src/system_stubs.rs`; không có UIKit/CALayer/UIView/CGContext nào.
- `lite-gpu` chỉ mới có: caps, pipeline cache, swapchain config, frame_schedule, `vkCreateSurfaceOHOS` (tạo surface). **Chưa có** swapchain creation, render loop, queue submit, présent, vblank sync.
- `attachSurface` hiện tạo `VkSurfaceKHR` và lưu `g_vk_surface`, nhưng không build swapchain, không render gì cả.
- **Việc phải làm** (xem WP5): implement tầng compositor/draw riêng:
  - Nguyên tắc: không cần dịch toàn bộ Metal; dựng **minimal UIKit runtime** với đúng semantic cốt lõi: UIView tree, frame/bounds, layout (layoutSubviews/autoresizing, hoặc tối giản), CALayer `drawRect`/contents, CA transaction commit, CADisplayLink → vsync.
  - Render backend: Vulkan (đã có surface). Implement: swapchain (3 images), command buffer per frame, pipeline cho: solid fill, gradient, text (glyph atlas bitmap font), bitmap images, vector path (ít nhất: rect + rounded rect + path filled) — đủ cho app đơn giản.
  - Vẽ lên `OHNativeWindow` (surfaceId → `OH_NativeWindow_CreateNativeWindowFromSurfaceId` — đã có).

### 3.5 ❌ Một vài chỗ cần đối chiếu khi triển khai

- `docs/BUILD_AND_HANDOFF.md` mô tả FFI cũ (`hm_lite_init_session(const char*, const char*)`) — **đã lỗi thời**, thực tế dùng `HmLiteSessionConfig`. Đừng tin tài liệu cũ, hãy tin code.
- `StandalonePage.ets` chưa gọi `launchGuest` (xem §1.4).
- `hm_lite_load_guest_image` là API cũ (chỉ parse + đăng ký mapping, không map thật) — giữ vì tương thích, nhưng pipeline thật dùng `prepare_guest_macho` + `guest_exec_shim.cpp`.

---

## 4. Công việc triển khai

### WP0 — Baseline & cài đặt thiết bị (làm trước hết)

**Mục tiêu**: có được môi trường device hoạt động và xác nhận HAP/HSP cài được.

- [ ] Có DevEco Studio 6.1.1 + SDK 6.1.1(24) + thiết bị Mate 60 Pro (USB debugging, HDC).
- [ ] Tạo keystore/signing profile (developer) — KHÔNG commit vào git; dùng env vars/placeholders.
- [ ] Ký 3 gói: `base_ioscache.hsp`, `base_runtime.hsp`, `app_template.hap` (cùng `bundleName=fun.oboard.harmonios.lite`).
- [ ] `hdc install` (bm install -p) → chạy thử → kiểm tra HUD xuất hiện (0 FPS, RSS ~...), log `HarmoniosLite*` qua hilog.
- [ ] Chuẩn bị **1 app iOS đơn giản thật** để test (xem WP1): 1 binary arm64 (Mach-O) dùng UIKit đơn giản. Nếu chưa có ipa, có thể tự compile 1 test app bằng toolchain iOS (hoặc dùng app mẫu đã có sẵn trong `dyld_shared_cache` làm "test không cần app": chạy `UIApplicationMain` của mẫu).

**Kết quả cần đạt**: thiết bị chạy được HAP, guest load được (dù crash ngay sau entry — ghi lại crash log).

### WP1 — Nối chuỗi launch hoàn chỉnh (guest thật sự chạy)

**Mục tiêu**: app iOS được nạp và chạy đến entry, log được crash đầu tiên (symbol thật).

- [ ] `lite-pack` (hoặc script) đóng gói app: giải nén `.ipa` (ZIP) → `Payload/*.app` → chép vào sandbox của guest (`appRoot`), tạo manifest, icon, shortcut.
- [ ] `StandalonePage.ets`: sau `attachSurface`, gọi `LiteRuntimeBridge.launchGuest(handle, appRoot + "/" + executable)` (thêm export vào `Index.ets` + `index.d.ts` nếu chưa có).
- [ ] `AppEntryAbility.ets` / `StandalonePage.ets`: đọc `executable` từ want parameters (thêm vào `syncWantParams`).
- [ ] Thêm vào `guest_exec_shim.cpp`: log đầy đủ các bước (prepare → map → entry), kèm `mapped_span`, `entry_vm`, `header_vm`.
- [ ] Đảm bảo `prepare_guest_macho` không fail vì `MAP_FIXED_NOREPLACE` (nếu địa chỉ guest bị chiếm → thử slide khác).

**Kết quả cần đạt**: log thấy `Entering guest entry=0x...`, rồi crash đầu tiên tại 1 symbol (vd `_objc_msgSend` hoặc `_UIApplicationMain`) — bằng chứng bind symbol đang sai.

### WP2 — Symbol resolver thật (fix §3.1)

**Mục tiêu**: mọi import của guest trỏ đúng địa chỉ thật (cache image / runtime stub).

- [ ] Đọc danh sách image trong cache: dùng `dyld_cache::image_paths` (đã có) + mở rộng để đọc cả exports trie của từng image (hoặc bảng symbol nếu có).
- [ ] Xây `SymbolResolver` (Rust, trong `lite-runtime` hoặc crate mới `lite-objc`/`lite-linker`):
  - lookup thứ tự: (1) runtime-registered stubs (objc_msgSend, sel_registerName, dispatch_*, pthread_*, darwin syscall thunks...), (2) cache images (theo thứ tự dependency), (3) dylib root paths, (4) fallback.
  - fallback: tạo 1 stub function: `bkpt`/`brk #0xC000`? — không; tốt nhất: `SIGILL` với log rõ ràng (vd `SIGILL undefined symbol _foo`), map vào 1 stub chung, để debug dễ.
- [ ] Đổi closure trong `prepare_guest_macho` thành `resolver.resolve(name) -> Option<u64>`.
- [ ] Unit tests host: dummy image với imports → assert địa chỉ trả về đúng (cache mapping giả).
- [ ] Lưu ý: `plan.resolve` trả `Vec<(usize, u64)>` — cần đảm bảo patch đúng offset (file offset) như hiện tại.

**Kết quả cần đạt**: crash đầu tiên chuyển từ "address garbage" sang lỗi có tên symbol (hoặc chạy được tới `UIApplicationMain` nếu đủ runtime).

### WP3 — Objective-C runtime tối thiểu

**Mục tiêu**: guest gọi được `objc_msgSend`, tạo object, gọi method, ARC retain/release hoạt động.

- [ ] Crate mới `lite-objc` (hoặc thêm `lite-runtime`):
  - `objc_msgSend(id, sel, ...)`: đọc isa → class_rw_t/class_ro_t (từ cache hoặc guest `__objc_*` sections) → method list (sorted) → cache (per-class method cache như objc thật: 1 hash table, lock-free đọc).
  - `objc_msgSend_stret`, `objc_msgSendSuper`, `objc_msgSendSuper2`.
  - ARC: `objc_retain`, `objc_release`, `objc_autorelease`, `objc_autoreleasePoolPush/Pop`, `objc_retainAutoreleaseReturnValue`, `objc_unsafeClaimAutoreleasedReturnValue`.
  - `sel_registerName`/`sel_getName` (intern table).
  - `class_*`/`object_*`/`method_*` introspection cần thiết cho Foundation/UIKit.
  - forwarding: `forwardInvocation:` tối giản (trả exception/log).
- [ ] Tích hợp với `imanResolver`: `_objc_msgSend` → address của dispatcher này.
- [ ] Test host: cấu trúc 1 class giả (giống layout objc thật) → gọi msgSend → đúng IMP.

**Kết quả cần đạt**: app gọi `[UIApplication sharedApplication]`-class (hoặc ít nhất `objc_msgSend` với class có sẵn) → không crash vì msgSend/retain.

### WP4 — Nạp dyld_shared_cache thật (file-backed mmap + slide)

**Mục tiêu**: cache thật (7 GB) được map 1 lần, đọc được, symbol resolver trỏ vào đúng image.

- [ ] `base_ioscache`: cơ chế đưa cache lên máy (xem WP10 deploy script). Nếu cache quá to để đóng vào HAP: push qua `hdc` vào `/data/storage/el2/base/haps/base_ioscache/files/` (đã có sẵn candidate path trong `SharedCacheLocator`).
- [ ] `dyld_cache.rs`: đọc đầy đủ: header mapping table, image table, exports trie, slide info (đã có `slide::walk`), `preferred_base`, magic, version.
- [ ] Implement `map_shared_cache(path)`: `mmap` file (MAP_PRIVATE, PROT_READ) tại `preferred_base` (hoặc slide; nếu EEXIST/ENOMEM → thử slide khác page-aligned). Ghi lại các mapping vào `CacheIndex` (đã có `insert_mapping`).
- [ ] Đảm bảo `page_fault` handler: nếu fault addr nằm trong cache mapping → đơn giản là `mprotect`/trả 0 (file-backed đã có sẵn, chỉ cần đảm bảo không crash) — thực ra với file-backed mmap, kernel tự xử lý fault; handler chỉ cần không chặn.
- [ ] `prefault_hot_clusters`: nạp `hot_clusters_<bundleId>.bin` (HMLHC001) → `hm_lite_prefault_hot_clusters` → gọi từ C++ sau `prepare`/trước `enter` (thêm 1 N-API export hoặc gọi trực tiếp).
- [ ] Test: trên host mô phỏng cache nhỏ (tạo file cache giả đúng format) — parse + map logic.

**Kết quả cần đạt**: `hm_lite_dispatch_session_syscall` + symbol resolver trả địa chỉ trong vùng cache đã map; đọc dữ liệu từ đó OK.

### WP5 — UIKit/CoreAnimation render trên Vulkan (render thật)

**Mục tiêu**: app UIKit đơn giản (UIView + CA + CADisplayLink) vẽ ra màn hình.

- [ ] Về phía guest-visible: cần import/export các class UIKit từ cache (thật) — nhưng vì cache chứa UIKit thật (đã compile cho arm64e), ta có thể để guest dùng **UIKit thật trong cache**, chỉ cần cung cấp đủ dependencies hệ thống (objc runtime, CoreFoundation, libSystem, mach services, ...) + **hook render server**:
  - `CARenderServer` service thật cần render; hoặc dùng cách đơn giản hơn: intercept `CA::Transaction`/`CALayer` render calls.
  - **Khuyến nghị thực dụng cho scope "app đơn giản"**: implement **các class UIKit tối thiểu của riêng mình** (không lệ thuộc cache UIKit, vì cache UIKit đòi hỏi toàn bộ hệ sinh thái CoreAnimation/Metal/backboard):
    - `UIApplication`, `UIApplicationDelegate`, `UIWindow`, `UIViewController`, `UIView` (frame, backgroundColor, subviews, drawRect), `UILabel`, `UIImageView`, `UIButton`.
    - `CALayer` (frame, backgroundColor, contents, cornerRadius, opacity), `CA::Transaction` commit.
    - `CADisplayLink` (vsync qua `OH_NativeVSync` hoặc `VsyncController` của ArkUI — xem API HMOS).
    - `UIScreen`, `UIEvent`, `UITouch` (đã có touch queue).
  - Điều này có thể implement trong Rust (`lite-uikit` crate mới) hoặc C++ trong `native-shim`; export qua ObjC runtime như 1 "system framework stub" (frameworks/UIKit.framework) để bind.
- [ ] Render backend Vulkan hoàn chỉnh:
  - tạo `VkSwapchainKHR` từ `g_vk_surface` (đã có surface) + `OH_NativeWindow` (đã có `resolve_native_window_from_surface_id`).
  - frame loop: `vkAcquireNextImageKHR` → command buffer (clear + draw) → `vkQueuePresentKHR`.
  - pipeline: đủ cho solid fill / gradient / rounded rect / text (bitmap font hoặc glyph atlas) / bitmap image (texture upload).
  - FPS tracking thật (đưa vào `HmLiteHudStats.fps`).
- [ ] Đồng bộ với `FrameSchedule` (đã có trong `lite-gpu`) và touch queue (đã có `TouchQueue`).
- [ ] Render thread riêng với QoS(5)+perf affinity; composer thread chính là guest (UI). Dùng double/triple buffering.

**Kết quả cần đạt**: app UIKit đơn giản hiển thị (vd: nền màu + label text) trên màn hình Mate 60 Pro, frame liên tục, FPS > 0.

### WP6 — GCD/dispatch + RunLoop

**Mục tiêu**: `dispatch_async`, main queue, timers, runloop hoạt động.

- [ ] Implement `dispatch_*` (hoặc bind từ cache: `libdispatch` trong cache cần `_dispatch_main_queue`... — thực dụng: implement tối giểu trong Rust):
  - `dispatch_get_main_queue` → queue có runloop riêng (hoặc main thread).
  - `dispatch_async`/`dispatch_sync`/`dispatch_after`/`dispatch_once`/`dispatch_group`.
  - global queues (QOS_CLASS_* → map sang QoS HMOS).
- [ ] RunLoop (CFRunLoop): implement `CFRunLoopRun` tối giản: poll các nguồn: mach ports (bootstrap), timers (dispatch_after), kqueue (đã có), touch/UI events. Trả về khi có sự kiện.

**Kết quả cần đạt**: `dispatch_async(dispatch_get_main_queue(), ^{...})` chạy đúng thứ tự, timer kích hoạt.

### WP7 — Foundation thật (ngữ nghĩa đúng)

**Mục tiêu**: NSString/NSArray/NSDictionary/NSNumber/NSNull/NSDate/NSFileManager/NSUserDefaults/NSBundle/NSData/NSURL hoạt động với ngữ nghĩa thật (không phải stub).

- [ ] Dùng class thật từ cache nếu có thể; nếu không, implement minimal classes trong ObjC runtime:
  - NSString (mutable/immutable, UTF8, length, hasPrefix, componentsSeparatedByString, stringByAppendingString, isEqualToString, compare).
  - NSArray/NSMutableArray, NSDictionary/NSMutableDictionary, NSSet, NSEnumerator.
  - NSNumber (bool/int/float/double), NSNull, NSDate, NSData, NSURL, NSBundle (mainBundle → appRoot).
  - NSFileManager → `SandboxPaths` (đã có) — map path.
  - NSUserDefaults → `CfprefsdService` (đã có).
  - NSJSONSerialization (đơn giản).
- [ ] `NSError`, exceptions (NSException raise → log + abort hoặc catch tối giản).
- [ ] Test host: gọi các class này qua ObjC runtime (unit tests).

**Kết quả cần đạt**: app dùng `NSUserDefaults`, `NSString`, `NSArray`, `NSJSONSerialization` chạy đúng.

### WP8 — Networking thật

**Mục tiêu**: socket + DNS + (tùy chọn) TLS hoạt động.

- [ ] Thêm syscalls vào `syscall.rs`: `socket`, `connect`, `bind`, `listen`, `accept`, `sendto`, `recvfrom`, `send`, `recv`, `getsockopt`, `setsockopt`, `fcntl`, `poll`, `getaddrinfo` (mapping tới Linux/OHOS tương đương, sandbox cho phép network).
- [ ] `getaddrinfo` → `getaddrinfo` glibc (hoặc HMOS net API).
- [ ] `NSURLSession`/`CFNetwork` tối giản nếu cần (HTTP GET/POST) — hoặc để guest dùng `CFSocket`/`NSStream` qua syscalls.
- [ ] TLS: nếu cần, dùng HMOS security kit (hoặc để trống ban đầu, app đơn giản thường HTTP).

**Kết quả cần đạt**: app gọi socket (vd `getaddrinfo` + `connect` + `send/recv`) hoạt động.

### WP9 — Tối ưu hiệu suất (xem §5 chi tiết)

**Mục tiêu**: đạt các chỉ tiêu: khởi động < 3s tới frame đầu, FPS 60 trên app đơn giản, RSS thấp, không giật.

- [ ] Áp dụng các mục §5.
- [ ] Đo đạc: thêm telemetry (system call count, fault count, time từng phase) vào HUD/log.

### WP10 — Deploy & CI tự động

**Mục tiêu**: lặp lại build/deploy nhanh.

- [ ] Script `scripts/build_all.ps1` (Windows) / `.sh`: build rust (cargo build --release --target aarch64-unknown-linux-ohos) → build CMake/OHOS (hvigorw) → ký (đọc secrets từ env) → hdc push + bm install.
- [ ] Script `scripts/deploy_cache.ps1`: push `dyld_shared_cache_arm64e` + `ios-root` vào `/data/storage/el2/base/haps/base_ioscache/files/` (nếu không đóng vào HAP).
- [ ] GitHub Actions (nếu muốn): `cargo test --workspace` + `cargo check --target aarch64-unknown-linux-ohos` + build HAP/HSP (cần self-hosted runner có DevEco).
- [ ] Cập nhật README/docs cho đúng hiện trạng mới.

### WP11 — Kiểm thử & hardening

**Mục tiêu**: hệ thống ổn định, an toàn.

- [ ] Crash taxonomy: thu thập các kiểu crash (SIGSEGV ngoài pager, SIGTRAP undefined symbol, abort NSException...) → chuyển thành message rõ ràng trong hilog.
- [ ] W^X: đảm bảo guest stack/anon không EXEC; chỉ segments thật có X.
- [ ] Sandbox audit: `resolve_confined_path` đã chặn escape — thêm test cho từng syscall mới (socket, getaddrinfo, fcntl).
- [ ] Memory bounds: kiểm tra RSS sau khi reclaim; đảm bảo `MADV_DONTNEED` không rơi vào vùng cần dùng.

---

## 5. Tối ưu hiệu suất sâu

> Áp dụng SAU khi pipeline chạy đúng (WP1–WP8), hoặc song song nếu không ảnh hưởng logic.

### 5.1 `lite-pager` (hot path: fault & reclaim)

| # | Vấn đề hiện tại | Thay đổi |
|---|---|---|
| P1 | `fault_range_inner` gọi `self.sync_page_flags()` **mỗi lần fault** → scan toàn bộ mappings (O(tổng số trang)) | Chỉ sync khi `insert_mapping` thực sự thêm mapping mới; bỏ call này trong fault path |
| P2 | `page_flags: Vec<Vec<PageFlags>>` tách biệt với `page_states` → 2 mảng song song, update rời rạc | Gộp trạng thái trang vào 1 mảng `Vec<PageState>` (hoặc bitset theo mapping); `page_flags_mut` → lấy trực tiếp từ mapping |
| P3 | Fault cluster copy qua `BackingStore::read_at` → `dst` (copy 256 KiB mỗi fault) | Với cache file-backed: dùng `mmap` file (kernel tự fault); bỏ copy. Với rebased segments: chỉ khi thực sự cần patch |
| P4 | `prefault_hot_clusters` dùng scratch 16 KiB + loop từng page | Gọi 1 lần sau `prepare` trước `enter`; nếu file-backed, chỉ cần `madvise(MADV_WILLNEED)` lên vùng hot |
| P5 | `BackgroundReclaimer::sweep`: gọi `page_state(p)` từng trang (trait/dispatch) + quét toàn bộ | Dùng slice `page_states()` trực tiếp; quét run-based; giới hạn số mapping duyệt mỗi sweep (vd: chỉ mappings > X trang) |
| P6 | `MADV_DONTNEED` gọi từng run; có thể bỏ qua cache nếu file-backed | Với file-backed: để kernel tự reclaim (không cần madvise); chỉ dùng madvise cho rebased anonymous |

### 5.2 `lite-ipc` (hot path: lookup, XPC)

| # | Vấn đề | Thay đổi |
|---|---|---|
| I1 | `bootstrap.rs` dùng `HashMap<String, _>` (SipHash) — chậm hơn cần thiết | Dùng `FxHashMap` (đã có `fast_hash.rs`, hiện chưa được dùng cho bootstrap) |
| I2 | `lookup_or_create_port`: 2 lần lock read→write | Rút gọn: try read trước, chỉ write khi miss (đã có cấu trúc, tối ưu thêm bằng cách giảm clone) |
| I3 | `xpc.rs` dùng `BTreeMap<String, XpcValue>` cho dict (so sánh String mỗi lần) | Dict nhỏ (< 32 keys): dùng `Vec<(String, XpcValue)>` + linear scan; hoặc `FxHashMap` nếu cần random |
| I4 | `port_table.rs` `HashMap<MachPort, PortEntry>` | `FxHashMap<u32, PortEntry>`; dùng `Vec` option nếu muốn cache-friendly |

### 5.3 `lite-services`

| # | Vấn đề | Thay đổi |
|---|---|---|
| S1 | `cfprefsd`: `HashMap<String, BTreeMap<String, PrefValue>>` + load lại từ disk mỗi lần miss | `FxHashMap`; cache domain đã load; persist defer (dirty flag) |
| S2 | `securityd`: `BTreeMap<ItemKey, KeychainItem>` nạp toàn bộ mỗi CRUD | Cache + persist atomic; dùng `FxHashMap` cho lookup, giữ thứ tự khi ghi |

### 5.4 `lite-darwin`

| # | Vấn đề | Thay đổi |
|---|---|---|
| D1 | `resolve_confined_path`: normalize + strip mỗi lần open | Cache `(raw_path → resolved)` bằng `FxHashMap` (giới hạn kích thước) |
| D2 | `ulock`: dùng `futex` (đã có) | OK; thêm `FUTEX_CLOCK_REALTIME` nếu cần timeout chính xác |
| D3 | syscall dispatch: match mỗi lần | OK (rẻ); nếu cần có thể dùng bảng function pointer theo sysno |

### 5.5 Build & Runtime

| # | Vấn đề | Thay đổi |
|---|---|---|
| B1 | `Cargo.toml`: opt-level=3 toàn bộ | Tách profile: `lite-runtime`, `lite-darwin`, `lite-pager`, `lite-ipc` → `opt-level=3`, `lto=thin`, `codegen-units=2`; `lite-services`, `lite-kits`, `lite-pack` → `opt-level=2`, `codegen-units=16` (giảm thời gian build) |
| B2 | Chưa có `panic="abort"` | Thêm `panic="abort"` cho release (giảm binary, đơn giản hóa unwind) |
| B3 | Chưa có `strip` | `strip=true` cho release (liblite_runtime.a nhỏ hơn) |
| B4 | Guest stack 8 MB mmap anonymous | Thêm guard page 2 trang ở 2 đầu (stack overflow detection) |
| B5 | Cache 7 GB nạp toàn bộ? | Chỉ map (không read); RSS chỉ tăng theo trang được touch (file-backed) |
| B6 | HUD `fps=0` luôn | Tính FPS thật từ render loop (khi có WP5) |

### 5.6 Khởi động (startup)

- Trình tự tối ưu: Vulkan prewarm (đã có) → map cache (mmap, chậm ổ đĩa nhưng không touch) → prepare guest (PAC strip + fixups: cost liên quan binary size) → prefault hot clusters từ `hot_clusters_*.bin` → enter.
- Đo thời gian từng giai đoạn, đưa vào log; mục tiêu: tổng < 3s.

---

## 6. Môi trường, Build & Kiểm thử

### 6.1 Lệnh build

```powershell
# 1) Rust tests (host)
cd D:\workspace\HarmoniosLite\rust-core
cargo test --workspace

# 2) Rust cross-compile OHOS
rustup target add aarch64-unknown-linux-ohos   # nếu chưa có
$env:RUSTFLAGS = "-C target-feature=+lse"
cargo build --release --target aarch64-unknown-linux-ohos -p lite-runtime

# 3) lite-pack CLI
cargo build --release -p lite-pack

# 4) OHOS project (DevEco / hvigorw)
cd D:\workspace\HarmoniosLite\ohos
ohpm install --all
hvigorw.bat assembleHsp --mode module -p module=base_runtime@default,base_ioscache@default -p product=default -p buildMode=release --no-daemon
hvigorw.bat assembleHap --mode module -p module=app_template@default -p product=default -p buildMode=release --no-daemon
```

### 6.2 Các file chính cần sửa/thêm khi triển khai

| Việc | File |
|---|---|
| Symbol resolver | `rust-core/crates/lite-runtime/src/lib.rs` (closure `plan.resolve`), mới: `rust-core/crates/lite-runtime/src/symbols.rs`; cache exports: `rust-core/crates/lite-pager/src/dyld_cache.rs` (+ `macho/export_trie.rs`) |
| ObjC runtime | Mới: `rust-core/crates/lite-objc/` (src: msg_send.rs, class.rs, method.rs, arc.rs, sel.rs, forwarding.rs) hoặc thêm vào `lite-runtime` |
| Cache mmap | `rust-core/crates/lite-runtime/src/lib.rs` (`load_shared_cache` mở rộng), `rust-core/crates/lite-pager/src/pager.rs` (mmap file) |
| Render Vulkan | `native-shim/src/napi_entry.cpp` (swapchain + frame loop), `rust-core/crates/lite-gpu/` (дựng `vk_swapchain.rs`) |
| UIKit runtime | Mới: `rust-core/crates/lite-uikit/` (hoặc C++ `native-shim/src/uikit/`): UIView/CALayer/UIWindow/CA/display link |
| dispatch/runloop | Mới: `rust-core/crates/lite-objc/src/dispatch.rs`, `cfrunloop.rs` (hoặc trong `lite-services`) |
| launchGuest gọi | `ohos/app-template/src/main/ets/pages/StandalonePage.ets` + `Index.ets`/`index.d.ts` |
| Syscall network | `rust-core/crates/lite-darwin/src/syscall.rs` |
| Deploy scripts | `scripts/build_all.ps1`, `scripts/deploy_cache.ps1` |

### 6.3 Cấu trúc crate mới đề xuất

```
rust-core/crates/lite-objc/
├── Cargo.toml
└── src/
    ├── lib.rs          # expose objc_msgSend thunks, sel table, class registry
    ├── msg_send.rs     # dispatcher (hoặc để C++ thunk + Rust core)
    ├── class.rs        # class_rw/ro parsing từ Mach-O __objc_* sections
    ├── method.rs       # method list + method cache
    ├── arc.rs          # retain/release/autorelease/pool
    ├── sel.rs          # selector interning
    └── forwarding.rs
```

---

## 7. Kiểm thử trên thiết bị

Checklist mỗi milestone (log qua `hilog` tag `HarmoniosLite*`):

**M1 — Guest entry đạt được**
- [ ] Log `Entering guest entry=0x...`
- [ ] Log crash đầu tiên có tên symbol (SIGTRAP undefined symbol).

**M2 — Symbol resolve đúng**
- [ ] 1 app test gọi `_UIApplicationMain` → không crash vì symbol, có thể crash ở bước sau (msgSend).

**M3 — ObjC runtime**
- [ ] Test app tạo `NSObject` + call `description` (hoặc `[self class]`) → OK.
- [ ] ARC retain/release không crash, memory không tăng vô hạn.

**M4 — Cache map**
- [ ] `hm_lite_load_shared_cache` log số mapping, `preferred_base`, kiểm tra đọc `dyld` header từ vùng map.
- [ ] Symbol trỏ vào cache (vd `_objc_msgSend` → trong region cache).

**M5 — Render**
- [ ] Màn hình hiển thị frame đầu tiên (nền màu).
- [ ] FPS > 0; HUD cập nhật.
- [ ] Touch: chạm → guest nhận UITouch (log).

**M6 — Foundation/UIKit**
- [ ] App dùng `NSString`/`NSArray`/`NSUserDefaults` → OK.
- [ ] App vẽ UILabel (text) → hiển thị.

**M7 — Perf**
- [ ] Cold start < 3s tới frame đầu.
- [ ] FPS 60 ổn định (app đơn giản).
- [ ] RSS ổn định, không rò rỉ; background → reclaim → giảm RSS.

---

## 8. Rủi ro

| Rủi ro | Mức | Giảm thiểu |
|---|---|---|
| Cache UIKit/Foundation thật quá phức tạp để chạy (đòi hỏi CoreAnimation/Metal/backboard toàn diện) | Cao | Chiến lược thay thế: implement minimal UIKit/foundation bằng Rust + ObjC runtime (đúng semantic, không cần cache UIKit). Ban đầu làm theo hướng này, cache chỉ dùng cho libSystem/Foundation nếu đơn giản hóa được |
| `MAP_FIXED_NOREPLACE` fail vì địa chỉ guest đã được dùng (heap/stack HMOS) | Trung bình | Cho phép chọn slide; map cache TRƯỚC guest binary; nếu vẫn fail, đổi preferred base |
| objc_msgSend với isa/test không khớp (cache arm64e PAC-strip chưa hoàn hảo) | Trung bình | Chạy app mẫu nhỏ; log chi tiết address/isa; fallback C++ thunk đơn giản |
| Performance (RSS/fault) không đạt | Trung bình | Đo từng giai đoạn; dùng file-backed mmap; prefault; tối ưu mục §5 |
| Signing/install bị chặn (HSP cross-bundle) | Thấp (đã chọn same-bundle) | Giữ `bundleName` chung `fun.oboard.harmonios.lite`; không đổi |
| AI (Gemini) làm lệch hướng (thêm dependency nặng, đổi kiến trúc) | Trung bình | Tuân thủ §9; thay đổi nhỏ, có test; không thêm dependency không cần thiết (repo hiện zero-dependency) |

---

## 9. Nguyên tắc cho AI triển khai (bắt buộc)

1. **Đọc code trước khi sửa**. Các file và dòng nêu trên là chỉ dẫn; hãy mở file để xác nhận.
2. **Không phá vỡ `cargo test --workspace`** (đang 87/87 pass). Sau mỗi thay đổi lớn: chạy lại.
3. **Không thêm dependencies bên ngoài** cho Rust core (repo đang zero-dependency ngoài std). Nếu thật sự cần, hãy tự triển khai hoặc bàn luận trước.
4. **FFI thay đổi phải đồng bộ 3 nơi**: `native-shim/include/lite_runtime_shim.h`, `rust-core/crates/lite-runtime/include/hm_lite_ffi.h`, và code Rust. (Nếu thêm export mới: cập nhật cả `napi_entry.cpp` `Init()` và `Index.ets`.)
5. **Không commit secrets** (keystore, password, profile p7b). Dùng env vars hoặc placeholder.
6. **Commit từng bước nhỏ**, mỗi commit 1 nhiệm vụ, message rõ ràng.
7. **Log là công cụ debug chính**: thêm hilog `HIP` rõ ràng cho từng giai đoạn (prepare, map, enter, syscall miss, symbol miss). Trên máy thật: `hdc shell hilog | grep HarmononiosLite`.
8. **Không chạy guest trên host trực tiếp** (host test chỉ cho logic thuần). Mọi thứ liên quan ARM64/device phải test trên thiết bị.
9. **Nếu gặp điều mơ hồ**: ưu tiên giữ nguyên hành vi hiện có, thêm log, và ghi chú TODO trong code thay vì tự ý đổi thiết kế.

---

## Phụ lục A — Các chuỗi FFI hiện có (tóm tắt nhanh)

| Hàm | Mô tả | Đã dùng ở |
|---|---|---|
| `hm_lite_init_session(cfg, &handle)` | init session + services + optional cache/hot-clusters | `napi_entry.cpp` |
| `hm_lite_prepare_macho_image(handle, path, slide, ...)` | PAC strip + svc→brk + fixups → prepared | `guest_exec_shim.cpp` |
| `hm_lite_prepared_macho_segment(prepared, i, ...)` | segment descriptor + bytes | `guest_exec_shim.cpp` |
| `hm_lite_free_prepared_macho(prepared)` | free | `guest_exec_shim.cpp` |
| `hm_lite_dispatch_session_syscall(sysno, args, argc)` | syscall router (gọi từ SIGTRAP) | `guest_exec_shim.cpp` |
| `hm_lite_handle_page_fault(addr)` | pager fault | `guest_exec_shim.cpp` |
| `hm_lite_attach_surface(handle, window, surface_id, w,h,dpr,ppi)` | lưu surface dims (ignores window) | `napi_entry.cpp` |
| `hm_lite_send_touch(handle, action, id, x, y, ts)` | push vào TouchQueue | `napi_entry.cpp` |
| `hm_lite_get_hud_stats(&out)` | FPS/RSS (fps hiện=0) | `napi_entry.cpp` |
| `hm_lite_on_background(handle)` | reclaim | `napi_entry.cpp` |
| `hm_lite_prefault_hot_clusters(count)` | prefault | chưa dùng |
| `hm_lite_bootstrap_lookup(name)` | mach service port | chưa dùng từ C++ |
| `hm_lite_prefs_get/set`, `keychain_get/set` | prefs/keychain | chưa dùng từ C++ |

---

## Phụ lục B — Các hằng số quan trọng đã có

- `PAGE_SIZE = 16384` (16 KiB), `PAGE_SHIFT = 14`, cluster mặc định `16` trang (256 KiB) — `rust-core/crates/lite-pager/src/cache_index.rs`, `pager.rs`.
- `DEFAULT_BUDGET_MB = 160`, `DEFAULT_IDLE_SEC = 6` — `reclaim.rs`.
- Kirin 9000S topology: little `[0..3]`, perf `[4..11]`, prime `[10..11]` — `pager_qos_shim.cpp`.
- Vulkan: `VK_OHOS_surface` (stType=1000068000), swapchain config default 3 images — `napi_entry.cpp`, `lite-gpu/src/swapchain.rs`.
- Guest stack default 8 MB; guest QOS(5)+perf; reclaim QOS(0)+little.
- HAP/HSP outputs unsigned: `ohos/*/build/default/outputs/default/*-unsigned.{hap,hsp}`.

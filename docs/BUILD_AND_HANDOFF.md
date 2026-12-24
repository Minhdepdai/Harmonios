# HarmoniosLite — Hướng dẫn Build, Tối ưu Phần cứng & Bàn giao (Developer & Agent Handoff)

Tài liệu này cung cấp hướng dẫn đầy đủ, độc lập nền tảng để build, kiểm thử, triển khai lên thiết bị HarmonyOS NEXT và tiếp nối phát triển **HarmoniosLite** (runtime 3 tầng chạy ứng dụng iOS ARM64 Mach-O trực tiếp trên HarmonyOS NEXT API 24 / SDK `6.1.1(24)`).

---

## 1. Tổng quan Kiến trúc & Sơ đồ Thư mục

HarmoniosLite loại bỏ việc boot toàn bộ Darwin userspace (~55 daemon) và tránh nhân bản `dyld_shared_cache` (~7 GB) cho từng app bằng kiến trúc 3 tầng:

- **Layer 1 — Shared Base HSPs (`ohos/base-runtime` + `ohos/base-ioscache`)**: Chứa runtime native (`libharmonios_lite.so`) và bộ nhớ đệm iOS dùng chung (`dyld_shared_cache`, `ios-root`). Tất cả app iOS dùng chung **một `bundleName` chủ** (`fun.oboard.harmonios.lite`) để vượt qua giới hạn ký cross-bundle HSP khi sideload dev, kết hợp `SpecifiedAbility` (`launchType: "specified"`) để cách ly mỗi app thành 1 tiến trình OS và sandbox riêng (`guest-data/<bundleId>`).
- **Layer 2 — Rust-First Core (`rust-core/`) & Native Shim (`native-shim/`)**: Hiện thực hóa ~55 dịch vụ hệ thống iOS in-process bằng Rust, kết hợp lớp cầu nối C++ N-API, QoS/CPU affinity, eager Vulkan prewarm và clean-page reclaim.
- **Layer 3 — Thin Standalone App Packaging (`ohos/app-template` + `lite-pack`)**: Vỏ HAP mỏng cho từng app iOS, chỉ chứa payload `.app`, manifest trỏ tới `base_runtime` + `base_ioscache`, và giao diện `XComponent` với scale `0.62x` + lề chống chạm nhầm.

### Sơ đồ Thư mục

```text
HarmoniosLite/
├── README.md
├── docs/
│   ├── ARCHITECTURE.md                  # Tài liệu thiết kế kiến trúc 3 tầng
│   └── BUILD_AND_HANDOFF.md             # Tài liệu hướng dẫn build & bàn giao (file này)
├── rust-core/                           # Rust workspace (edition 2021, opt-level=3, lto="thin")
│   ├── Cargo.toml
│   └── crates/
│       ├── lite-ipc/                    # Mach port table, XPC codec (magic w00t), bootstrap namespace
│       ├── lite-services/               # Pure-Rust thay thế ~55 daemon (cfprefsd, securityd, lsd, ...)
│       ├── lite-darwin/                 # Darwin BSD/Mach syscall router, ulock (unfair lock), kqueue
│       ├── lite-pager/                  # 16 KiB DataPager, CacheIndex O(log N), MADV_DONTNEED reclaim
│       ├── lite-kits/                   # Bridge trực tiếp tới HMOS kits (Foundation, Security, Net, Media)
│       ├── lite-gpu/                    # Maleoon Vulkan 1.2 caps, pipeline cache, HMVKPC01 disk cache
│       ├── lite-runtime/                # Staticlib (liblite_runtime.a) + LiteSession + C-ABI FFI
│       └── lite-pack/                   # CLI đóng gói (init-app, verify, inspect-opt)
├── native-shim/                         # C++17 N-API + QoS + Vulkan prewarm + Pager shim
│   ├── CMakeLists.txt                   # Build libharmonios_lite.so (liên kết liblite_runtime.a)
│   ├── include/
│   │   └── lite_runtime_shim.h          # Hợp đồng FFI & khai báo QoS/Topology/Vulkan prewarm
│   └── src/
│       ├── napi_entry.cpp               # N-API exports + eager vkCreateDevice trước guest VA
│       └── pager_qos_shim.cpp           # Kirin 9000S topology, OH_QoS_SetThreadQoS, MADV_DONTNEED
└── ohos/                                # Project DevEco Studio 6.1.1 / SDK 6.1.1(24)
    ├── build-profile.json5              # Cấu hình SDK 6.1.1(24), BiSheng compiler, danh sách modules
    ├── oh-package.json5                 # OHPM root manifest
    ├── AppScope/app.json5               # Host bundleName: fun.oboard.harmonios.lite
    ├── hvigor/hvigor-config.json5       # Hvigor 6.1.1
    ├── base-runtime/                    # Layer 1 HSP: base_runtime (N-API + LiteRuntimeBridge)
    ├── base-ioscache/                   # Layer 1 HSP: base_ioscache (SharedCacheLocator)
    └── app-template/                    # Layer 3 Entry HAP: app_template (SpecifiedAbility + HUD)
```

### Chi tiết 8 Rust Crates (`rust-core/crates/`)

| Crate | Thành phần chính | Trách nhiệm |
| :--- | :--- | :--- |
| **`lite-ipc`** | `port_table`, `xpc`, `bootstrap` | Bảng Mach port lock-free trong tiến trình, bộ mã hóa/giải mã XPC (`XPC_MAGIC_W00T`), và `BootstrapNamespace` định tuyến dịch vụ hoặc trả lỗi tức thì (không treo app). |
| **`lite-services`** | `cfprefsd`, `securityd`, `containermanager`, `lsd`, `system_stubs` | Hiện thực pure-Rust cho ~55 daemon iOS (`cfprefsd`, `securityd`, `containermanagerd`, `lsd`, `runningboardd`, `backboardd`, `CARenderServer`, `logd`, `MobileGestalt`, `NotificationCenter`, `timed`, `KeepAliveStub`), lưu dữ liệu vào `guest-data/<bundleId>`. |
| **`lite-darwin`** | `syscall`, `ulock`, `kqueue` | Bộ định tuyến syscall Darwin (`hm_lite_dispatch_syscall`), đồng bộ `ulock` (`os_unfair_lock` wait/wake), và `KqueueEngine` (`EVFILT_READ/WRITE/TIMER/USER/MACHPORT/EXCEPT`). |
| **`lite-pager`** | `cache_index`, `pager`, `reclaim` | `LiteDataPager` trang 16 KiB (`PAGE_SIZE = 16384`), tìm kiếm nhị phân `O(log N)`, fault clustering 16 trang (256 KiB), `prefault_hot_clusters`, và `BackgroundReclaimer` (`MADV_DONTNEED`). |
| **`lite-kits`** | `foundation`, `security`, `network`, `hmos_media` | Cầu nối trực tiếp từ Rust tới các dịch vụ/cấu hình HarmonyOS (`FoundationBridge`, `SecurityBridge`, `NetworkConfig`, `HmosAudioSpec`, `HmosHapticsSpec`). |
| **`lite-gpu`** | `caps`, `pipeline_cache`, `swapchain`, `vk_backend` | Giới hạn phần cứng Maleoon Vulkan 1.2 (`max_wg = 512`), `RenderPipelineCache` (8192) & `ComputePipelineCache` (2048) với partial eviction, `SwapchainConfig`, và disk cache `HMVKPC01`. |
| **`lite-runtime`** | `LiteSession`, `include/hm_lite_ffi.h` | Biên dịch thành `rlib` và `staticlib` (`liblite_runtime.a`), khởi tạo session theo từng tiến trình app và xuất C-ABI FFI cho `native-shim`. |
| **`lite-pack`** | `main`, `manifest`, `ipa`, `aot_opt` | CLI zero-dependency hỗ trợ `init-app`, `verify`, và `inspect-opt` (sinh `got_patches.json`, `shader_prewarm.json`, `hot_clusters_<bundleId>.bin`). |

---

## 2. Yêu cầu Môi trường & Biến Môi trường

### Công cụ bắt buộc (Windows / Linux)

1. **Rust Toolchain**:
   - `rustc` & `cargo` (edition 2021) cài qua `rustup`.
   - Cài target cross-compile HarmonyOS ARM64:
     ```bash
     rustup target add aarch64-unknown-linux-ohos
     ```
2. **DevEco Studio `6.1.1` & HarmonyOS NEXT SDK `6.1.1(24)`**:
   - IDE: DevEco Studio `6.1.1` (kèm Hvigor `6.1.1`, BiSheng native compiler, `ohpm`, `hdc`, `hap-sign-tool.jar`).
   - API / SDK: `targetSdkVersion` & `compatibleSdkVersion` đều là `6.1.1(24)`.
3. **Biến môi trường khuyến nghị**:
   - `DEVECO_SDK_HOME`: Trỏ tới thư mục SDK của DevEco Studio (chứa thư mục `default/openharmony/native` và `default/hms`).
   - `PATH`: Bổ sung `command-line-tools/bin` (hoặc thư mục chứa `hvigorw.bat` / `hvigorw`, `ohpm`, `hdc`) và `%USERPROFILE%\.cargo\bin` (Windows) hoặc `$HOME/.cargo/bin` (Linux).
   - Biến cross-compile C/Rust (khi chạy `cargo` trực tiếp ngoài CMake):
     - `CC_aarch64_unknown_linux_ohos`: `<OHOS_NDK_LLVM_BIN>/clang`
     - `AR_aarch64_unknown_linux_ohos`: `<OHOS_NDK_LLVM_BIN>/llvm-ar`
     - `CFLAGS_aarch64_unknown_linux_ohos`: `--target=aarch64-linux-ohos --sysroot=<OHOS_SYSROOT_SHORT_PATH>`
     - `RUSTFLAGS`: `"-C target-feature=+lse"`
   - Biến tùy chọn cho `native-shim/CMakeLists.txt`:
     - `HM_LITE_CARGO_TARGET_DIR`: Ghi đè thư mục `target/` của Cargo (mặc định: `rust-core/target`).
     - `HM_LITE_BUILD_RUST`: `ON` (mặc định, CMake tự gọi `cargo build`) hoặc `OFF` nếu dùng `liblite_runtime.a` đã build sẵn.

> [!NOTE]
> Trên Windows, nếu đường dẫn `CMAKE_SYSROOT` của OHOS NDK chứa khoảng trắng (ví dụ `Program Files`), `native-shim/CMakeLists.txt` tự động chuyển sang đường dẫn ngắn 8.3 (`cmd /c for %I in (...) do @echo %~sI`) để tránh lỗi tách flag trong `CFLAGS_aarch64_unknown_linux_ohos`.

> [!CAUTION]
> **Bảo mật thông tin ký (Signing)**: Không bao giờ lưu mật khẩu keystore, key alias password hay file `.p12`/`.p7b` thật vào Git hoặc tài liệu. Luôn dùng biến môi trường hoặc placeholder (`<KEYSTORE_PASS>`, `<KEY_PASS>`, `<CERT_P12>`, `<PROFILE_P7B>`).

---

## 3. Lệnh Build & Kiểm thử Từng bước

### Bước 3.1: Kiểm thử Rust Unit Tests & Cross-Check

Chạy toàn bộ unit tests trên host và kiểm tra khả năng cross-compile sang `aarch64-unknown-linux-ohos`:

```powershell
# PowerShell (Windows) hoặc bash (Linux)
cd D:\workspace\HarmoniosLite\rust-core

# Chạy toàn bộ unit tests của 8 crates
cargo test --workspace

# Kiểm tra biên dịch chéo sang HarmonyOS ARM64
cargo check --workspace --target aarch64-unknown-linux-ohos
```

### Bước 3.2: Build Staticlib (`lite-runtime`) & `lite-pack` CLI

```powershell
cd D:\workspace\HarmoniosLite\rust-core

# Build liblite_runtime.a (ARM64 + LSE atomics, release profile: opt-level=3, lto=thin)
$env:RUSTFLAGS = "-C target-feature=+lse"
cargo build --release --target aarch64-unknown-linux-ohos -p lite-runtime
# Kết quả: rust-core/target/aarch64-unknown-linux-ohos/release/liblite_runtime.a

# Build CLI lite-pack trên host
cargo build --release -p lite-pack
```

Các lệnh chính của `lite-pack`:

```powershell
# 1. Khởi tạo cấu trúc gói app độc lập (manifest.json, shortcut, guest-data/<bundleId>)
.\target\release\lite-pack.exe init-app `
  --bundle-id com.example.myapp `
  --name "MyApp" `
  --executable MyApp `
  --soname libhm_target_myapp.so `
  --out .\out\myapp

# 2. Kiểm tra tính hợp lệ của manifest & tham chiếu HSP (base_runtime, base_ioscache)
.\target\release\lite-pack.exe verify .\out\myapp\manifest.json

# 3. Quét .app bundle để sinh artifact tối ưu AOT (got_patches.json, shader_prewarm.json, hot_clusters_<bundleId>.bin)
.\target\release\lite-pack.exe inspect-opt `
  --app-dir .\Payload\MyApp.app `
  --bundle-id com.example.myapp `
  --out .\out\myapp\opt
```

### Bước 3.3: Build OHOS Shared HSP (`base_runtime`, `base_ioscache`) & Entry HAP (`app_template`)

Có thể mở thư mục `ohos/` trực tiếp trong **DevEco Studio `6.1.1`** hoặc chạy từ dòng lệnh bằng `hvigorw.bat` (Windows) / `hvigorw` (Linux):

```powershell
cd D:\workspace\HarmoniosLite\ohos

# Cài đặt dependencies OHPM (lần đầu)
ohpm install --all

# Build 2 Shared HSP (Layer 1) — lưu ý base_runtime sẽ tự kích hoạt CMake -> cargo build nếu cần
hvigorw.bat assembleHsp --mode module -p module=base_runtime@default,base_ioscache@default -p product=default -p buildMode=release --no-daemon

# Build Entry HAP (Layer 3)
hvigorw.bat assembleHap --mode module -p module=app_template@default -p product=default -p buildMode=release --no-daemon
```

Sản phẩm chưa ký nằm tại:
- `ohos/base-runtime/build/default/outputs/default/base_runtime-default-unsigned.hsp`
- `ohos/base-ioscache/build/default/outputs/default/base_ioscache-default-unsigned.hsp`
- `ohos/app-template/build/default/outputs/default/app_template-default-unsigned.hap`

### Bước 3.4: Ký Gói (`hap-sign-tool.jar`) & Cài đặt (`bm install`)

Nếu build ngoài IDE (không cấu hình `signingConfigs` trong `ohos/build-profile.json5`), ký từng file `.hsp` và `.hap` bằng `hap-sign-tool.jar` (tất cả dùng chung `bundleName: fun.oboard.harmonios.lite`):

```powershell
# Ví dụ ký 1 module (lặp lại cho base_runtime, base_ioscache, app_template)
java -jar "<DEVECO_SDK_HOME>\default\openharmony\toolchains\lib\hap-sign-tool.jar" sign-app `
  -keyAlias "<KEY_ALIAS>" `
  -signAlg "SHA256withECDSA" `
  -mode "localSign" `
  -appCertFile "<CERT_CER>" `
  -profileFile "<PROFILE_P7B>" `
  -inFile "<UNSIGNED_HAP_OR_HSP>" `
  -keystoreFile "<KEYSTORE_P12>" `
  -outFile "<SIGNED_HAP_OR_HSP>" `
  -keyPwd "<KEY_PASS>" `
  -keystorePwd "<KEYSTORE_PASS>"
```

Đẩy các gói đã ký lên thiết bị qua `hdc` và cài đặt đồng bộ:

```powershell
hdc shell mkdir -p /data/local/tmp/harmonios-lite
hdc file send base_runtime-default-signed.hsp /data/local/tmp/harmonios-lite/
hdc file send base_ioscache-default-signed.hsp /data/local/tmp/harmonios-lite/
hdc file send app_template-default-signed.hap /data/local/tmp/harmonios-lite/

# Cài đặt toàn bộ HSP + HAP trong cùng 1 lệnh bm install
hdc shell bm install -p /data/local/tmp/harmonios-lite/
```

---

## 4. Cấu hình Tối ưu Phần cứng (`ALN-AL80` Kirin 9000S + Maleoon 910 + 12 GB RAM)

Các tham số dưới đây được thiết kế và hardcode/cấu hình sẵn cho phần cứng tham chiếu **Huawei Mate 60 Pro (`ALN-AL80`)**:

### 4.1. ISA & Compiler Flags
- **C/C++ (`native-shim/CMakeLists.txt`)**:
  - `-O3 -march=armv8.2-a+lse+dotprod+rcpc -fvisibility=hidden`
  - `LSE`: Atomic CAS/fetch-add tốc độ cao cho `lite-ipc` và ObjC ARC retain/release.
  - `DotProd`: Tăng tốc tính toán vector/ảnh.
  - `RCPC`: Ngữ nghĩa `LDAPR` (Release-Consistent Processor-Consistent) phù hợp mô hình bộ nhớ Apple Silicon.
- **Rust (`rust-core/Cargo.toml` + `RUSTFLAGS`)**:
  - `RUSTFLAGS="-C target-feature=+lse"`
  - `[profile.release]`: `opt-level = 3`, `lto = "thin"`, `codegen-units = 2`.

### 4.2. CPU Topology & HarmonyOS QoS (`native-shim/src/pager_qos_shim.cpp`)
- **Topology Kirin 9000S (12 luồng)**:
  - `little = [0..3]` (4x Cortex-A510).
  - `perf = [4..11]` (6x Taishan mid `[4..9]` + 2x Taishan prime `[10..11]`).
  - `prime = [10..11]`.
- **Phân bổ QoS (`OH_QoS_SetThreadQoS` qua `libqos.so` / `libqos.z.so`) & CPU Affinity**:
  - **`QoS(5)` (`QOS_USER_INTERACTIVE`) + pin `perf [4..11]`**: Áp dụng cho các luồng nhạy độ trễ (`Render`, `Ui`, `VSync`).
  - **`QoS(0)` (`QOS_BACKGROUND`) + pin `little [0..3]`**: Áp dụng cho luồng nền dọn trang nhớ (`hm:reclaim`) và prewarm (`hm_slot_prewarm`).

### 4.3. Quy tắc Maleoon 910 Vulkan (`lite-gpu` & `napi_entry.cpp`)
- **Eager `vkCreateDevice` trước VPM/Guest VA**:
  - Driver GPU Maleoon 910 (`hvgr_v200`) cần cấp phát vùng địa chỉ ảo (VA) nội bộ trong dải 4 GB thấp. Nếu nạp 7 GB `dyld_shared_cache` hoặc VPM trước khi khởi tạo Vulkan, `vkCreateDevice` sẽ lỗi (`process create 4g fail` / `VK_ERROR_OUT_OF_DEVICE_MEMORY`).
  - `prewarm_vulkan_device_before_guest_va()` trong `napi_entry.cpp` gọi `vkCreateInstance` -> `vkEnumeratePhysicalDevices` -> `vkCreateDevice` ngay khi `startStandaloneApp` chạy, **trước** khi `lite-runtime` map cache.
- **Workgroup & Pipeline Cache**:
  - `MALEOON_MAX_COMPUTE_WORK_GROUP_INVOCATIONS = 512` (`max_wg = 512`, `max_compute_work_group_size = [512, 512, 64]`). Hàm `clamp_compute_workgroup` co dần trục Z -> Y -> X để giữ wavefront locality theo trục X.
  - `RenderPipelineCache`: giới hạn `8192` entries, khi đầy chỉ evict một phần (`2048` entries LRU cũ nhất) — tránh xóa sạch cache gây giật khung hình.
  - `ComputePipelineCache`: giới hạn `2048` entries, partial eviction `512` entries.
- **Disk Cache (`HMVKPC01`)**:
  - Lưu tại `<filesDir>/vk_cache/lite_pipeline.bin` với header 48 byte (`HMVKPC01` + `vendor_id` + `device_id` + `pipeline_cache_uuid` + checksum FNV-1a 64-bit) và ghi atomic qua file tạm.

### 4.4. Quản lý Bộ nhớ / ZRAM (`lite-pager` & `pager_qos_shim.cpp`)
- **`MADV_DONTNEED` cho clean pages**:
  - `LiteDataPager` quản lý theo trang **16 KiB** (`PAGE_SIZE = 16384`), fault theo cụm 16 trang (256 KiB).
  - `BackgroundReclaimer` (`budget_mb = 160`, `idle_sec = 6`) gọi `madvise(..., MADV_DONTNEED)` trên các trang `CleanFileBacked` (clean `packFd` / `dyld_shared_cache`), giải phóng RSS trực tiếp mà **không đẩy vào ZRAM**, đồng thời đánh dấu `Reclaimed` để tránh gọi lại nhiều lần.
- **Hot Cluster Pre-fault**:
  - File `hot_clusters_<bundleId>.bin` (định dạng `HMLHC001`) lưu danh sách cụm trang nóng khi khởi động, được `hm_lite_prefault_hot_clusters` nạp theo batch lúc app launch.

### 4.5. UI Scale & Lề Chống Chạm Nhầm (`AppEntryAbility.ets` & `StandalonePage.ets`)
- **Render Scale mặc định**: **`0.62x`** (cho phép chỉnh `0.40..1.00`, presets HUD: `0.50x`, `0.62x`, `0.75x`, `1.00x`).
- **Lề bảo vệ cử chỉ hệ thống**: **`{ left: 28, right: 28, top: 32, bottom: 44 }`** (`{28, 28, 32, 44}`), kết hợp `borderRadius(26)` và `mainWindow.setGestureBackEnabled(false)` để tránh vuốt nhầm thanh điều hướng hoặc cạnh cong màn hình.

---

## 5. Trạng thái Hiện tại & Roadmap Tiếp theo

### Đã hoàn thành & Kiểm chứng
- **Rust Core (`rust-core/`)**: Toàn bộ 8 crates (`lite-ipc`, `lite-services`, `lite-darwin`, `lite-pager`, `lite-kits`, `lite-gpu`, `lite-runtime`, `lite-pack`) đã viết xong khung lõi, biên dịch sạch sang `aarch64-unknown-linux-ohos` (`cargo check --workspace --target aarch64-unknown-linux-ohos`) và pass **64/64 unit tests** (`cargo test --workspace`: `lite-darwin` 13, `lite-gpu` 12, `lite-ipc` 8, `lite-kits` 5, `lite-pack` 10, `lite-pager` 7, `lite-runtime` 1, `lite-services` 8).
- **Native Shim (`native-shim/`)**: Hoàn chỉnh `CMakeLists.txt`, N-API bridge (`startStandaloneApp`, `attachSurface`, `sendTouch`, `getHudStats`), eager Vulkan `vkCreateDevice` prewarm, Kirin 9000S topology + `OH_QoS_SetThreadQoS` + `MADV_DONTNEED`.
- **OHOS Project (`ohos/`)**: Hoàn chỉnh cấu trúc 3 module (`base_runtime`, `base_ioscache`, `app_template`) với `SpecifiedAbility`, `SharedCacheLocator`, `StandalonePage` và live performance HUD.

### Việc cần Port / Nối tiếp từ `Harmonios-standalone-rust` để chạy `.ipa` thực chiến
1. **Đồng bộ hợp đồng FFI giữa `native-shim` và `lite-runtime`**:
   - Hiện `native-shim/include/lite_runtime_shim.h` khai báo `hm_lite_init_session(const HmLiteSessionConfig*, uint64_t*)` (dùng weak fallback trong `napi_entry.cpp`), trong khi `rust-core/crates/lite-runtime/include/hm_lite_ffi.h` khai báo `hm_lite_init_session(const char* bundle_id, const char* data_root)`. Cần thống nhất chữ ký FFI và hiện thực đầy đủ `hm_lite_attach_surface`, `hm_lite_send_touch`, `hm_lite_get_hud_stats` trong `lite-runtime`.
2. **Nối bộ nạp ARM64 Mach-O & `dyld_shared_cache` thật**:
   - Port/kết nối Mach-O loader, `dyld_shared_cache` `mmap` trực tiếp từ `base_ioscache`, rebase/bind symbol, và áp dụng `got_patches.json` (từ `lite-pack inspect-opt`) vào vùng GOT/stub của binary khách.
3. **Hoàn thiện luồng giải nén & đóng gói `.ipa` trong `lite-pack`**:
   - Bổ sung giải nén ZIP (`Payload/*.app`), đọc `Info.plist`, trích icon/entitlements và tự động sinh module HAP trong `ohos/` (chèn vào khối `BEGIN/END GENERATED GUEST MODULES` của `ohos/build-profile.json5`).
4. **Nối Pipeline Render Vulkan thực tế (`lite-gpu`)**:
   - Gắn `OHNativeWindow` vào `VkSurfaceKHR` (`VK_OHOS_surface`) + `VkSwapchainKHR`, nối bộ dịch Metal -> Vulkan command buffer và prewarm shader từ `shader_prewarm.json` với disk cache `HMVKPC01`.
5. **Đóng gói `base_ioscache` & Kiểm thử trên máy thật `ALN-AL80`**:
   - Nạp `dyld_shared_cache_arm64e` + `ios-root` vào `base_ioscache` (hoặc `/data/storage/el2/base/haps/base_ioscache/files`), cấu hình signing profile trên DevEco Studio và chạy kiểm thử end-to-end với một `.ipa` thật trên thiết bị Kirin 9000S.

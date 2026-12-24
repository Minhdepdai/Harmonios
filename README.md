# HarmoniosLite

**HarmoniosLite** is a clean, lightweight, 3-layer runtime for running iOS (ARM64 Mach-O) applications directly on **HarmonyOS NEXT** (API 24 / SDK `6.1.1(24)`) without booting a full iOS userspace or duplicating the 7 GB `dyld_shared_cache` per application.

Instead of emulating ~55 iOS background daemons, HarmoniosLite replaces them with direct in-process Rust services (`rust-core/`) and shares the native runtime + iOS system framework cache across all installed iOS apps via HarmonyOS NEXT Shared Packages (HSPs).

---

## 3-Layer Architecture Overview

```
+-----------------------------------------------------------------------------+
|  Layer 3: Thin Standalone App Packaging (ohos/app-template + lite-pack CLI) |
|  - 1 OS process per iOS app (SpecifiedAbility multi-instance isolation)     |
|  - Thin HAP shell (~MBs) containing only the app's .app payload & manifest  |
|  - Eager Vulkan vkCreateDevice (Maleoon 910 4G VA OOM prevention)           |
|  - Kirin 9000S (ARMv8.2 + LSE + DotProd + RCPC) tuned execution             |
|  - 0.62x display scale + {28, 28, 32, 44} gesture-safe margins              |
|  - MADV_DONTNEED clean pager for low RSS footprint                          |
+-----------------------------------------------------------------------------+
|  Layer 2: Rust-First Core (rust-core/)                                      |
|  - lite-ipc      : In-process Mach port / XPC message router                |
|  - lite-services : Replaces ~55 iOS daemons (launchd, SpringBoard,          |
|                    backboardd, xpcproxy, cfprefsd, securityd, lsd,          |
|                    runningboardd, containermanagerd, ...)                   |
|  - lite-gpu      : Vulkan/Metal translation & Maleoon 910 VA allocator      |
|  - lite-runtime  : Mach-O loader, dyld_shared_cache pager, sandbox bridge   |
|  - lite-pack     : CLI tool to package .ipa/.app bundles into thin HAPs     |
|  - Backed directly by HarmonyOS sandbox: guest-data/<bundleId>              |
+-----------------------------------------------------------------------------+
|  Layer 1: Shared Base HSPs (ohos/base-runtime + ohos/base-ioscache)         |
|  - base_runtime  : Shared Rust/C++ native runtime & ArkTS host bridge HSP   |
|  - base_ioscache : Shared ~7 GB iOS dyld_shared_cache & system frameworks   |
|  - Shared across all iOS apps via 1 host bundle + SpecifiedAbility          |
|    (avoids HarmonyOS NEXT cross-bundle HSP signing restrictions in dev      |
|     sideloading while keeping only one copy of the 7 GB cache on disk)      |
+-----------------------------------------------------------------------------+
```

See [docs/ARCHITECTURE.md](docs/ARCHITECTURE.md) for full design details, memory layout, daemon replacement mapping, and hardware-specific tuning, and [docs/BUILD_AND_HANDOFF.md](docs/BUILD_AND_HANDOFF.md) for the step-by-step build, testing, device deployment, and developer/agent handoff guide.

---

## Repository Layout

```text
HarmoniosLite/
├── README.md
├── docs/
│   ├── ARCHITECTURE.md          # Detailed 3-layer architecture & design rationale
│   └── BUILD_AND_HANDOFF.md     # Build, test, hardware tuning & handoff guide (VI)
├── rust-core/
│   ├── Cargo.toml               # Rust workspace (lto = "thin", opt-level = 3)
│   └── crates/
│       ├── lite-ipc/            # In-process Mach IPC & XPC dispatcher
│       ├── lite-services/       # Direct Rust replacements for ~55 iOS daemons
│       ├── lite-gpu/            # Vulkan/Metal bridge & eager vkCreateDevice
│       ├── lite-runtime/        # Mach-O loader, MADV_DONTNEED pager, runtime
│       └── lite-pack/           # CLI packager for thin standalone app HAPs
└── ohos/
    ├── build-profile.json5      # DevEco Studio 6.1.1 / SDK 6.1.1(24) project config
    ├── oh-package.json5         # OHPM root manifest
    ├── AppScope/
    │   └── app.json5            # Host bundle: fun.oboard.harmonios.lite
    ├── hvigor/
    │   └── hvigor-config.json5  # Hvigor 6.1.1 build configuration
    ├── base-runtime/            # Layer 1 HSP: base_runtime
    ├── base-ioscache/           # Layer 1 HSP: base_ioscache (7 GB shared cache)
    └── app-template/            # Layer 3 HAP template: app_template
```

---

## Target Platform & Requirements

- **OS**: HarmonyOS NEXT (API 24 / `6.1.1(24)`)
- **IDE / Toolchain**: DevEco Studio `6.1.1`, BiSheng native compiler, Hvigor `6.1.1`
- **Rust Toolchain**: `rustc` / `cargo` with `aarch64-unknown-linux-ohos` target
- **Primary Reference Hardware**: Huawei Mate 60 / MatePad series (Kirin 9000S — ARMv8.2-A with LSE, DotProd, RCPC; Maleoon 910 GPU)

---

## Quick Start

1. **Build the Rust core workspace** (`rust-core/`):
   ```bash
   cd rust-core
   cargo build --release
   ```
2. **Open the HarmonyOS NEXT project** (`ohos/`) in DevEco Studio `6.1.1`, configure signing for bundle `fun.oboard.harmonios.lite`, and build `base_runtime`, `base_ioscache`, and `app_template`.
3. **Package an iOS app** using `lite-pack` to generate a thin guest HAP module that links against `base_runtime` and `base_ioscache` without duplicating the 7 GB `dyld_shared_cache`.

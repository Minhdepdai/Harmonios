# Harmonios Installer

Standalone desktop installer for Harmonios built with Native Shell (`nsh` 0.8.1) and an embedded Rust native backend (`harmonios-installer-native`) linking `harmonios-converter`.

## Architecture (Phase 2 — Zero DevEco / Zero Xcode / Zero `hdiutil`)

- **Pure-Rust ELF64 Generator** (`tools/converter/src/toolkit/elf_builder.rs`):
  - Directly generates AArch64 OHOS `ET_DYN` shared libraries for both per-app `libhm_target_<module>.so` and streaming `libhm_ioscache.so` — no `clang`, no `ld.lld`, no `llvm-nm`, no multi-GB intermediate `.o` files.
- **Zero-`hvigorw` HAP/HSP Template Repacker** (`tools/converter/src/toolkit/hap_repack.rs`):
  - Repacks prebuilt unsigned HAP/HSP templates (`harmonios`, `hmruntime`, `ioscache`, `guest`) using in-place fixed-length Panda `.abc` patching (with Adler-32 recomputation), in-place `libhm_load_probe` `.so` patching, pure-Rust `RestoolV2` `resources.index` UTF-8 rewriting, CgBI PNG icon normalization, and `hap-sign-tool.jar` signing.
- **Zero-`hdiutil` IPSW / UDIF DMG / Read-Only APFS + Simulator Dual-Source Extractor** (`tools/converter/src/toolkit/ipsw_fs.rs`):
  - Reads UDIF `koly`/`blkx` DMG images and APFS containers/volumes directly in pure Rust (cross-platform, no `hdiutil` mount).
  - Supports IPSW-only standalone extraction and optional macOS Xcode Simulator auto-detection for fonts/CoreEmoji/`default.metallib` while strictly enforcing `ProductBuildVersion` matching for `SFSymbols` and `UIKitCore`.
- **Desktop GUI (`nsh`)**:
  - **Device Wizard**: Auto-discovers USB & Wi-Fi HarmonyOS phones via bundled/detected `hdc`, reads model/OS/UDID, supports `hdc tconn`.
  - **Environment Health Check & One-Click Setup**: Inspects host toolchains, `.p7b` UDID authorization, and device runtime (`harmonios.hap`, `hmruntime.hsp`, `ioscache.hsp`, `cache-data.pack`, fonts/SFSymbols).
  - **Drag-and-Drop `.ipa` / `.app` Installer**: Native file drop zone with instant Mach-O inspection (icon, name, Bundle ID, version, architecture, iOS vs Simulator platform check, FairPlay encryption check), one-click install, and installed guest app launch/uninstall.

## Running & Building

```sh
RUSTC_WRAPPER="" nsh check tools/installer
RUSTC_WRAPPER="" nsh test tools/installer
RUSTC_WRAPPER="" nsh build tools/installer
RUSTC_WRAPPER="" nsh dev tools/installer
```

## Bundling Standalone Toolchains (Optional for Distribution)

Place the following files in `tools/installer/resources/` to distribute without requiring DevEco Studio on the user's machine:

- `resources/toolchains/hdc`
- `resources/toolchains/hap-sign-tool.jar`
- `resources/toolchains/jre/bin/java` (or use system Java)
- `resources/templates/harmonios-unsigned.hap`
- `resources/templates/hmruntime-unsigned.hsp`
- `resources/templates/ioscache-template-unsigned.hsp`
- `resources/templates/guest-template-unsigned.hap`

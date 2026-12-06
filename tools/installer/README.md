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

## Building Standalone Installers (macOS & Windows)

Both macOS and Windows packages embed the prebuilt HarmonyOS runtime HAP/HSP templates (with zero Apple proprietary `dyld_shared_cache` binaries) and standalone OpenHarmony toolchains (`hdc` + `libusb_shared` + `hap-sign-tool.jar`):

- `templates/harmonios-unsigned.hap` — Launcher entry HAP (stripped of leftover test app rawfiles; zero `libharmonios.so`)
- `templates/hmruntime-unsigned.hsp` — Shared Rust Darwin kernel + Metal2Vulkan runtime (`libharmonios.so` + `libc++_shared.so`)
- `templates/ioscache-template-unsigned.hsp` — Metadata-only HSP shell (~160 KB; Apple cache is extracted locally on the user's computer from IPSW)
- `templates/guest-template-unsigned.hap` — Guest app shell template (`ets/modules.abc` + `libhm_load_probe_*.so`; zero leftover target `.so`)
- `toolchains/hdc` (`hdc.exe`) + `toolchains/libusb_shared.dylib` (`libusb_shared.dll`) + `toolchains/hap-sign-tool.jar`

At runtime the installer discovers bundled resources automatically from `<App>.app/Contents/Resources/{templates,toolchains}` (macOS), `<AppDir>/{templates,toolchains}` (Windows), or `HARMONIOS_RESOURCES_DIR`, and repacks `harmonios-unsigned.hap` / `hmruntime-unsigned.hsp` for the user's `.p7b` `bundleName` before signing.

### macOS (`.app` + drag-to-Applications `.dmg`)

```sh
RUSTC_WRAPPER="" ./tools/installer/scripts/package_macos.sh --version 0.2.0 --arch arm64
```

Outputs under `tools/installer/dist/macos/`:
- `Harmonios Installer.app`
- `Harmonios-Installer-0.2.0-macos-arm64.dmg`

### Windows (Portable `.zip` + Inno Setup `.exe`)

Run on Windows (`x64`) with `nsh`, Rust MSVC toolchain, Python 3, and optional Inno Setup 6 (`ISCC.exe`):

```powershell
.\tools\installer\scripts\package_windows.ps1 `
  -AppVersion 0.2.0 `
  -RuntimeDir C:\path\to\templates `
  -ToolchainDir C:\path\to\ohos-windows-toolchains
```

Outputs under `tools/installer/dist/windows/`:
- `Harmonios-Installer-0.2.0-windows-x64-portable.zip`
- `Harmonios-Installer-Setup-0.2.0-windows-x64.exe` (when Inno Setup 6 is installed)

### CI / Release

See [`.github/workflows/installer-release.yml`](../../.github/workflows/installer-release.yml) for automated macOS (`macos-latest`) + Windows (`windows-latest`) packaging on `workflow_dispatch` or `installer-v*` tags.

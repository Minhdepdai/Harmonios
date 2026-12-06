#!/usr/bin/env python3
"""Prepare clean, redistributable runtime HAP/HSP templates and toolchains
for bundling inside the standalone macOS (.app/.dmg) and Windows (.exe/.zip)
Harmonios Installer packages.

Zero Apple proprietary dyld shared cache binaries are ever included:
- harmonios-unsigned.hap: stripped of any leftover resources/rawfile/target/*
- hmruntime-unsigned.hsp: Rust Darwin kernel + Metal2Vulkan shared runtime
- ioscache-template-unsigned.hsp: metadata-only HSP shell (~200 KB, no libhm_ioscache.so)
- guest-template-unsigned.hap: stripped of leftover libhm_target_*.so and target/*
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import sys
import zipfile
from pathlib import Path


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def copy_zip_filtered(
    src: Path,
    dst: Path,
    *,
    drop_prefixes: tuple[str, ...] = (),
    drop_exact: set[str] | None = None,
    forbid_suffix: str | None = None,
) -> int:
    drop_exact = drop_exact or set()
    dst.parent.mkdir(parents=True, exist_ok=True)
    kept = 0
    with zipfile.ZipFile(src, "r") as zin, zipfile.ZipFile(dst, "w") as zout:
        for info in zin.infolist():
            name = info.filename
            if info.is_dir():
                continue
            if forbid_suffix and name.endswith(forbid_suffix):
                raise RuntimeError(
                    f"{src} contains forbidden entry {name} (would shadow hmruntime HSP)"
                )
            if name in drop_exact or any(name.startswith(p) for p in drop_prefixes):
                continue
            data = zin.read(name)
            compress = (
                zipfile.ZIP_STORED
                if name.endswith((".so", ".abc", ".png", ".car"))
                or name.startswith("resources/rawfile/sysroot/")
                else zipfile.ZIP_DEFLATED
            )
            zout.writestr(name, data, compress_type=compress)
            kept += 1
    return kept


def first_existing(candidates: list[Path]) -> Path | None:
    for p in candidates:
        if p.is_file():
            return p
    return None


def find_guest_template(root: Path) -> Path | None:
    preferred = root / "apps/guest_packing_list_1bc4f62d/build/default/outputs/default/guest_packing_list_1bc4f62d-default-unsigned.hap"
    if preferred.is_file():
        return preferred
    preferred_signed = root / "apps/guest_packing_list_1bc4f62d/build/default/outputs/default/guest_packing_list_1bc4f62d-default-signed.hap"
    if preferred_signed.is_file():
        return preferred_signed
    apps_dir = root / "apps"
    if apps_dir.is_dir():
        for child in sorted(apps_dir.iterdir()):
            if not child.name.startswith("guest_"):
                continue
            for suffix in ("-default-unsigned.hap", "-default-signed.hap"):
                cand = child / "build/default/outputs/default" / f"{child.name}{suffix}"
                if cand.is_file():
                    return cand
    return None


def main() -> int:
    parser = argparse.ArgumentParser(description="Stage runtime HAP/HSP & toolchains for installer packaging")
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--out", type=Path, required=True, help="Output resources directory")
    parser.add_argument(
        "--target-os",
        choices=("macos", "windows", "linux"),
        default="macos" if sys.platform == "darwin" else ("windows" if os.name == "nt" else "linux"),
    )
    parser.add_argument("--runtime-dir", type=Path, default=None, help="Optional prebuilt runtime templates directory")
    parser.add_argument("--toolchain-dir", type=Path, default=None, help="Optional DevEco/OHOS toolchains directory")
    parser.add_argument("--allow-missing-toolchains", action="store_true")
    args = parser.parse_args()

    root: Path = args.root.resolve()
    out: Path = args.out.resolve()
    tmpl_out = out / "templates"
    tc_out = out / "toolchains"
    tmpl_out.mkdir(parents=True, exist_ok=True)
    tc_out.mkdir(parents=True, exist_ok=True)

    manifest: dict[str, object] = {
        "targetOs": args.target_os,
        "hostPlatform": platform.platform(),
        "templates": {},
        "toolchains": {},
    }

    # 1. Runtime HAP/HSP templates
    rt_dir = args.runtime_dir
    launcher_src = first_existing(
        ([rt_dir / "harmonios-unsigned.hap"] if rt_dir else [])
        + [
            root / "harmonios/build/default/outputs/default/harmonios-default-unsigned.hap",
            root / "harmonios/build/default/outputs/default/harmonios-default-signed.hap",
        ]
    )
    runtime_src = first_existing(
        ([rt_dir / "hmruntime-unsigned.hsp"] if rt_dir else [])
        + [
            root / "hmruntime/build/default/outputs/default/hmruntime-default-unsigned.hsp",
            root / "hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp",
        ]
    )
    ioscache_src = first_existing(
        ([rt_dir / "ioscache-template-unsigned.hsp"] if rt_dir else [])
        + [
            root / "ioscache/build/default/outputs/default/ioscache-default-unsigned.hsp",
            root / "ioscache/build/default/outputs/default/ioscache-default-signed.hsp",
        ]
    )
    guest_src = first_existing(([rt_dir / "guest-template-unsigned.hap"] if rt_dir else [])) or find_guest_template(root)

    if not launcher_src or not runtime_src or not guest_src:
        raise RuntimeError(
            f"Missing required HarmonyOS runtime HAP/HSP build outputs:\n"
            f"  launcher: {launcher_src}\n  hmruntime: {runtime_src}\n  guest: {guest_src}"
        )

    launcher_dst = tmpl_out / "harmonios-unsigned.hap"
    copy_zip_filtered(
        launcher_src,
        launcher_dst,
        drop_prefixes=("resources/rawfile/target/",),
        drop_exact={"ets/sourceMaps.map"},
        forbid_suffix="libharmonios.so",
    )

    runtime_dst = tmpl_out / "hmruntime-unsigned.hsp"
    copy_zip_filtered(
        runtime_src,
        runtime_dst,
        drop_exact={"ets/sourceMaps.map"},
    )

    guest_dst = tmpl_out / "guest-template-unsigned.hap"
    # Keep libhm_load_probe_*.so and ets/modules.abc, strip leftover app binary & target .so
    with zipfile.ZipFile(guest_src, "r") as zin:
        target_libs = {
            n for n in zin.namelist() if n.startswith("libs/arm64-v8a/libhm_target_") and n.endswith(".so")
        }
    copy_zip_filtered(
        guest_src,
        guest_dst,
        drop_prefixes=("resources/rawfile/target/",),
        drop_exact=target_libs | {"ets/sourceMaps.map"},
    )

    if ioscache_src:
        ioscache_dst = tmpl_out / "ioscache-template-unsigned.hsp"
        copy_zip_filtered(
            ioscache_src,
            ioscache_dst,
            drop_exact={"libs/arm64-v8a/libhm_ioscache.so", "ets/sourceMaps.map"},
        )

    for p in sorted(tmpl_out.iterdir()):
        if p.is_file():
            manifest["templates"][p.name] = {
                "sizeBytes": p.stat().st_size,
                "sha256": sha256_file(p),
            }

    # 2. Standalone toolchains (hdc + libusb + hap-sign-tool.jar + optional ipsw)
    tc_roots: list[Path] = []
    if args.toolchain_dir:
        tc_roots.append(args.toolchain_dir)
    if env_tc := os.environ.get("OHOS_TOOLCHAINS_DIR"):
        tc_roots.append(Path(env_tc))
    if args.target_os == "macos":
        tc_roots.append(Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains"))
    elif args.target_os == "windows":
        tc_roots.extend([
            Path(r"C:\Program Files\Huawei\DevEco Studio\sdk\default\openharmony\toolchains"),
            Path(os.environ.get("LOCALAPPDATA", "")) / "Huawei/Sdk/openharmony/toolchains",
        ])
    tc_roots.append(root / "artifacts/tools")

    hdc_name = "hdc.exe" if args.target_os == "windows" else "hdc"
    libusb_name = "libusb_shared.dll" if args.target_os == "windows" else "libusb_shared.dylib"
    ipsw_name = "ipsw.exe" if args.target_os == "windows" else "ipsw"

    hdc_src = first_existing([r / hdc_name for r in tc_roots])
    libusb_src = first_existing([r / libusb_name for r in tc_roots])
    sign_jar_src = first_existing([r / "lib/hap-sign-tool.jar" for r in tc_roots] + [r / "hap-sign-tool.jar" for r in tc_roots])
    ipsw_src = first_existing([r / ipsw_name for r in tc_roots])

    if not args.allow_missing_toolchains and (not hdc_src or not sign_jar_src):
        raise RuntimeError(
            f"Missing standalone toolchains (set --toolchain-dir or OHOS_TOOLCHAINS_DIR):\n"
            f"  {hdc_name}: {hdc_src}\n  hap-sign-tool.jar: {sign_jar_src}"
        )

    for src, dst_name, make_exec in [
        (hdc_src, hdc_name, True),
        (libusb_src, libusb_name, False),
        (sign_jar_src, "hap-sign-tool.jar", False),
        (ipsw_src, ipsw_name, True),
    ]:
        if src and src.is_file():
            dst = tc_out / dst_name
            shutil.copy2(src, dst)
            if make_exec and os.name != "nt":
                os.chmod(dst, 0o755)
            manifest["toolchains"][dst_name] = {
                "sizeBytes": dst.stat().st_size,
                "sha256": sha256_file(dst),
            }

    (out / "bundle-manifest.json").write_text(json.dumps(manifest, indent=2) + "\n", encoding="utf-8")
    print(json.dumps(manifest, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

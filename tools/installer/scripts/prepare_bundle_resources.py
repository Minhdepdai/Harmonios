#!/usr/bin/env python3
"""Prepare clean, redistributable HarmonyOS runtime packages, neutral PC-side
repacking shells, and standalone toolchains for bundling inside macOS (.app/.dmg)
and Windows (.exe/.zip) Harmonios Installer packages.

Strict distribution cleanliness guarantees (verified on every build):
- Zero Apple proprietary binaries (`dyld`, `dyld_shared_cache*`, `*.dylib`, `*.car`,
  `resources/rawfile/sysroot/*`) ever enter any distributed HAP/HSP.
- Zero leftover guest apps (`resources/rawfile/target/*`, `libhm_target_*.so`) or
  dev probes (`resources/rawfile/probes/*`, `libs/x86_64/*`) enter any HAP/HSP.
- Clear directory separation:
  * runtime/   -> installed onto the phone in Step 2:
      - harmonios-unsigned.hap   (clean launcher shell, ~1.5 MB)
      - hmruntime-unsigned.hsp   (Rust Darwin kernel + Metal2Vulkan shared runtime)
  * templates/ -> kept on PC for zero-DevEco repacking in Step 3/4 (never installed raw):
      - guest-shell-unsigned.hap    (100% neutralized empty guest shell, latest AppRunner)
      - ioscache-shell-unsigned.hsp (metadata-only HSP shell, ~160 KB, zero libhm_ioscache.so)
  * toolchains/ -> hdc (+ libusb_shared). Signing is built in hapsigner-rs, no Java / hap-sign-tool.jar
"""

from __future__ import annotations

import argparse
import hashlib
import json
import os
import platform
import shutil
import struct
import sys
import zipfile
import zlib
from pathlib import Path

STRIP_PREFIXES = (
    "resources/rawfile/target/",
    "resources/rawfile/sysroot/",
    "resources/rawfile/probes/",
    "libs/x86_64/",
)

FORBIDDEN_NAME_MARKERS = (
    "dyld_shared_cache",
    "/dyld",
    "libobjc-trampolines",
    "libhm_target_",
    "libhm_ioscache.so",
)

FORBIDDEN_EXTENSIONS = (".dylib", ".car")


def sha256_file(path: Path) -> str:
    h = hashlib.sha256()
    with path.open("rb") as f:
        for chunk in iter(lambda: f.read(1024 * 1024), b""):
            h.update(chunk)
    return h.hexdigest()


def patch_abc_bytes(abc: bytes, old_module: str, new_module: str) -> bytes:
    if len(abc) < 16 or abc[:8] != b"PANDA\x00\x00\x00":
        raise RuntimeError("Invalid Panda ets/modules.abc header")
    old_b = old_module.encode("ascii")
    new_b = new_module.encode("ascii")
    if len(old_b) != len(new_b):
        raise RuntimeError(f"Neutral module length mismatch: {len(old_b)} vs {len(new_b)}")
    count = abc.count(old_b)
    if count == 0:
        raise RuntimeError(f"Expected '{old_module}' inside ets/modules.abc")
    out = bytearray(abc.replace(old_b, new_b))
    csum = zlib.adler32(memoryview(out)[12:]) & 0xFFFFFFFF
    out[8:12] = struct.pack("<I", csum)
    return bytes(out)


def patch_load_probe_so(so_bytes: bytes, old_module: str, new_module: str) -> bytes:
    if len(so_bytes) < 64 or so_bytes[:4] != b"\x7fELF":
        raise RuntimeError("Invalid load_probe ELF header")
    old_b = old_module.encode("ascii")
    new_b = new_module.encode("ascii")
    if len(old_b) != len(new_b):
        raise RuntimeError(f"Neutral module length mismatch: {len(old_b)} vs {len(new_b)}")
    count = so_bytes.count(old_b)
    if count < 2:
        raise RuntimeError(
            f"Expected >= 2 occurrences of '{old_module}' in load_probe .so, got {count}"
        )
    return so_bytes.replace(old_b, new_b)


def rewrite_resources_index(
    res_bytes: bytes, old_module: str, new_module: str, app_label: str
) -> bytes:
    if len(res_bytes) < 152 or not res_bytes.startswith(b"RestoolV2"):
        raise RuntimeError("Unsupported resources.index format (expected RestoolV2)")
    data_off = struct.unpack_from("<I", res_bytes, 136)[0]
    if data_off + 12 > len(res_bytes) or res_bytes[data_off : data_off + 4] != b"DATA":
        raise RuntimeError("Missing DATA block in resources.index")
    data_block_size = struct.unpack_from("<I", res_bytes, data_off + 4)[0]
    entry_count = struct.unpack_from("<I", res_bytes, data_off + 8)[0]
    pool_start = data_off + data_block_size
    if data_off + 12 + entry_count * 20 > pool_start or pool_start > len(res_bytes):
        raise RuntimeError("Invalid RestoolV2 DATA bounds")

    out = bytearray(res_bytes[:pool_start])
    old_prefix = f"{old_module}/"
    new_prefix = f"{new_module}/"

    entries = []
    for i in range(entry_count):
        pos = data_off + 12 + i * 20
        rid = struct.unpack_from("<I", res_bytes, pos)[0]
        old_str_off = struct.unpack_from("<I", res_bytes, pos + 16)[0]
        slen = struct.unpack_from("<H", res_bytes, old_str_off)[0]
        s = res_bytes[old_str_off + 2 : old_str_off + 2 + slen].decode("utf-8", errors="replace")
        entries.append((pos, rid, old_str_off, s))

    entries.sort(key=lambda e: e[2])
    for pos, rid, _, val in entries:
        if (rid & 0x00FFFFFF) in (0x000005, 0x000004):
            val = app_label
        elif val.startswith(old_prefix):
            val = new_prefix + val[len(old_prefix) :]
        new_off = len(out)
        encoded = val.encode("utf-8")
        out.extend(struct.pack("<H", len(encoded)))
        out.extend(encoded)
        struct.pack_into("<I", out, pos + 16, new_off)

    struct.pack_into("<I", out, 128, len(out))
    return bytes(out)


def make_neutral_module_name(length: int) -> str:
    if length < 16 or length > 31:
        raise RuntimeError(f"Unsupported guest module name length: {length}")
    prefix = "guest_shell_"
    return prefix + ("0" * (length - len(prefix)))


def compute_payload_sha256(src: Path, module_name: str) -> str:
    """Compute the same deterministic 16-hex payload hash as Rust `read_package_build_info`."""
    keys_map = {
        "hmruntime": ("libs/arm64-v8a/libharmonios.so",),
        "harmonios": ("ets/modules.abc", "libs/arm64-v8a/libhm_load_probe.so"),
        "ioscache": ("libs/arm64-v8a/libhm_ioscache.so", "module.json"),
    }
    keys = keys_map.get(module_name, ("ets/modules.abc", "module.json"))
    h = hashlib.sha256()
    hashed_any = False
    with zipfile.ZipFile(src, "r") as zin:
        names = set(zin.namelist())
        for k in keys:
            if k in names:
                hashed_any = True
                data = zin.read(k)
                h.update(k.encode("utf-8"))
                h.update(struct.pack("<Q", len(data)))
                h.update(data)
    if not hashed_any:
        h.update(str(src).encode("utf-8"))
    return h.hexdigest()[:16]


def copy_zip_filtered(
    src: Path,
    dst: Path,
    *,
    drop_prefixes: tuple[str, ...] = STRIP_PREFIXES,
    drop_exact: set[str] | None = None,
    forbid_suffix: str | None = None,
    embed_build_meta: bool = False,
) -> dict[str, object]:
    drop_exact = drop_exact or set()
    dst.parent.mkdir(parents=True, exist_ok=True)
    meta_info: dict[str, object] = {}
    with zipfile.ZipFile(src, "r") as zin:
        mj_orig = json.loads(zin.read("module.json")) if "module.json" in zin.namelist() else None
        build_meta_obj: dict[str, object] | None = None
        if embed_build_meta and mj_orig is not None:
            mod_name = mj_orig["module"]["name"]
            vcode = int(mj_orig["app"].get("versionCode", 1000041))
            vname = str(mj_orig["app"].get("versionName", "1.0.0"))
            payload_hash = compute_payload_sha256(src, mod_name)
            build_meta_obj = {
                "module": mod_name,
                "versionCode": vcode,
                "versionName": vname,
                "payloadSha256": payload_hash,
            }
            meta_info = dict(build_meta_obj)

        with zipfile.ZipFile(dst, "w") as zout:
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
                if name == "module.json" and build_meta_obj is not None:
                    mj_out = json.loads(data)
                    existing_meta = mj_out.get("module", {}).get("metadata") or []
                    existing_meta = [
                        m for m in existing_meta if m.get("name") != "harmonios.build"
                    ]
                    existing_meta.append(
                        {
                            "name": "harmonios.build",
                            "value": json.dumps(build_meta_obj, separators=(",", ":")),
                        }
                    )
                    mj_out["module"]["metadata"] = existing_meta
                    data = json.dumps(mj_out, separators=(",", ":")).encode("utf-8")
                compress = info.compress_type
                zout.writestr(name, data, compress_type=compress)
    return meta_info


def build_neutral_guest_shell(
    guest_src: Path,
    launcher_src: Path,
    dst: Path,
) -> tuple[str, str]:
    """Produce a 100% neutral empty guest-shell-unsigned.hap with zero leaked
    app name, icon, binary, sysroot, or probes."""
    neutral_media: dict[str, bytes] = {}
    with zipfile.ZipFile(launcher_src, "r") as zlaunch:
        for media_name in (
            "resources/base/media/foreground.png",
            "resources/base/media/background.png",
            "resources/base/media/startIcon.png",
        ):
            if media_name in zlaunch.namelist():
                neutral_media[media_name] = zlaunch.read(media_name)

    with zipfile.ZipFile(guest_src, "r") as zin:
        mj = json.loads(zin.read("module.json"))
        old_module: str = mj["module"]["name"]
        neutral_module = make_neutral_module_name(len(old_module))
        neutral_ability = "Guest_00000000Ability"
        old_probe_entry = f"libs/arm64-v8a/libhm_load_probe_{old_module}.so"
        new_probe_entry = f"libs/arm64-v8a/libhm_load_probe_{neutral_module}.so"

        dst.parent.mkdir(parents=True, exist_ok=True)
        with zipfile.ZipFile(dst, "w") as zout:
            for info in zin.infolist():
                name = info.filename
                if info.is_dir():
                    continue
                if any(name.startswith(p) for p in STRIP_PREFIXES):
                    continue
                if name == "ets/sourceMaps.map":
                    continue
                if name.startswith("libs/arm64-v8a/libhm_target_") and name.endswith(".so"):
                    continue

                raw = zin.read(name)

                if name == "ets/modules.abc":
                    if old_module != neutral_module:
                        raw = patch_abc_bytes(raw, old_module, neutral_module)
                    zout.writestr(name, raw, compress_type=zipfile.ZIP_STORED)
                elif name == old_probe_entry:
                    if old_module != neutral_module:
                        raw = patch_load_probe_so(raw, old_module, neutral_module)
                    zout.writestr(new_probe_entry, raw, compress_type=zipfile.ZIP_STORED)
                elif name == "module.json":
                    mj_out = json.loads(raw)
                    mj_out["module"]["name"] = neutral_module
                    mj_out["module"]["packageName"] = neutral_module
                    mj_out["module"]["mainElement"] = neutral_ability
                    abilities = mj_out["module"].get("abilities") or []
                    if abilities:
                        abilities[0]["name"] = neutral_ability
                        # Strip source-app custom URL schemes / file-association skills
                        abilities[0]["skills"] = [
                            {
                                "entities": ["entity.system.home"],
                                "actions": ["ohos.want.action.home"],
                            }
                        ]
                    meta_val = json.dumps(
                        {
                            "abilityName": neutral_ability,
                            "bundleId": "org.harmonios.guest.shell",
                            "moduleName": neutral_module,
                            "name": "Harmonios Guest Shell",
                            "version": "1.0",
                        },
                        separators=(",", ":"),
                    )
                    mj_out["module"]["metadata"] = [
                        {"name": "harmonios.guest", "value": meta_val}
                    ]
                    zout.writestr(
                        name,
                        json.dumps(mj_out, separators=(",", ":")).encode("utf-8"),
                        compress_type=info.compress_type,
                    )
                elif name == "pack.info":
                    pi = json.loads(raw)
                    mods = pi.get("summary", {}).get("modules") or []
                    if mods:
                        mods[0]["mainAbility"] = neutral_ability
                        if "distro" in mods[0]:
                            mods[0]["distro"]["moduleName"] = neutral_module
                        abs_list = mods[0].get("abilities") or []
                        if abs_list:
                            abs_list[0]["name"] = neutral_ability
                    pkgs = pi.get("packages") or []
                    if pkgs:
                        pkgs[0]["name"] = f"{neutral_module}-default"
                    zout.writestr(
                        name,
                        json.dumps(pi, separators=(",", ":")).encode("utf-8"),
                        compress_type=zipfile.ZIP_DEFLATED,
                    )
                elif name == "pkgContextInfo.json":
                    text = raw.decode("utf-8").replace(old_module, neutral_module)
                    zout.writestr(name, text.encode("utf-8"), compress_type=zipfile.ZIP_DEFLATED)
                elif name == "resources.index":
                    raw = rewrite_resources_index(
                        raw, old_module, neutral_module, "Harmonios Guest"
                    )
                    zout.writestr(name, raw, compress_type=zipfile.ZIP_STORED)
                elif name in neutral_media:
                    zout.writestr(name, neutral_media[name], compress_type=zipfile.ZIP_STORED)
                else:
                    zout.writestr(name, raw, compress_type=info.compress_type)

    return old_module, neutral_module


def audit_package_cleanliness(
    pkg_path: Path,
    *,
    allow_libharmonios: bool = False,
    forbid_substrings: tuple[str, ...] = (),
) -> None:
    """Fail the build immediately if any forbidden Apple/guest/x86/debug artifact leaked."""
    with zipfile.ZipFile(pkg_path, "r") as z:
        for info in z.infolist():
            name = info.filename
            low = name.lower()
            for pref in STRIP_PREFIXES:
                if name.startswith(pref):
                    raise RuntimeError(f"AUDIT FAILED: {pkg_path.name} contains forbidden prefix {name}")
            for marker in FORBIDDEN_NAME_MARKERS:
                if marker in low:
                    raise RuntimeError(f"AUDIT FAILED: {pkg_path.name} contains forbidden entry {name}")
            if low.endswith(FORBIDDEN_EXTENSIONS):
                raise RuntimeError(f"AUDIT FAILED: {pkg_path.name} contains Apple asset/binary {name}")
            if not allow_libharmonios and name.endswith("libharmonios.so"):
                raise RuntimeError(f"AUDIT FAILED: {pkg_path.name} must not bundle libharmonios.so")
            if name == "ets/sourceMaps.map":
                raise RuntimeError(f"AUDIT FAILED: {pkg_path.name} contains debug sourceMaps.map")
            for sub in forbid_substrings:
                if sub and sub.lower() in low:
                    raise RuntimeError(
                        f"AUDIT FAILED: {pkg_path.name} leaked source guest identifier '{sub}' in {name}"
                    )

        if forbid_substrings:
            for check_name in z.namelist():
                if check_name.endswith((".json", ".info", ".index", ".abc", ".so")):
                    blob = z.read(check_name).lower()
                    for sub in forbid_substrings:
                        if sub and sub.lower().encode("ascii") in blob:
                            raise RuntimeError(
                                f"AUDIT FAILED: {pkg_path.name}:{check_name} leaked '{sub}'"
                            )


def first_existing(candidates: list[Path]) -> Path | None:
    for p in candidates:
        if p.is_file():
            return p
    return None


def find_newest_guest_source(root: Path) -> Path | None:
    """Select the newest built guest HAP (latest AppRunner.ets bytecode) to neutralize."""
    candidates: list[Path] = []
    apps_dir = root / "apps"
    if apps_dir.is_dir():
        for child in apps_dir.iterdir():
            if not child.is_dir() or not child.name.startswith("guest_"):
                continue
            if not (16 <= len(child.name) <= 31):
                continue
            for suffix in ("-default-unsigned.hap", "-default-signed.hap"):
                cand = child / "build/default/outputs/default" / f"{child.name}{suffix}"
                if cand.is_file():
                    candidates.append(cand)
                    break
    if not candidates:
        return None
    candidates.sort(key=lambda p: p.stat().st_mtime, reverse=True)
    return candidates[0]


def main() -> int:
    parser = argparse.ArgumentParser(
        description="Stage clean runtime HAP/HSP, neutral PC repacking shells, and toolchains"
    )
    parser.add_argument("--root", type=Path, default=Path(__file__).resolve().parents[3])
    parser.add_argument("--out", type=Path, required=True, help="Output resources directory")
    parser.add_argument(
        "--target-os",
        choices=("macos", "windows", "linux"),
        default="macos" if sys.platform == "darwin" else ("windows" if os.name == "nt" else "linux"),
    )
    parser.add_argument("--runtime-dir", type=Path, default=None, help="Optional prebuilt runtime/templates dir")
    parser.add_argument("--toolchain-dir", type=Path, default=None, help="Optional DevEco/OHOS toolchains dir")
    parser.add_argument("--allow-missing-toolchains", action="store_true")
    args = parser.parse_args()

    root: Path = args.root.resolve()
    out: Path = args.out.resolve()
    rt_out = out / "runtime"
    tmpl_out = out / "templates"
    tc_out = out / "toolchains"
    rt_out.mkdir(parents=True, exist_ok=True)
    tmpl_out.mkdir(parents=True, exist_ok=True)
    tc_out.mkdir(parents=True, exist_ok=True)

    manifest: dict[str, object] = {
        "targetOs": args.target_os,
        "hostPlatform": platform.platform(),
        "runtime": {},
        "templates": {},
        "toolchains": {},
    }

    # 1. Phone runtime packages (installed in Step 2)
    rt_dir = args.runtime_dir
    rt_sub_dirs = (
        [rt_dir, rt_dir / "runtime", rt_dir / "templates", rt_dir.parent / "runtime", rt_dir.parent / "templates"]
        if rt_dir
        else []
    )
    cache_tmpl = root / "tools/installer/.cache/templates"
    launcher_src = first_existing(
        [d / "harmonios-unsigned.hap" for d in rt_sub_dirs]
        + [
            root / "harmonios/build/default/outputs/default/harmonios-default-unsigned.hap",
            root / "harmonios/build/default/outputs/default/harmonios-default-signed.hap",
        ]
    )
    runtime_src = first_existing(
        [d / "hmruntime-unsigned.hsp" for d in rt_sub_dirs]
        + [
            root / "hmruntime/build/default/outputs/default/hmruntime-default-unsigned.hsp",
            root / "hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp",
        ]
    )
    ioscache_src = first_existing(
        [d / "ioscache-shell-unsigned.hsp" for d in rt_sub_dirs]
        + [d / "ioscache-template-unsigned.hsp" for d in rt_sub_dirs]
        + [
            root / "ioscache/build/default/outputs/default/ioscache-default-unsigned.hsp",
            root / "ioscache/build/default/outputs/default/ioscache-default-signed.hsp",
            cache_tmpl / "ioscache-shell-unsigned.hsp",
        ]
    )
    guest_src = (
        first_existing(
            [d / "guest-shell-unsigned.hap" for d in rt_sub_dirs]
            + [d / "guest-template-unsigned.hap" for d in rt_sub_dirs]
        )
        or find_newest_guest_source(root)
        or first_existing([cache_tmpl / "guest-shell-unsigned.hap"])
    )

    if not launcher_src or not runtime_src or not guest_src or not ioscache_src:
        raise RuntimeError(
            f"Missing required HarmonyOS runtime HAP/HSP build outputs:\n"
            f"  launcher: {launcher_src}\n  hmruntime: {runtime_src}\n  guest shell source: {guest_src}\n  ioscache shell source: {ioscache_src}"
        )

    launcher_dst = rt_out / "harmonios-unsigned.hap"
    launcher_meta = copy_zip_filtered(
        launcher_src,
        launcher_dst,
        drop_prefixes=STRIP_PREFIXES,
        drop_exact={"ets/sourceMaps.map"},
        forbid_suffix="libharmonios.so",
        embed_build_meta=True,
    )
    audit_package_cleanliness(launcher_dst, allow_libharmonios=False)

    runtime_dst = rt_out / "hmruntime-unsigned.hsp"
    runtime_meta = copy_zip_filtered(
        runtime_src,
        runtime_dst,
        drop_prefixes=STRIP_PREFIXES,
        drop_exact={"ets/sourceMaps.map"},
        embed_build_meta=True,
    )
    audit_package_cleanliness(runtime_dst, allow_libharmonios=True)

    # 2. PC-side neutral repacking shells (never installed raw to phone)
    guest_dst = tmpl_out / "guest-shell-unsigned.hap"
    old_guest_module, neutral_guest_module = build_neutral_guest_shell(
        guest_src, launcher_src, guest_dst
    )
    leaked_tokens = []
    if old_guest_module != neutral_guest_module:
        leaked_tokens.append(old_guest_module)
        # Also forbid the middle slug (e.g. "filza", "packing_list")
        parts = old_guest_module.split("_")
        if len(parts) >= 3:
            slug = "_".join(parts[1:-1])
            if len(slug) >= 4 and slug != "shell":
                leaked_tokens.append(slug)
    audit_package_cleanliness(
        guest_dst,
        allow_libharmonios=False,
        forbid_substrings=tuple(leaked_tokens),
    )

    if ioscache_src:
        ioscache_dst = tmpl_out / "ioscache-shell-unsigned.hsp"
        copy_zip_filtered(
            ioscache_src,
            ioscache_dst,
            drop_prefixes=STRIP_PREFIXES,
            drop_exact={"libs/arm64-v8a/libhm_ioscache.so", "ets/sourceMaps.map"},
        )
        audit_package_cleanliness(ioscache_dst, allow_libharmonios=False)

    # Refresh neutral template shell caches only (runtime HAP/HSP are always built fresh).
    cache_tmpl.mkdir(parents=True, exist_ok=True)
    for src_p, dst_p in [
        (guest_dst, cache_tmpl / "guest-shell-unsigned.hap"),
        (tmpl_out / "ioscache-shell-unsigned.hsp", cache_tmpl / "ioscache-shell-unsigned.hsp"),
    ]:
        if src_p.is_file() and src_p.resolve() != dst_p.resolve():
            shutil.copy2(src_p, dst_p)

    runtime_meta_by_name = {
        "harmonios-unsigned.hap": launcher_meta,
        "hmruntime-unsigned.hsp": runtime_meta,
    }
    for p in sorted(rt_out.iterdir()):
        if p.is_file():
            entry_rt: dict[str, object] = {
                "role": "phone-base-runtime",
                "sizeBytes": p.stat().st_size,
                "sha256": sha256_file(p),
            }
            if m := runtime_meta_by_name.get(p.name):
                entry_rt.update(m)
            manifest["runtime"][p.name] = entry_rt

    for p in sorted(tmpl_out.iterdir()):
        if p.is_file():
            entry: dict[str, object] = {
                "role": "pc-repack-shell",
                "sizeBytes": p.stat().st_size,
                "sha256": sha256_file(p),
            }
            if p.name == "guest-shell-unsigned.hap":
                entry["neutralModule"] = neutral_guest_module
            manifest["templates"][p.name] = entry

    # 3. Standalone toolchains (hdc + libusb + optional ipsw). No hap-sign-tool.jar:
    #    signing is built into the installer, so users never need Java.
    tc_roots: list[Path] = []
    if args.toolchain_dir:
        tc_roots.append(args.toolchain_dir)
    if env_tc := os.environ.get("OHOS_TOOLCHAINS_DIR"):
        tc_roots.append(Path(env_tc))
    if args.target_os == "macos":
        tc_roots.append(
            Path("/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains")
        )
    elif args.target_os == "windows":
        tc_roots.extend(
            [
                Path(r"C:\Program Files\Huawei\DevEco Studio\sdk\default\openharmony\toolchains"),
                Path(os.environ.get("LOCALAPPDATA", "")) / "Huawei/Sdk/openharmony/toolchains",
            ]
        )
    tc_roots.append(root / "artifacts/tools")

    hdc_name = "hdc.exe" if args.target_os == "windows" else "hdc"
    libusb_name = "libusb_shared.dll" if args.target_os == "windows" else "libusb_shared.dylib"
    ipsw_name = "ipsw.exe" if args.target_os == "windows" else "ipsw"

    hdc_src = first_existing([r / hdc_name for r in tc_roots])
    libusb_src = first_existing([r / libusb_name for r in tc_roots])
    ipsw_src = first_existing([r / ipsw_name for r in tc_roots])

    if not args.allow_missing_toolchains and not hdc_src:
        raise RuntimeError(
            f"Missing standalone toolchains (set --toolchain-dir or OHOS_TOOLCHAINS_DIR):\n"
            f"  {hdc_name}: {hdc_src}"
        )

    for src, dst_name, make_exec in [
        (hdc_src, hdc_name, True),
        (libusb_src, libusb_name, False),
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

    (out / "bundle-manifest.json").write_text(
        json.dumps(manifest, indent=2) + "\n", encoding="utf-8"
    )
    print(json.dumps(manifest, indent=2))
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

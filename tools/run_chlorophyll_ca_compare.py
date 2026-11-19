#!/usr/bin/env python3
"""Capture identical upstream CA scenes through Apple Metal and Harmonios.

This is a diagnostic capture, not a full app/Glass/performance acceptance test.
Reuses the existing host Cargo target; never installs or restarts a phone app.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--backend", choices=["native", "facade", "both"], default="both")
    parser.add_argument("--scene", type=int, choices=range(7), help="isolate one original upstream scene")
    parser.add_argument("--trace-descriptors", action="store_true", help="trace facade descriptors in this host process only")
    parser.add_argument("--direct-render", action="store_true", help="isolate the facade using the upstream one-shot CARenderer call sequence")
    parser.add_argument("--explicit-context", action="store_true", help="bind an explicit CAContext in the one-shot reference path")
    parser.add_argument("--keep-binaries", action="store_true", help="retain host probe executables for debugger use")
    args = parser.parse_args()
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        parser.error("9 GiB free required, including 8 GiB reserve")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    commands = []
    environment = os.environ.copy()
    environment["CARGO_PROFILE_DEV_DEBUG"] = "0"
    environment["CARGO_TARGET_DIR"] = str(ROOT / "artifacts/host-tools-target")
    environment.setdefault("CARGO_INCREMENTAL", "0")
    for key in ["HM_CA_TRACE_DESCRIPTOR", "HM_CA_DIRECT_RENDER", "HM_CA_EXPLICIT_CONTEXT"]:
        environment.pop(key, None)
    if args.trace_descriptors:
        environment["HM_CA_TRACE_DESCRIPTOR"] = "1"
    if args.direct_render:
        environment["HM_CA_DIRECT_RENDER"] = "1"
    if args.explicit_context:
        environment["HM_CA_EXPLICIT_CONTEXT"] = "1"
    environment.setdefault("XDG_CACHE_HOME", "/tmp/harmonios-mac-cache")
    environment.setdefault("VK_ICD_FILENAMES", "/opt/homebrew/etc/vulkan/icd.d/MoltenVK_icd.json")
    environment["PATH"] = "/opt/homebrew/opt/llvm/bin:" + environment["PATH"]
    sources = ["tools/run_chlorophyll_ca_compare.py", "tests/chlorophyll_ca_compare.mm", "tests/vendor/chlorophyll/bgmtl_carenderer_probe.m",
               "native/graphics/ca_renderer_probe.cpp", "native/platform/execution_probe/session_state.cpp",
               "native/graphics/ca_renderer_state.h", "runtime/src/metal_objc.rs", "tests/ca_renderer_mac_host.cpp"]
    manifest = {"sourceSHA256": {p: hashlib.sha256((ROOT / p).read_bytes()).hexdigest() for p in sources},
                "upstream": json.loads((ROOT / "tests/vendor/chlorophyll/source-manifest.json").read_text()),
                "commands": commands, "fullAppAcceptance": False, "fullGlassAcceptance": False,
                "performanceAcceptance": False, "phoneModified": False}
    manifest["baseCommit"] = subprocess.check_output(["git", "rev-parse", "HEAD"], cwd=ROOT, text=True).strip()
    manifest["metal2vulkanCommit"] = subprocess.check_output(
        ["git", "rev-parse", "HEAD"], cwd=ROOT / "external_refs/metal2vulkan", text=True).strip()
    manifest["environment"] = {k: environment[k] for k in
        ["CARGO_TARGET_DIR", "CARGO_PROFILE_DEV_DEBUG", "CARGO_INCREMENTAL", "XDG_CACHE_HOME", "VK_ICD_FILENAMES"]}
    manifest["descriptorTrace"] = args.trace_descriptors
    manifest["directCARenderer"] = args.direct_render
    manifest["explicitContext"] = args.explicit_context
    manifest["keepBinaries"] = args.keep_binaries

    def run(command, label):
        record = {"argv": [str(x) for x in command], "log": label + ".log"}
        commands.append(record)
        # Persist the running command first; an interrupted observation must not trigger a restart.
        (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        print(label, flush=True)
        with (output / record["log"]).open("w") as log:
            result = subprocess.run(command, cwd=ROOT, env=environment, stdout=log, stderr=subprocess.STDOUT)
        record["exitCode"] = result.returncode
        (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
        return result.returncode == 0

    frameworks = ["-framework", "Foundation", "-framework", "Metal", "-framework", "QuartzCore",
                  "-framework", "CoreGraphics", "-framework", "CoreText"]
    compiler = ["xcrun", "clang++", "-std=c++17", "-Wno-deprecated-declarations", "-Wno-unused-function"]
    backends = ["native", "facade"] if args.backend == "both" else [args.backend]
    for backend in backends:
        if backend == "facade" and not run(["cargo", "build", "--manifest-path", "runtime/Cargo.toml", "--lib"], "runtime-build"):
            return 1
        extra = [] if backend == "native" else ["-DHM_CA_HOST_NO_MAIN", "-DHM_CHLOROPHYLL_FACADE",
            "native/graphics/ca_renderer_probe.cpp", "native/platform/execution_probe/session_state.cpp",
            "tests/ca_renderer_mac_host.cpp", str(ROOT / "artifacts/host-tools-target/debug/libharmonios_runtime.a")]
        if backend == "facade" and args.trace_descriptors:
            extra += ["-DHM_CA_CONSTANT_AUDIT"]
        binary = output / (backend + "-probe")
        if not run(compiler + extra + ["tests/chlorophyll_ca_compare.mm"] + frameworks + ["-ldl", "-lpthread", "-o", str(binary)], backend + "-build"):
            return 1
        selected = [] if args.scene is None else [str(args.scene)]
        if not run([str(binary), str(output / backend)] + selected, backend + "-capture"):
            return 1
        manifest.setdefault("binarySHA256", {})[backend] = hashlib.sha256(binary.read_bytes()).hexdigest()
        if not args.keep_binaries:
            binary.unlink()
        (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    if args.backend == "both":
        rows = []
        for n in (range(7) if args.scene is None else [args.scene]):
            a = output / "native" / f"scene{n}.ppm"
            b = output / "facade" / f"scene{n}.ppm"
            if not a.exists() or not b.exists():
                rows.append({"scene": n, "status": "missing-capture"})
                continue
            header = b"P6\n256 256\n255\n"
            first, second = a.read_bytes(), b.read_bytes()
            assert first.startswith(header) and second.startswith(header)
            first, second = first[len(header):], second[len(header):]
            assert len(first) == len(second) == 256 * 256 * 3
            diffs = [abs(x - y) for x, y in zip(first, second)]
            rows.append({"scene": n, "status": "compared", "maxChannelDifference": max(diffs),
                         "meanChannelDifference": sum(diffs) / len(diffs),
                         "differentPixels": sum(any(diffs[i:i+3]) for i in range(0, len(diffs), 3))})
        (output / "comparison.json").write_text(json.dumps({"scenes": rows,
            "note": "Raw RGB differences; no automatic correctness tolerance or Glass acceptance."}, indent=2) + "\n")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

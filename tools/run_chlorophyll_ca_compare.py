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
PPM_HEADER = b"P6\n256 256\n255\n"


def read_rgb(path):
    data = path.read_bytes()
    if not data.startswith(PPM_HEADER) or len(data) != len(PPM_HEADER) + 256 * 256 * 3:
        raise ValueError(f"unexpected capture format: {path}")
    return data[len(PPM_HEADER):]


def rounded_clip_pixels(rgb):
    def pixel(x, y):
        offset = (y * 256 + x) * 3
        return list(rgb[offset:offset + 3])

    # Sample well away from the antialiased edge and require real interior fill.
    corners = [pixel(x, y) for x, y in [(50, 98), (205, 98), (50, 157), (205, 157)]]
    interior = [pixel(x, y) for x, y in [(55, 128), (128, 102), (128, 128), (200, 128), (128, 153)]]
    outside = [pixel(x, y) for x, y in [(47, 128), (208, 128), (128, 95), (128, 160)]]
    # Scene 7 is a 160 x 64 capsule with radius 32. Ignore a two-pixel
    # band around its analytic boundary so AA and quantization can differ.
    # Checking the whole interior catches over-clipping between the probes.
    underfill = bleed = 0
    for y in range(256):
        for x in range(256):
            dx = max(80 - (x + 0.5), 0, (x + 0.5) - 176)
            dy = y + 0.5 - 128
            distance_sq = dx * dx + dy * dy
            r, g, b = pixel(x, y)
            if distance_sq < 30 * 30 and (g < 230 or r > 8 or b > 8):
                underfill += 1
            if distance_sq > 34 * 34 and max(r, g, b) > 8:
                bleed += 1
    return {"corners": corners, "interior": interior, "outside": outside,
            "underfilledPixels": underfill, "bleedingPixels": bleed,
            "passed": not underfill and not bleed and all(max(p) <= 8 for p in corners + outside)
            and all(g >= 230 and r <= 8 and b <= 8 for r, g, b in interior)}


def intermediate_alpha(path):
    data = path.read_bytes()
    if len(data) != 128 * 128 * 4:
        raise ValueError(f"unexpected intermediate capture size: {path}")
    # QuartzCore only draws into the top-left 68 x 68 with DontCare load.
    alpha = [data[(y * 128 + x) * 4 + 3] for y in range(68) for x in range(68)]
    return {"transparent": alpha.count(0), "opaque": alpha.count(255),
            "partial": sum(0 < value < 255 for value in alpha)}


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    parser.add_argument("--backend", choices=["native", "facade", "both"], default="both")
    parser.add_argument("--scene", type=int, choices=range(9), help="isolate an upstream scene, rounded clip (7), or shape mask (8)")
    parser.add_argument("--trace-descriptors", action="store_true", help="trace Metal descriptors in the host probes")
    parser.add_argument("--trace-draws", action="store_true", help="trace pass, pipeline, and bounded draw inputs")
    parser.add_argument("--capture-intermediate", action="store_true", help="read back the offscreen target from scene 7")
    parser.add_argument("--skip-corner-draw", action="store_true", help="omit the last indexed draw in scene 7's single-attachment route")
    parser.add_argument("--direct-render", action="store_true", help="isolate the facade using the upstream one-shot CARenderer call sequence")
    parser.add_argument("--explicit-context", action="store_true", help="bind an explicit CAContext in the one-shot reference path")
    parser.add_argument("--keep-binaries", action="store_true", help="retain host probe executables for debugger use")
    parser.add_argument("--apple-specialization", action="store_true", help="host diagnostic: import Apple's specialized AIR, keeping the Vulkan backend")
    parser.add_argument("--specialization-library", type=Path, help="use a local metallib for Apple specialization")
    parser.add_argument("--dump-specialized-air", action="store_true", help="retain small host probe shader inputs for disassembly")
    parser.add_argument("--disable-native-raster-order", action="store_true", help="test the native CA path without advertised raster order groups")
    parser.add_argument("--device-feature-profile", type=int, choices=range(9),
                        help="override the device profile only in the host diagnostic")
    parser.add_argument("--apple-family-limit", type=int, choices=range(1000, 1010),
                        help="cap advertised Apple GPU families in the host diagnostic")
    parser.add_argument("--disable-programmable-blending", action="store_true",
                        help="disable the programmable blending query in the host diagnostic")
    parser.add_argument("--color-attachment-limit", type=int, choices=range(9),
                        help="override maxColorAttachments in the host diagnostic")
    parser.add_argument("--disable-memoryless-targets", action="store_true",
                        help="disable the memoryless render target query in the host diagnostic")
    parser.add_argument("--enable-memoryless-targets", action="store_true",
                        help="enable the memoryless render target query in the host diagnostic")
    parser.add_argument("--require-rounded-clip", action="store_true",
                        help="fail unless the rounded bounds fixture (scene 7) clips its corners")
    args = parser.parse_args()
    if args.enable_memoryless_targets and args.disable_memoryless_targets:
        parser.error("choose at most one memoryless target override")
    if args.require_rounded_clip and args.scene != 7:
        parser.error("--require-rounded-clip needs --scene 7")
    if args.capture_intermediate and (args.scene != 7 or not args.disable_memoryless_targets):
        parser.error("--capture-intermediate needs --scene 7 --disable-memoryless-targets")
    if args.skip_corner_draw and (args.scene != 7 or not args.disable_memoryless_targets):
        parser.error("--skip-corner-draw needs --scene 7 --disable-memoryless-targets")
    if args.dump_specialized_air and (args.scene is None or (args.backend != "native" and not args.apple_specialization)):
        parser.error("--dump-specialized-air needs one scene, and --apple-specialization when capturing the facade")
    if args.specialization_library and (not args.apple_specialization or args.backend == "native" or not args.specialization_library.is_file()):
        parser.error("--specialization-library needs a local file, --apple-specialization, and a facade capture")
    if os.getenv("HM_CA_WARM_RENDER") and (args.scene != 7 or args.backend != "facade" or args.direct_render or args.skip_corner_draw):
        parser.error("HM_CA_WARM_RENDER needs the reusable facade renderer in scene 7")
    if os.getenv("HM_CA_CORNER_BLEND_AIR") and (args.scene != 7 or args.backend == "native" or not args.apple_specialization):
        parser.error("HM_CA_CORNER_BLEND_AIR needs scene 7, a facade capture, and --apple-specialization")
    if os.getenv("HM_CA_TRANSPARENT_CLIP") and (args.scene != 7 or args.require_rounded_clip):
        parser.error("HM_CA_TRANSPARENT_CLIP needs scene 7 without the opaque pixel gate")
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        parser.error("9 GiB free required, including 8 GiB reserve")
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    commands = []
    environment = os.environ.copy()
    environment["CARGO_PROFILE_DEV_DEBUG"] = "0"
    environment["CARGO_TARGET_DIR"] = str(ROOT / "artifacts/host-tools-target")
    environment.setdefault("CARGO_INCREMENTAL", "0")
    for key in ["HM_CA_TRACE_DESCRIPTOR", "HM_CA_DIRECT_RENDER", "HM_CA_EXPLICIT_CONTEXT", "HM_CA_APPLE_SPECIALIZATION", "HM_CA_NATIVE_NO_RASTER_ORDER", "HM_CA_DEVICE_FEATURE_PROFILE", "HM_CA_APPLE_FAMILY_LIMIT", "HM_CA_NO_PROGRAMMABLE_BLEND", "HM_CA_COLOR_ATTACHMENT_LIMIT", "HM_CA_MEMORYLESS_TARGETS"]:
        environment.pop(key, None)
    environment.pop("HM_CA_TRACE_DRAWS", None)
    environment.pop("HM_CA_CAPTURE_INTERMEDIATE", None)
    environment.pop("HM_CA_SKIP_CORNER_DRAW", None)
    environment.pop("HM_CA_DUMP_SPECIALIZED_AIR", None)
    environment.pop("HM_CA_SPECIALIZATION_LIBRARY", None)
    if args.specialization_library:
        environment["HM_CA_SPECIALIZATION_LIBRARY"] = str(args.specialization_library.resolve())
    if args.skip_corner_draw:
        environment["HM_CA_SKIP_CORNER_DRAW"] = "1"
    if (args.trace_descriptors or args.trace_draws or args.skip_corner_draw or args.capture_intermediate
            or args.dump_specialized_air or args.apple_family_limit is not None):
        environment["HM_CA_TRACE_DESCRIPTOR"] = "1"
    if args.trace_draws or args.skip_corner_draw:
        environment["HM_CA_TRACE_DRAWS"] = "1"
    if args.capture_intermediate:
        environment["HM_CA_CAPTURE_INTERMEDIATE"] = "1"
    if args.direct_render:
        environment["HM_CA_DIRECT_RENDER"] = "1"
    if args.explicit_context:
        environment["HM_CA_EXPLICIT_CONTEXT"] = "1"
    if args.apple_specialization:
        environment["HM_CA_APPLE_SPECIALIZATION"] = "1"
    if args.disable_native_raster_order:
        environment["HM_CA_NATIVE_NO_RASTER_ORDER"] = "1"
    if args.device_feature_profile is not None:
        environment["HM_CA_DEVICE_FEATURE_PROFILE"] = str(args.device_feature_profile)
    if args.apple_family_limit is not None:
        environment["HM_CA_APPLE_FAMILY_LIMIT"] = str(args.apple_family_limit)
    if args.disable_programmable_blending:
        environment["HM_CA_NO_PROGRAMMABLE_BLEND"] = "1"
    if args.color_attachment_limit is not None:
        environment["HM_CA_COLOR_ATTACHMENT_LIMIT"] = str(args.color_attachment_limit)
    if args.enable_memoryless_targets or args.disable_memoryless_targets:
        environment["HM_CA_MEMORYLESS_TARGETS"] = "1" if args.enable_memoryless_targets else "0"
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
    manifest["quartzCoreShaderOverrides"] = {key: environment[key] for key in
        ("CA_DISABLE_GENERIC_SHADERS", "CA_FORCE_GENERIC_SHADERS", "CA_DISABLE_INPLACE_SHADERS") if key in environment}
    manifest["descriptorTrace"] = "HM_CA_TRACE_DESCRIPTOR" in environment
    manifest["drawTrace"] = "HM_CA_TRACE_DRAWS" in environment
    manifest["skipCornerDraw"] = args.skip_corner_draw
    manifest["captureIntermediate"] = args.capture_intermediate
    manifest["opaqueClearProbe"] = "HM_CA_PROBE_OPAQUE_CLEAR" in environment
    manifest["warmRenderProbe"] = "HM_CA_WARM_RENDER" in environment
    manifest["transparentClipProbe"] = "HM_CA_TRANSPARENT_CLIP" in environment
    if "HM_CA_CORNER_BLEND_AIR" in environment:
        corner_air = Path(environment["HM_CA_CORNER_BLEND_AIR"])
        manifest["cornerAIR"] = {"path": str(corner_air), "sha256": hashlib.sha256(corner_air.read_bytes()).hexdigest(),
                                 "showWeight": "HM_CA_SHOW_CORNER_WEIGHT" in environment}
    manifest["directCARenderer"] = args.direct_render
    manifest["explicitContext"] = args.explicit_context
    manifest["keepBinaries"] = args.keep_binaries
    manifest["appleFunctionSpecialization"] = args.apple_specialization
    if args.specialization_library:
        manifest["specializationLibrary"] = {"path": environment["HM_CA_SPECIALIZATION_LIBRARY"],
                                             "sha256": hashlib.sha256(args.specialization_library.read_bytes()).hexdigest()}
    manifest["dumpSpecializedAir"] = args.dump_specialized_air
    manifest["nativeRasterOrderDisabled"] = args.disable_native_raster_order
    manifest["deviceFeatureProfileOverride"] = args.device_feature_profile
    manifest["appleFamilyLimit"] = args.apple_family_limit
    manifest["programmableBlendingDisabled"] = args.disable_programmable_blending
    manifest["colorAttachmentLimit"] = args.color_attachment_limit
    manifest["memorylessTargetsDisabled"] = args.disable_memoryless_targets
    manifest["memorylessTargetsEnabled"] = args.enable_memoryless_targets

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
        if args.dump_specialized_air:
            dump_dir = output / (backend + "-air")
            dump_dir.mkdir()
            environment["HM_CA_DUMP_SPECIALIZED_AIR"] = str(dump_dir)
        if backend == "facade" and not run(["cargo", "build", "--manifest-path", "runtime/Cargo.toml", "--lib"], "runtime-build"):
            return 1
        extra = [] if backend == "native" else ["-DHM_CA_HOST_NO_MAIN", "-DHM_CHLOROPHYLL_FACADE",
            "-DHM_CA_APPLE_SPECIALIZATION_PROBE",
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
        if args.skip_corner_draw and (output / (backend + "-capture.log")).read_text().count("DRAW skipped pass=3 draw=2\n") != 1:
            parser.error(f"{backend}: expected to skip exactly one draw")
        manifest.setdefault("binarySHA256", {})[backend] = hashlib.sha256(binary.read_bytes()).hexdigest()
        if not args.keep_binaries:
            binary.unlink()
        (output / "manifest.json").write_text(json.dumps(manifest, indent=2) + "\n")
    if args.backend == "both":
        rows = []
        for n in (range(9) if args.scene is None else [args.scene]):
            a = output / "native" / f"scene{n}.ppm"
            b = output / "facade" / f"scene{n}.ppm"
            if not a.exists() or not b.exists():
                rows.append({"scene": n, "status": "missing-capture"})
                continue
            first, second = read_rgb(a), read_rgb(b)
            diffs = [abs(x - y) for x, y in zip(first, second)]
            rows.append({"scene": n, "status": "compared", "maxChannelDifference": max(diffs),
                         "meanChannelDifference": sum(diffs) / len(diffs),
                         "differentPixels": sum(any(diffs[i:i+3]) for i in range(0, len(diffs), 3))})
        (output / "comparison.json").write_text(json.dumps({"scenes": rows,
            "note": "Raw RGB differences; no automatic correctness tolerance or Glass acceptance."}, indent=2) + "\n")
    if args.capture_intermediate:
        evidence = {backend: intermediate_alpha(output / backend / "scene7-intermediate.bgra")
                    for backend in backends}
        if "facade" in evidence:
            gpu = output / "facade" / "scene7-intermediate.bgra"
            cpu = gpu.with_name("scene7-intermediate-cpu.bgra")
            evidence["facade"]["cpuMatchesBlit"] = cpu.read_bytes() == gpu.read_bytes()
        (output / "intermediate-alpha.json").write_text(json.dumps(evidence, indent=2) + "\n")
    if manifest["transparentClipProbe"] and args.backend == "both":
        native, facade = [(output / backend / "scene7.bgra").read_bytes() for backend in backends]
        if len(native) != len(facade) or len(native) != 256 * 256 * 4:
            raise ValueError("unexpected transparent capture dimensions")
        errors = [max(abs(a - b) for a, b in zip(native[i::4], facade[i::4])) for i in range(4)]
        # Require distinct interior and background alpha to reject blank references.
        alpha = {key: [int(image[(y * 256 + x) * 4 + 3]) for x, y in [(0, 0), (128, 128)]]
                 for key, image in zip(backends, (native, facade))}
        passed = not any(errors) and all(0 < low < high < 255 for low, high in alpha.values())
        (output / "transparent-clip-verdict.json").write_text(json.dumps(
            {"maxBGRAError": errors, "backgroundAndInteriorAlpha": alpha, "passed": passed}, indent=2) + "\n")
        return 0 if passed else 1
    if args.require_rounded_clip:
        evidence = {backend: rounded_clip_pixels(read_rgb(output / backend / "scene7.ppm"))
                    for backend in backends}
        (output / "rounded-clip-verdict.json").write_text(json.dumps(evidence, indent=2) + "\n")
        all_frames_passed = True
        if manifest["warmRenderProbe"]:
            frames = [rounded_clip_pixels(read_rgb(output / "facade" / f"warm-frame-{i}.ppm"))
                      for i in range(1, 4)]
            (output / "rounded-clip-frame-verdicts.json").write_text(json.dumps(frames, indent=2) + "\n")
            all_frames_passed = all(row["passed"] for row in frames)
        return 0 if all_frames_passed and all(row["passed"] for row in evidence.values()) else 1
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

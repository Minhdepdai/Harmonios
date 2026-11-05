#!/usr/bin/env python3
"""Compile once per platform; each isolated fixture changes bundle metadata only."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import plistlib
import shutil
import struct
import subprocess
import zlib

ROOT = Path(__file__).resolve().parents[2]
PROBE = Path(__file__).resolve().parent
COMMON = ["color", "text", "image", "shape", "gradient", "button", "slider", "textfield", "scroll", "navigation", "counter", "weather"]
CASES = [f"{framework}.{case}" for framework in ("uikit", "swiftui")
         for case in COMMON + (["switch", "table"] if framework == "uikit" else ["toggle", "list"])]


def digest(path):
    return hashlib.sha256(Path(path).read_bytes()).hexdigest()


def run(args):
    subprocess.run(list(map(str, args)), check=True, timeout=180)


def fixture_png():
    def chunk(kind, data):
        return struct.pack(">I", len(data)) + kind + data + struct.pack(">I", zlib.crc32(kind + data))
    colors = [(255, 0, 0), (0, 255, 0), (0, 0, 255)]
    pixels = b"".join(b"\0" + b"".join(bytes(colors[(x // 16 + y // 16) % 3]) for x in range(96)) for y in range(96))
    return b"\x89PNG\r\n\x1a\n" + chunk(b"IHDR", struct.pack(">IIBBBBB", 96, 96, 8, 2, 0, 0, 0)) + chunk(b"IDAT", zlib.compress(pixels)) + chunk(b"IEND", b"")


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", nargs="*", choices=CASES)
    parser.add_argument("--platform", choices=["device", "simulator"], default="device")
    args = parser.parse_args()
    cases = args.cases or CASES
    sdk = "iphoneos" if args.platform == "device" else "iphonesimulator"
    sdk_path = subprocess.check_output(["xcrun", "--sdk", sdk, "--show-sdk-path"], text=True).strip()
    sdk_version = subprocess.check_output(["xcrun", "--sdk", sdk, "--show-sdk-version"], text=True).strip()
    target = "arm64-apple-ios27.0" + ("-simulator" if args.platform == "simulator" else "")
    output = ROOT / "artifacts/component-matrix" / args.platform
    output.mkdir(parents=True, exist_ok=True)
    executable = output / "ComponentMatrix"
    source = PROBE / "Sources/ComponentMatrix.swift"
    command = ["xcrun", "--sdk", sdk, "swiftc", "-parse-as-library", "-target", target,
               "-sdk", sdk_path, "-module-name", "ComponentMatrix", source, "-o", executable]
    run(command)
    entitlements = output / "entitlements.plist"
    entitlements.write_bytes(plistlib.dumps({"get-task-allow": True}))
    run(["codesign", "--force", "--sign", "-", "--entitlements", entitlements, "--timestamp=none", executable])
    shutil.copy2(source, output / "source-used.swift")
    binary_hash = digest(executable)
    builds = []
    for case in cases:
        bundle_name = case.replace(".", "-")
        app_dir_name = f"{bundle_name}.app"
        app = output / case / app_dir_name
        if app.exists():
            shutil.rmtree(app)
        app.mkdir(parents=True)
        shutil.copy2(executable, app / "ComponentMatrix")
        (app / "fixture.png").write_bytes(fixture_png())
        bundle = "org.harmonios.components." + case
        info = {
            "CFBundleExecutable": "ComponentMatrix", "CFBundleIdentifier": bundle,
            "CFBundleName": bundle_name, "CFBundleDisplayName": bundle_name,
            "CFBundlePackageType": "APPL",
            "CFBundleShortVersionString": "1.0", "CFBundleVersion": "1", "CFBundleInfoDictionaryVersion": "6.0",
            "CFBundleDevelopmentRegion": "zh-Hans",
            "CFBundleLocalizations": ["zh-Hans", "en"],
            "ProbeCase": case,
            "MinimumOSVersion": "27.0", "LSRequiresIPhoneOS": True, "UIDeviceFamily": [1, 2],
            "DTPlatformName": sdk, "DTSDKName": sdk + sdk_version,
            "CFBundleSupportedPlatforms": ["iPhoneOS" if args.platform == "device" else "iPhoneSimulator"],
            "UILaunchScreen": {}, "UISupportedInterfaceOrientations": ["UIInterfaceOrientationPortrait"],
            "UIApplicationSceneManifest": {"UIApplicationSupportsMultipleScenes": False,
                "UISceneConfigurations": {"UIWindowSceneSessionRoleApplication": [{
                    "UISceneConfigurationName": "Default Configuration",
                    "UISceneDelegateClassName": "ComponentMatrixSceneDelegate"}]}}
        }
        (app / "Info.plist").write_bytes(plistlib.dumps(info))
        # Preserve the exact executable signature across all resource variants.
        # These ad-hoc apps are Harmony fixtures, not physical-iPhone installs.
        assert digest(app / "ComponentMatrix") == binary_hash
        builds.append({"caseId": case, "bundleId": bundle, "app": str(app), "executableSha256": binary_hash,
                       "infoSha256": digest(app / "Info.plist")})
    manifest = {"schemaVersion": 1, "platform": args.platform, "target": target,
                "sdk": sdk_path, "sdkVersion": sdk_version, "sourceSha256": digest(source),
                "compileCommand": list(map(str, command)), "builds": builds}
    (output / "builds.json").write_text(json.dumps(manifest, indent=2) + "\n")
    print(json.dumps({"manifest": str(output / "builds.json"), "cases": len(builds), "executableSha256": binary_hash}, indent=2))


if __name__ == "__main__":
    main()

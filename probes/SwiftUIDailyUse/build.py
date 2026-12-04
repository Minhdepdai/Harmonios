#!/usr/bin/env python3
"""Build the Controls and Notes SwiftUI probes as separate ARM64 IPAs."""

import argparse
from pathlib import Path
import plistlib
import subprocess
from zipfile import ZIP_DEFLATED, ZipFile


def build(output: Path, name: str, sdk: str) -> Path:
    executable = f"SwiftUI{name}Demo"
    bundle_id = f"org.harmonios.swiftuidemo.{name.lower()}"
    app = output / f"{executable}.app"
    app.mkdir()
    source = Path(__file__).with_name("Demos.swift").resolve()
    subprocess.run([
        "xcrun", "--sdk", "iphoneos", "swiftc", "-parse-as-library",
        "-target", "arm64-apple-ios27.0", "-sdk", sdk, "-module-name", executable,
        "-D", name.upper(), source, "-o", app / executable,
    ], check=True)

    (app / "Info.plist").write_bytes(plistlib.dumps({
        "CFBundleIdentifier": bundle_id,
        "CFBundleExecutable": executable,
        "CFBundleName": f"{name} Demo",
        "CFBundlePackageType": "APPL",
        "CFBundleShortVersionString": "1.0",
        "CFBundleVersion": "1",
        "CFBundleSupportedPlatforms": ["iPhoneOS"],
        "MinimumOSVersion": "27.0",
        "LSRequiresIPhoneOS": True,
        "UIDeviceFamily": [1, 2],
        "UILaunchScreen": {},
    }))
    entitlements = output / f"{executable}-entitlements.plist"
    entitlements.write_bytes(plistlib.dumps({
        "application-identifier": f"HMTEST0001.{bundle_id}",
        "com.apple.developer.team-identifier": "HMTEST0001",
        "get-task-allow": True,
    }))
    subprocess.run([
        "codesign", "--force", "--sign", "-", "--entitlements", entitlements,
        "--timestamp=none", app,
    ], check=True)
    ipa = output / f"{executable}.ipa"
    with ZipFile(ipa, "w", ZIP_DEFLATED) as package:
        for path in sorted(app.rglob("*")):
            if path.is_file():
                package.write(path, "Payload" / path.relative_to(output))
    return ipa


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--output", type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    sdk = subprocess.check_output(
        ["xcrun", "--sdk", "iphoneos", "--show-sdk-path"], text=True
    ).strip()
    for name in ("Controls", "Notes"):
        print(build(args.output, name, sdk), flush=True)


if __name__ == "__main__":
    main()

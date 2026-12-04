#!/usr/bin/env python3
"""Build the keyboard and bottom-safe-area SwiftUI acceptance probe."""
import argparse
from pathlib import Path
import plistlib
import subprocess
from zipfile import ZipFile, ZIP_DEFLATED

parser = argparse.ArgumentParser()
parser.add_argument('--output', type=Path, required=True)
args = parser.parse_args()
args.output.mkdir(parents=True, exist_ok=False)
app = args.output / 'KeyboardProbe.app'
app.mkdir()
sdk = subprocess.check_output(['xcrun', '--sdk', 'iphoneos', '--show-sdk-path'], text=True).strip()
subprocess.run(['xcrun', '--sdk', 'iphoneos', 'swiftc', '-parse-as-library',
    '-target', 'arm64-apple-ios27.0', '-sdk', sdk, '-module-name', 'KeyboardProbe',
    str(Path(__file__).with_name('KeyboardProbe.swift')), '-o', str(app / 'KeyboardProbe')], check=True)
(app / 'Info.plist').write_bytes(plistlib.dumps({
    'CFBundleIdentifier': 'org.harmonios.swiftuidemo.keyboard',
    'CFBundleExecutable': 'KeyboardProbe', 'CFBundleName': 'Keyboard Probe',
    'CFBundlePackageType': 'APPL', 'CFBundleShortVersionString': '1.0',
    'CFBundleVersion': '1', 'CFBundleSupportedPlatforms': ['iPhoneOS'],
    'MinimumOSVersion': '27.0', 'LSRequiresIPhoneOS': True,
    'UIDeviceFamily': [1, 2], 'UILaunchScreen': {},
}))
entitlements = args.output / 'KeyboardProbe-entitlements.plist'
entitlements.write_bytes(plistlib.dumps({
    'application-identifier': 'HMTEST0001.org.harmonios.swiftuidemo.keyboard',
    'com.apple.developer.team-identifier': 'HMTEST0001', 'get-task-allow': True,
}))
subprocess.run(['codesign', '--force', '--sign', '-', '--entitlements', str(entitlements),
    '--timestamp=none', str(app)], check=True)
ipa = args.output / 'KeyboardProbe.ipa'
with ZipFile(ipa, 'w', ZIP_DEFLATED) as package:
    for path in sorted(app.rglob('*')):
        if path.is_file():
            package.write(path, 'Payload/' + str(path.relative_to(args.output)))
print(ipa)

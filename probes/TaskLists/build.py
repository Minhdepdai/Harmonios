#!/usr/bin/env python3
"""Build two unencrypted ARM64 iOS apps for the task-list pilot."""

import argparse
from pathlib import Path
import plistlib
import subprocess
from zipfile import ZIP_DEFLATED, ZipFile


def build(output, framework):
    use_uikit = framework == 'UIKit'
    executable = f'{framework}TaskList'
    app = output / f'{executable}.app'
    app.mkdir()
    sdk = subprocess.check_output(['xcrun', '--sdk', 'iphoneos', '--show-sdk-path'], text=True).strip()
    compile_command = ['xcrun', '--sdk', 'iphoneos', 'swiftc', '-parse-as-library',
                       '-target', 'arm64-apple-ios27.0', '-sdk', sdk, '-module-name', executable]
    if use_uikit:
        compile_command.extend(['-D', 'UIKIT_TASKS'])
    source = Path(__file__).resolve().parent
    subprocess.run([*compile_command, source / 'ListStore.swift', source / 'TaskLists.swift',
                    '-o', app / executable], check=True)

    info = {
        'CFBundleIdentifier': f'org.harmonios.tasklist.{framework.lower()}',
        'CFBundleExecutable': executable,
        'CFBundleName': 'Grocery List' if use_uikit else 'Packing List',
        'CFBundlePackageType': 'APPL',
        'CFBundleShortVersionString': '1.0',
        'CFBundleVersion': '1',
        'CFBundleSupportedPlatforms': ['iPhoneOS'],
        'MinimumOSVersion': '27.0',
        'LSRequiresIPhoneOS': True,
        'UIDeviceFamily': [1, 2],
        'UILaunchScreen': {},
    }
    if use_uikit:
        info['UIApplicationSceneManifest'] = {
            'UIApplicationSupportsMultipleScenes': False,
            'UISceneConfigurations': {
                'UIWindowSceneSessionRoleApplication': [{
                    'UISceneConfigurationName': 'Default',
                    'UISceneDelegateClassName': f'{executable}.TasksSceneDelegate',
                }],
            },
        }
    (app / 'Info.plist').write_bytes(plistlib.dumps(info))
    entitlements = output / f'{executable}-entitlements.plist'
    entitlements.write_bytes(plistlib.dumps({
        'application-identifier': f"HMTEST0001.{info['CFBundleIdentifier']}",
        'com.apple.developer.team-identifier': 'HMTEST0001',
        'get-task-allow': True,
    }))
    subprocess.run(['codesign', '--force', '--sign', '-', '--entitlements', entitlements,
                    '--timestamp=none', app], check=True)
    ipa = output / f'{executable}.ipa'
    with ZipFile(ipa, 'w', ZIP_DEFLATED) as package:
        for path in sorted(app.rglob('*')):
            if path.is_file():
                package.write(path, 'Payload' / path.relative_to(output))
    return ipa


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True)
    for framework in ('UIKit', 'SwiftUI'):
        print(build(args.output, framework), flush=True)


if __name__ == '__main__':
    main()

#!/usr/bin/env python3
"""Build/run the host kernel integration gate (not full iOS guest acceptance)."""
import argparse
import json
import os
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]


def run(output):
    if shutil.disk_usage(ROOT).free < 10 * 1024**3:
        raise RuntimeError('host check needs 10 GiB free including 8 GiB reserve')
    output.mkdir(parents=True, exist_ok=True)
    env = dict(os.environ, CARGO_TARGET_DIR=str(ROOT / 'artifacts/runtime-host-target'),
               CARGO_PROFILE_DEV_DEBUG='0')
    with (output / 'build-runtime.log').open('w') as log:
        subprocess.run(['cargo', 'build', '--locked', '--manifest-path', str(ROOT / 'runtime/Cargo.toml'), '--lib'],
                       cwd=ROOT, env=env, stdout=log, stderr=subprocess.STDOUT, check=True)
    binary = ROOT / 'artifacts/bin/multiguest-kernel'
    binary.parent.mkdir(parents=True, exist_ok=True)
    command = ['c++', '-std=c++17', '-Wall', '-Wextra', '-Werror', '-pthread']
    for include in ['native/platform', 'native/include', 'include']:
        command += ['-I', str(ROOT / include)]
    command += [str(ROOT / file) for file in ['tests/native_multiguest_kernel.cpp',
                'native/platform/guest_network.cpp', 'native/platform/guest_files.cpp',
                'artifacts/runtime-host-target/debug/libharmonios_runtime.a']]
    command += ['-liconv', '-o', str(binary)]
    with (output / 'build-native.log').open('w') as log:
        subprocess.run(command, cwd=ROOT, stdout=log, stderr=subprocess.STDOUT, check=True)
    result = subprocess.run([str(binary)], cwd=ROOT, capture_output=True, text=True, timeout=20)
    (output / 'stdout.txt').write_text(result.stdout)
    (output / 'stderr.txt').write_text(result.stderr)
    result.check_returncode()
    verdict = json.loads(result.stdout)
    if not verdict.get('passed') or verdict.get('fullGuestAcceptance') is not False:
        raise RuntimeError('invalid acceptance layer or verdict')
    (output / 'verdict.json').write_text(json.dumps(verdict, indent=2) + '\n')
    print(json.dumps(verdict))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, default=ROOT / 'artifacts/multiguest-kernel-host')
    args = parser.parse_args()
    run(args.output.resolve())

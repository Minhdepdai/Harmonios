#!/usr/bin/env python3
"""Render regression gate for the macOS host backend.

The macOS emulator runs an ARM64 iOS image and the Darwin runtime answers its
syscalls; this script is the other half of the loop — it proves that the same
Apple layer/text/gradient scene, submitted through the real QuartzCore
`CARenderer` facade, still produces the *native Apple* pixels on this host.

Why this is worth running on every change:

* The reference hashes are FNV-1a of full-frame readback from Apple's own
  `CARenderer` on macOS (`tests/ca_renderer_scene0.m` etc.). MoltenVK is a
  different GPU stack from the phone, so a passing hash means the translated
  command stream is pixel-identical to Apple's own output, not merely "something
  was drawn".
* It is the fastest signal available for the graphics path: a shader translation
  regression, a blend-state mistake or a lost texture shows up here in seconds,
  long before a device build, and without depending on a phone being connected.
* It does **not** prove the phone's Vulkan driver agrees. Mali/Adreno rounding
  differs (see `kScene0MaleoonRoundingFnv1a64`), so this gate protects the
  translation and the framing, and the device still owns driver acceptance.

Usage:
    python3 tools/run_renderer_checks.py             # build the working tree, scenes 0-2
    python3 tools/run_renderer_checks.py --variant head
    python3 tools/run_renderer_checks.py --scene 3
    python3 tools/run_renderer_checks.py --keep-artifacts

Two variants exist because the working tree can be mid-experiment:

* `working` builds the checkout as-is. The navigation-transition experiment only
  compiles with `HM_CA_SNAPSHOT_CANDIDATE` set (its audit fields live behind that
  macro), so this variant tries plain first and then with the macro.
* `head` builds `git show HEAD:` copies of the probe, which is the state the
  device is running. Use it to separate "this experiment broke rendering" from
  "rendering was already broken".

Exit codes: 0 pass, 1 a scene regressed, 2 the host cannot build or run the check.
"""
import argparse
import json
import os
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
HEAD_DIR = ROOT / 'tools/renderer/head'
ICD = os.environ.get('MOLTENVK_ICD', '/opt/homebrew/etc/vulkan/icd.d/MoltenVK_icd.json')

# Native Apple CARenderer references, kept beside the probe that compares them.
# Repeating them here would let the script drift from the C++; instead the script
# reads them out of the report and asserts the probe's own comparison.

SOURCES = [
    'native/graphics/ca_renderer_probe.cpp',
    'native/graphics/ca_renderer_state.h',
    'native/platform/execution_probe/session_state.cpp',
    'tests/ca_renderer_mac_host.cpp',
]


def host_problem():
    if platform.system() != 'Darwin':
        return 'renderer checks need macOS: they link QuartzCore and Metal directly'
    if platform.machine() != 'arm64':
        return 'renderer checks need Apple silicon'
    if not Path(ICD).is_file():
        return f'missing MoltenVK ICD at {ICD}; install molten-vk or set MOLTENVK_ICD'
    for source in SOURCES:
        if not (ROOT / source).is_file():
            return f'missing source {source}'
    return None


def build(destination, variant):
    runtime = subprocess.run(
        ['cargo', 'build', '--manifest-path', str(ROOT / 'runtime/Cargo.toml'), '--lib'],
        capture_output=True,
        text=True,
    )
    if runtime.returncode != 0:
        return f'runtime build failed:\n{runtime.stderr[-2000:]}'
    probe, state = ROOT / 'native/graphics/ca_renderer_probe.cpp', ROOT / 'native/graphics/ca_renderer_state.h'
    if variant == 'head':
        staged = destination.parent / 'head'
        staged.mkdir(parents=True, exist_ok=True)
        for source in ('native/graphics/ca_renderer_probe.cpp', 'native/graphics/ca_renderer_state.h'):
            shown = subprocess.run(
                ['git', 'show', f'HEAD:{source}'], cwd=ROOT, capture_output=True
            )
            if shown.returncode != 0:
                return f'git show HEAD:{source} failed: {shown.stderr.decode()[-500:]}'
            (staged / Path(source).name).write_bytes(shown.stdout)
        probe, state = staged / 'ca_renderer_probe.cpp', staged / 'ca_renderer_state.h'

    base = [
        'xcrun', 'clang++', '-std=c++17', '-Wno-unused-function', '-O1',
        '-I', str(state.parent),
        '-I', str(ROOT / 'native/graphics'),
        '-I', str(ROOT / 'native/include'),
        '-I', str(ROOT / 'native/platform'),
        str(probe),
        str(ROOT / 'native/platform/execution_probe/session_state.cpp'),
        str(ROOT / 'tests/ca_renderer_mac_host.cpp'),
        str(ROOT / 'runtime/target/debug/libharmonios_runtime.a'),
        '-framework', 'Foundation', '-framework', 'Metal',
        '-framework', 'QuartzCore', '-framework', 'CoreGraphics',
        '-ldl', '-lpthread', '-o', str(destination),
    ]
    # The snapshot-candidate experiment guards its audit fields with a macro and
    # won't compile without it. Try plain first so a finished tree is not forced
    # into the experiment's shape.
    attempts = [base]
    if variant == 'working':
        attempts.append(
            base[:4] + ['-DHM_CA_SNAPSHOT_CANDIDATE="navigation_transition_shaders.h"'] + base[4:]
        )
    last = None
    for command in attempts:
        result = subprocess.run(command, capture_output=True, text=True)
        if result.returncode == 0:
            return None
        last = result
    return f'probe build failed:\n{last.stderr[-4000:]}'


def run_scene(binary, scene, cache):
    environment = dict(os.environ)
    environment['PATH'] = '/opt/homebrew/opt/llvm/bin:' + environment.get('PATH', '')
    environment['XDG_CACHE_HOME'] = str(cache)
    environment['VK_ICD_FILENAMES'] = ICD
    arguments = [str(binary)] if scene == 0 else [str(binary), str(scene)]
    result = subprocess.run(arguments, capture_output=True, text=True, env=environment)
    # The probe prints its JSON report as the last line; earlier lines are the
    # Metal/MoltenVK log, which is diagnostic output rather than a result.
    for line in reversed(result.stdout.strip().splitlines()):
        line = line.strip()
        if line.startswith('{'):
            try:
                return json.loads(line), result
            except json.JSONDecodeError:
                continue
    return None, result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--scene', type=int, action='append', default=None)
    parser.add_argument('--keep-artifacts', action='store_true')
    parser.add_argument('--variant', choices=['working', 'head'], default='working')
    options = parser.parse_args()

    problem = host_problem()
    if problem:
        print(f'skipped: {problem}', file=sys.stderr)
        return 2


    scenes = options.scene if options.scene is not None else [0, 1, 2]
    directory = Path(tempfile.mkdtemp(prefix='hm-renderer-'))
    cache = directory / 'cache'
    cache.mkdir()
    binary = directory / 'ca-probe'
    failures = []

    def check(name, condition, detail=''):
        if condition:
            print(f'  ok   {name}')
        else:
            print(f'  FAIL {name}' + (f': {detail}' if detail else ''))
            failures.append(name)

    try:
        print(f'building renderer probe ({options.variant})')
        error = build(binary, options.variant)
        if error:
            print(error, file=sys.stderr)
            return 2
        for scene in scenes:
            print(f'rendering scene {scene}')
            report, result = run_scene(binary, scene, cache)
            if report is None:
                check(
                    f'scene {scene} produced a report',
                    False,
                    (result.stderr or result.stdout or 'no output').strip()[-500:],
                )
                continue
            check(f'scene {scene} completed', report.get('success') is True, str(report.get('stage')))
            expected = report.get('referenceFnv1a64')
            actual = report.get('readbackFnv1a64')
            # The probe already compares, but assert it here too so a change that
            # stops comparing cannot silently pass this gate.
            check(
                f'scene {scene} readback matches the native Apple reference',
                expected is not None and expected == actual,
                f'reference={expected} readback={actual}',
            )
            check(
                f'scene {scene} has no mismatched pixels',
                report.get('pixelMismatchCount') == 0,
                str(report.get('pixelMismatchCount')),
            )
            check(
                f'scene {scene} drew content',
                (report.get('nonZeroPixels') or 0) > 0,
                f"nonZeroPixels={report.get('nonZeroPixels')}",
            )
            width, height = report.get('width'), report.get('height')
            check(
                f'scene {scene} framed {width}x{height}',
                width == 256 and height == 256,
                f'{width}x{height}',
            )
            if options.keep_artifacts:
                (directory / f'scene-{scene}.json').write_text(json.dumps(report, indent=2))
    finally:
        if options.keep_artifacts:
            print(f'artifacts kept in {directory}')
        else:
            shutil.rmtree(directory, ignore_errors=True)

    if failures:
        print(f'\n{len(failures)} render check(s) failed')
        return 1
    print('\nall render checks passed')
    return 0


if __name__ == '__main__':
    sys.exit(main())

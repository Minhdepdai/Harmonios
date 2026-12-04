#!/usr/bin/env python3
"""Build the emulator's iOS fixtures and run `hm-emulator` against them.

Two layers are covered, and they fail for different reasons:

* **execution** — guest code runs, `svc`/TLS traps are answered by the Darwin
  runtime, and an unanswered trap stops the run with a report.
* **rendering** — the real QuartzCore `CARenderer` scene is submitted through
  MoltenVK and its readback is compared with Apple's own reference hash. This is
  delegated to `tools/run_renderer_checks.py`; pass `--skip-renderer` to run only
  the execution layer while iterating on it.

The fixtures are freestanding arm64 iOS Mach-O files: no dyld, no Apple
frameworks, every OS operation through `svc #0x80`. That is exactly the subset
the macOS harness supports today, so a failure here is a harness regression and
not a missing-framework artifact.

Usage:
    python3 tools/run_emulator_checks.py            # build fixtures, run all
    python3 tools/run_emulator_checks.py --keep     # keep the fixture directory
    python3 tools/run_emulator_checks.py --fixtures /path/out

Requires Xcode's iPhoneOS SDK and a macOS arm64 host; it exits with status 2 and
an explicit message on any other platform instead of pretending to have run.
"""
import argparse
import json
import platform
import shutil
import subprocess
import sys
import tempfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[1]
EMULATOR = ROOT / 'tools/emulator'
FIXTURE_SOURCE = ROOT / 'tests/emulator/syscall_probe.c'
CLANG = '/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang'


def host_ok():
    if platform.system() != 'Darwin':
        return 'these checks need macOS: the harness executes arm64 iOS code in-process'
    if platform.machine() != 'arm64':
        return 'these checks need an Apple silicon host: the guest is arm64 code'
    if not Path(CLANG).exists():
        return f'missing clang at {CLANG}; install Xcode'
    return None


def sdk_path():
    return subprocess.check_output(
        ['xcrun', '--sdk', 'iphoneos', '--show-sdk-path'], text=True
    ).strip()


def build_emulator():
    subprocess.run(['cargo', 'build', '--manifest-path', str(EMULATOR / 'Cargo.toml')], check=True)


def build_fixture(output, source='syscall_probe.c', target='arm64-apple-ios27.0'):
    subprocess.run(
        [
            CLANG,
            '-isysroot', sdk_path(),
            '-target', target,
            '-nostdlib', '-nostartfiles', '-ffreestanding',
            '-fno-builtin', '-fno-stack-protector',
            '-O1',
            '-lSystem',
            '-Wl,-e,_guest_main',
            str(FIXTURE_SOURCE.parent / source),
            '-o', str(output),
        ],
        check=True,
    )
    return output


def run(fixture, *arguments):
    binary = EMULATOR / 'target/debug/hm-emulator'
    result = subprocess.run(
        [str(binary), str(fixture), '--json', *arguments],
        capture_output=True,
        text=True,
    )
    return result


def main():
    parser = argparse.ArgumentParser()
    parser.add_argument('--keep', action='store_true', help='keep the fixture directory')
    parser.add_argument('--fixtures', type=Path, default=None, help='use this fixture directory')
    parser.add_argument('--skip-renderer', action='store_true',
                        help='skip the QuartzCore/MoltenVK render gate')
    parser.add_argument('--renderer-scenes', type=int, action='append', default=None,
                        help='limit the render gate to these scenes')
    options = parser.parse_args()

    blocked = host_ok()
    if blocked:
        print(f'skipped: {blocked}', file=sys.stderr)
        return 2

    directory = options.fixtures or Path(tempfile.mkdtemp(prefix='hm-emulator-fixtures-'))
    directory.mkdir(parents=True, exist_ok=True)
    failures = []

    def check(name, condition, detail=''):
        if condition:
            print(f'  ok   {name}')
        else:
            print(f'  FAIL {name}' + (f': {detail}' if detail else ''))
            failures.append(name)

    try:
        print('building emulator')
        build_emulator()
        print(f'building fixtures in {directory}')
        probe = build_fixture(directory / 'syscall_probe')

        print('running syscall_probe')
        result = run(probe)
        if result.returncode != 0 and not result.stdout.strip():
            check('probe ran', False, (result.stderr or 'no output').strip()[:400])
        else:
            report = json.loads(result.stdout)
            check('guest returned', report['status'] == 'returned', report['status'])
            check('guest exit code 0', report['returned'] == 0, str(report['returned']))
            check(
                'console output reached the host',
                report['console'].startswith('emulator-hello'),
                repr(report['console'][:60]),
            )
            check(
                'svc sites were bridged and dispatched',
                all(site['instruction'] == '0xd42909a0'
                    for site in report['trapSites']
                    if site['class'] == 'syscall') and report['traps'] >= 6,
                f"traps={report['traps']}",
            )
            check(
                'the tls hook answered mrs tpidrro_el0',
                report['tlsTraps'] >= 1,
                f"tlsTraps={report['tlsTraps']}",
            )
            check(
                'no trap was left unhandled',
                all(site['class'] != 'unhandled' for site in report['trapSites']),
                str([s for s in report['trapSites'] if s['class'] == 'unhandled']),
            )

        print('running pac_probe (arm64e)')
        pac = build_fixture(directory / 'pac_probe', 'pac_probe.c', 'arm64e-apple-ios27.0')
        pac_result = run(pac)
        if pac_result.returncode != 0 and not pac_result.stdout.strip():
            check('arm64e probe ran', False, (pac_result.stderr or 'no output').strip()[:400])
        else:
            pac_report = json.loads(pac_result.stdout)
            check('arm64e image loaded', pac_report['image']['arm64e'] is True)
            check(
                'pac instructions were stripped',
                pac_report['image']['pacStripped'] >= 4,
                f"pacStripped={pac_report['image']['pacStripped']}",
            )
            # The fixture signs and authenticates a value through keys A and B and
            # also uses an authenticating return. It reports how many of those
            # checks failed, so 0 means every stripped instruction behaved like
            # its plain arm64 equivalent.
            check(
                'signed values survive after stripping',
                pac_report['returned'] == 0,
                str(pac_report['returned']),
            )
            classes = {rewrite['reason'] for rewrite in pac_report['image']['rewrites']}
            check(
                'the whole pac vocabulary was covered',
                {'pac', 'pac-ret'} <= classes,
                str(sorted(classes)),
            )

        print('running unhandled_trap')
        trap = build_fixture(directory / 'unhandled_trap', 'unhandled_trap.c')
        stopped = run(trap)
        # The harness deliberately exits the process on a trap it cannot answer
        # (there is no safe way to unwind out of guest code). The report is
        # printed first, which is what the check reads.
        check(
            'unanswered trap stops the run',
            stopped.returncode != 0,
            f'exit={stopped.returncode}',
        )
        if stopped.stdout.strip():
            stopped_report = json.loads(stopped.stdout)
            check(
                'the stop is reported as an unhandled trap',
                stopped_report['stop'] == 'unhandled-trap',
                stopped_report['stop'],
            )
            check(
                'the trap site is recorded',
                any(site['class'] == 'unhandled' for site in stopped_report['trapSites']),
                str(stopped_report['trapSites']),
            )
            check(
                'output before the trap was kept',
                stopped_report['console'].startswith('before-unhandled-trap'),
                repr(stopped_report['console'][:60]),
            )
        else:
            check('the stop produced a report', False, (stopped.stderr or 'no output').strip()[:300])

        print('checking a refused image')
        # A macOS binary is not an arm64 iOS Mach-O; the loader must say why
        # instead of executing whatever the host can map.
        rejected = run(Path('/bin/ls'))
        check(
            'host binary rejected with a reason',
            rejected.returncode != 0 and 'error' in (rejected.stderr or ''),
            (rejected.stderr or '').strip()[:200],
        )
    finally:
        if not options.keep and options.fixtures is None:
            shutil.rmtree(directory, ignore_errors=True)
        else:
            print(f'fixtures kept in {directory}')

    if failures:
        print(f'\n{len(failures)} execution check(s) failed')
        return 1
    print('\nall execution checks passed')

    if options.skip_renderer:
        print('renderer gate skipped')
        return 0
    print('\nrunning the renderer gate')
    renderer = [sys.executable, str(ROOT / 'tools/run_renderer_checks.py')]
    for scene in options.renderer_scenes or []:
        renderer += ['--scene', str(scene)]
    rendered = subprocess.run(renderer)
    if rendered.returncode != 0:
        # 2 means the host cannot run it, which is not a regression; keep it
        # visible without claiming the render path failed.
        print(f'renderer gate exited with {rendered.returncode}')
        return rendered.returncode
    print('\nall emulator checks passed')
    return 0


if __name__ == '__main__':
    sys.exit(main())

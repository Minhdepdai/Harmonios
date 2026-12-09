#!/usr/bin/env python3
"""Measure real Toggle callbacks and presentation, including foreground reuse."""

import argparse
import collections
import contextlib
import io
import json
import math
import statistics
import subprocess
import sys
import time
from pathlib import Path

import verify_toggle_native_input as toggle


HOST = 'fun.oboard.harmonios'
GUEST = 'org.harmonios.components.swiftui.toggle'
HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
ROOT = Path(__file__).resolve().parents[1]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--rounds', type=int, default=3)
    parser.add_argument('--timeout', type=int, default=120)
    parser.add_argument('--harmonios', type=Path, default=ROOT / 'artifacts/bin/harmonios')
    parser.add_argument('--existing-cold-output', type=Path,
                        help='reuse a completed cold debug output in this directory')
    args = parser.parse_args()
    if not 1 <= args.rounds <= 10:
        parser.error('--rounds must be 1..10')
    args.output.mkdir(parents=True, exist_ok=False)

    def device(*command):
        response = subprocess.run([HDC, '-t', args.device, *map(str, command)],
                                  capture_output=True, text=True, timeout=20)
        if response.returncode:
            raise RuntimeError(response.stdout + response.stderr)
        return response.stdout

    def foreground():
        return subprocess.run([args.harmonios, 'run', GUEST, '--device', args.device],
                              check=True, capture_output=True, text=True, timeout=20).stdout

    def wait_for_visibility(visible):
        deadline = time.monotonic() + 10
        marker = f'ManagedGuestState: guest={GUEST} '
        while time.monotonic() < deadline:
            response = device('shell', 'hilog', '-x', '-P', pid, '-T', 'ManagedGuestState')
            for line in reversed(response.splitlines()):
                if marker not in line:
                    continue
                current = json.loads(line[line.index('{'):])
                if current.get('handle') != handle or current.get('sourceImageUuid') != uuid:
                    continue
                if not current.get('running') or current.get('finished') or current.get('terminalSignal'):
                    raise RuntimeError('guest terminated during visibility change')
                if current.get('surfaceVisible') is visible:
                    return
                break
            time.sleep(.25)
        raise RuntimeError(f'guest did not report surfaceVisible={visible}')

    def current_state():
        response = device('shell', 'hilog', '-x', '-P', pid, '-T',
                          'ManagedGuestState,HarmoniosProbe,RecoveryFrames,HarmoniosScene,HarmoniosTouch')
        _, events, _, _, _ = toggle.read_evidence(response, pid, uuid)
        if events:
            return bool(events[-1]['isOn'])
        # Before the first callback, the fixture is red/off. Sample the
        # visible SwiftUI state rather than assuming an old process was reset.
        device('shell', 'snapshot_display', '-f', '/data/local/tmp/harmonios-toggle-benchmark.jpeg')
        image = args.output / 'initial-state.jpeg'
        device('file', 'recv', '/data/local/tmp/harmonios-toggle-benchmark.jpeg', image)
        return toggle.swatch_agrees(toggle.color_fractions(image, (90, 285, 960, 210)), True)

    def toggle_round(label, initial_state):
        command = [
            str(ROOT / 'tools/verify_toggle_native_input.py'), '--device', args.device,
            '--pid', pid, '--image-uuid', uuid, '--output', args.output / label,
            '--track', '880', '910', '185', '125', '--state-swatch', '90', '285', '960', '210',
            '--off-x', '1045', '--on-x', '915', '--y', '973', '--rounds', '1',
            '--initial-state', 'on' if initial_state else 'off',
        ]
        before = time.monotonic_ns()
        saved = sys.argv
        captured = io.StringIO()
        try:
            sys.argv = list(map(str, command))
            with contextlib.redirect_stdout(captured):
                toggle.main()
        finally:
            sys.argv = saved
        (args.output / label / 'verification.log').write_text(captured.getvalue())
        result = json.loads((args.output / label / 'result.json').read_text())
        step = result['steps'][0]
        step.update({'hostCommandNs': time.monotonic_ns() - before,
                     'swiftUIBodyPassed': step['swiftUIBodyPassed']})
        return step

    report = {'guest': GUEST, 'coldLaunch': {}, 'rounds': [], 'foregroundRounds': [],
              'passed': False, 'scope': 'first frame, callback and frame latency, real interaction after foreground'}
    try:
        cold_output = args.existing_cold_output or args.output / 'cold'
        if not args.existing_cold_output:
            subprocess.run([
                args.harmonios, 'debug', GUEST, '--device', args.device,
                '--timeout', str(args.timeout), '--output', cold_output,
            ], check=True, timeout=args.timeout + 45)
        cold_report = json.loads((cold_output / 'device-compat-report.json').read_text())
        observation = json.loads((cold_output / 'debug-observation.json').read_text())
        report['coldLaunch'] = {**observation, 'report': cold_report}
        state = cold_report['managedGuestState']
        pid, uuid, handle = str(state['hostPid']), state['sourceImageUuid'], state['handle']
        if not state['running'] or state['finished'] or state['terminalSignal']:
            raise RuntimeError('guest failed before input')
        current = current_state()
        for index in range(args.rounds):
            step = toggle_round(f'foreground-initial-{index + 1}', current)
            current = not current
            report['rounds'].append(step)
        for index in range(args.rounds):
            device('shell', 'uitest', 'uiInput', 'keyEvent', 'Home')
            wait_for_visibility(False)
            before = time.monotonic_ns()
            response = foreground()
            wait_for_visibility(True)
            step = toggle_round(f'foreground-restored-{index + 1}', current)
            step['foregroundCommandNs'] = time.monotonic_ns() - before - step['hostCommandNs']
            step['launchResponse'] = response
            current = not current
            report['foregroundRounds'].append(step)
        report['passed'] = True
    except Exception as error:
        report['failure'] = str(error)
    finally:
        (args.output / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
        for step in [*report['rounds'], *report['foregroundRounds']]:
            if step.get('timingNs'):
                continue
            (args.output / 'verification-pending.json').write_text(json.dumps(step, indent=2) + '\n')
        groups = collections.defaultdict(list)
        for step in [*report['rounds'], *report['foregroundRounds']]:
            for key, value in step.get('timingNs', {}).items():
                if value is not None:
                    groups[key].append(value / 1e6)
        for step in report['foregroundRounds']:
            groups['foregroundToObservedFrame'].append(
                step['timingNs']['releaseToObservedFrame'] / 1e6 + step['foregroundCommandNs'] / 1e6)
        pacing = [interval for step in [*report['rounds'], *report['foregroundRounds']]
                  for interval in step.get('framePacing', {}).get('intervalsMs', [])]
        pacing.sort()
        median_pacing = statistics.median(pacing) if pacing else None
        (args.output / 'timing-summary.json').write_text(json.dumps({
            'coldTimingsMs': report['coldLaunch'],
            'framePacing': {'samples': len(pacing), 'medianMs': median_pacing,
                            'p95Ms': pacing[math.ceil(len(pacing) * .95) - 1] if pacing else None,
                            'effectiveFps': 1000 / median_pacing if median_pacing else None},
            'latencyMs': {key: {'samples': len(values), 'min': min(values),
                                'median': statistics.median(values),
                                'p95': sorted(values)[math.ceil(len(values) * .95) - 1],
                                'max': max(values)}
                          for key, values in groups.items()},
        }, indent=2) + '\n')
    if not report['passed']:
        raise RuntimeError(report['failure'])
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()

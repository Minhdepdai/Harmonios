#!/usr/bin/env python3
"""Repeat registered guest cold launches. Each trial stops the shared host."""

import argparse
import json
from pathlib import Path
import re
import subprocess
import sys
import time
from uuid import uuid4

from summarize_guest_benchmark import summarize


ROOT = Path(__file__).resolve().parents[1]
HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST = 'fun.oboard.hamintosh'


def run_benchmark(args, output):
    cli = [str(args.harmonios)]
    registry = subprocess.run([*cli, 'apps'], check=True, capture_output=True, text=True, timeout=15)
    app = json.loads(registry.stdout)['apps'].get(args.bundle)
    if not app or app.get('hostBundle') != HOST or not app.get('installed'):
        raise ValueError(f'{args.bundle} is not registered as an installed shared-host guest')
    module, ability = app['moduleName'], app['abilityName']
    if not re.fullmatch(r'guest_[a-z0-9_]+', module) or not re.fullmatch(r'[a-zA-Z0-9_.]+', ability):
        raise ValueError('invalid module or ability in the guest registry')

    def device(*command):
        return subprocess.run([args.hdc, '-t', args.device, 'shell', *command],
                              capture_output=True, text=True, timeout=15)

    def find_pid():
        result = device('pidof', HOST)
        if result.returncode not in (0, 1) or result.stderr:
            raise RuntimeError(result.stderr or 'device did not answer pidof')
        pid = result.stdout.strip()
        if pid and not pid.isdecimal():
            raise RuntimeError(f'unexpected shared host identity: {pid}')
        return int(pid) if pid else None

    results = []
    for index in range(1, args.count + 1):
        trial = output / f'trial-{index:02d}'
        trial.mkdir()
        run_id = f'cold-{uuid4().hex}'
        row = {'trial': index, 'runId': run_id, 'passed': False}
        try:
            stopped = device('aa', 'force-stop', HOST)
            (trial / 'stop.log').write_text(stopped.stdout + stopped.stderr)
            stopped.check_returncode()
            deadline = time.monotonic() + 5
            while find_pid() is not None:
                if time.monotonic() >= deadline:
                    raise RuntimeError('shared host was still running after force-stop')
                time.sleep(0.2)
            opened = device('aa', 'start', '-b', HOST, '-m', module, '-a', ability,
                            '--ps', 'benchmarkRun', run_id)
            (trial / 'launch.log').write_text(opened.stdout + opened.stderr)
            opened.check_returncode()
            if 'start ability successfully' not in opened.stdout:
                raise RuntimeError('device did not acknowledge opening the guest')
            deadline = time.monotonic() + 10
            while (launch_pid := find_pid()) is None:
                if time.monotonic() >= deadline:
                    raise RuntimeError('device did not report the trial host process')
                time.sleep(0.05)
            with (trial / 'collect.log').open('w') as log:
                collected = subprocess.run([*cli, 'debug', args.bundle, 'collect',
                                            '--pid', str(launch_pid), '--device', args.device,
                                            '--timeout', str(args.timeout), '--output', str(trial / 'collect')],
                                           stdout=log, stderr=subprocess.STDOUT, timeout=args.timeout + 30)
            remote = f'/data/app/el2/100/base/{HOST}/files/benchmark-{module}-{run_id}.ndjson'
            trace = device('cat', remote)
            (trial / 'trace.ndjson').write_text(trace.stdout)
            (trial / 'trace-error.log').write_text(trace.stderr)
            trace.check_returncode()
            row['timings'] = summarize([json.loads(line) for line in trace.stdout.splitlines() if line.strip()])
            # Scene checkpoints are recorded by the guest's monotonic clock.
            # Hilog retains earlier launches. Identify this trial's host and
            # ignore checkpoints from every other host process.
            log_text = (trial / 'collect' / 'system.log').read_text()
            checkpoint_log = device('hilog', '-x', '-P', str(launch_pid), '-T', 'HarmoniosBenchmark')
            (trial / 'scene.log').write_text(checkpoint_log.stdout + checkpoint_log.stderr)
            log_text += '\n' + checkpoint_log.stdout
            host_pid = None
            for line in log_text.splitlines():
                if f'"{run_id}"' in line and 'HarmoniosSpecifiedAbility onCreate:' in line:
                    fields = line.split()
                    if len(fields) >= 3 and fields[2] == str(launch_pid):
                        host_pid = launch_pid
                        break
            scene_times = {}
            for line in log_text.splitlines():
                fields = line.split()
                if host_pid is None or len(fields) < 3 or fields[2] != str(host_pid):
                    continue
                match = re.search(r'HarmoniosBenchmark: scene\.(\w+) ns=(\d+)', line)
                if match:
                    scene_times[match[1]] = int(match[2])
            row['timings']['sceneBeginToWindowMs'] = None
            row['timings']['sceneBeginToInspectedMs'] = None
            if host_pid and all(key in scene_times for key in ('begin', 'window', 'inspected')):
                row['timings']['sceneBeginToWindowMs'] = (scene_times['window'] - scene_times['begin']) / 1e6
                row['timings']['sceneBeginToInspectedMs'] = (scene_times['inspected'] - scene_times['begin']) / 1e6
                if 'inspectReady' in scene_times:
                    stages = ['inspectReady', 'layout', 'layoutComplete', 'flush', 'snapshotContext',
                              'render', 'convert', 'present', 'inspected']
                    row['timings']['inspectStagesMs'] = {
                        stage: (scene_times[stage] - scene_times['window']) / 1e6
                        for stage in stages if stage in scene_times
                    }
            else:
                row['sceneCheckpointError'] = f'missing scene checkpoints for current host PID {host_pid}'
            row['hostPid'] = find_pid()
            if (collected.returncode or row['hostPid'] != launch_pid
                    or row['timings']['abilityCreatedToFirstFrameMs'] is None
                    or 'sceneCheckpointError' in row):
                raise RuntimeError('trial did not reach a verified first frame; see collect.log')
            if args.expected_text:
                screenshot = trial / 'collect' / 'harmonios-latest.jpeg'
                recognized = subprocess.run(['tesseract', str(screenshot), 'stdout'],
                                            check=True, capture_output=True, text=True, timeout=15)
                (trial / 'screenshot.txt').write_text(recognized.stdout)
                missing = [label for label in args.expected_text if label not in recognized.stdout]
                if missing:
                    raise RuntimeError(f'first-frame screenshot is missing {missing}')
            row['passed'] = True
        except (KeyError, json.JSONDecodeError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            row['error'] = str(error)
        results.append(row)
        (output / 'trials.json').write_text(json.dumps(results, indent=2) + '\n')
        traces = [output / f"trial-{result['trial']:02d}" / 'trace.ndjson'
                  for result in results if result['passed']]
        summarized = subprocess.run([sys.executable, str(ROOT / 'tools/summarize_guest_benchmark.py'),
                                     *map(str, traces)], capture_output=True, text=True)
        if summarized.returncode:
            (output / 'summary-error.log').write_text(summarized.stdout + summarized.stderr)
        else:
            (output / 'summary.json').write_text(summarized.stdout)
        print(json.dumps(row), flush=True)
    return 0 if all(row['passed'] for row in results) else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bundle')
    parser.add_argument('--device', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--expected-text', action='append', default=[],
                        help='require this text in the captured first-frame screenshot (repeatable)')
    parser.add_argument('--count', type=int, default=3)
    parser.add_argument('--timeout', type=int, default=105)
    parser.add_argument('--hdc', default=HDC)
    parser.add_argument('--harmonios', type=Path, default=ROOT / 'artifacts/bin/harmonios')
    args = parser.parse_args()
    if args.count < 1 or args.timeout < 1:
        parser.error('--count and --timeout must be positive')
    try:
        output = args.output.resolve()
        output.mkdir(parents=True, exist_ok=False)
        return run_benchmark(args, output)
    except (KeyError, OSError, ValueError, subprocess.SubprocessError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    raise SystemExit(main())

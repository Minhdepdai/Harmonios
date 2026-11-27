#!/usr/bin/env python3
"""Repeat registered guest cold launches. Each trial stops the shared host."""

import argparse
import json
from pathlib import Path
import re
import subprocess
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
            with (trial / 'collect.log').open('w') as log:
                collected = subprocess.run([*cli, 'debug', args.bundle, 'collect', '--device', args.device,
                                            '--timeout', str(args.timeout), '--output', str(trial / 'collect')],
                                           stdout=log, stderr=subprocess.STDOUT, timeout=args.timeout + 30)
            remote = f'/data/app/el2/100/base/{HOST}/files/benchmark-{module}-{run_id}.ndjson'
            trace = device('cat', remote)
            (trial / 'trace.ndjson').write_text(trace.stdout)
            (trial / 'trace-error.log').write_text(trace.stderr)
            trace.check_returncode()
            row['timings'] = summarize([json.loads(line) for line in trace.stdout.splitlines() if line.strip()])
            # Scene checkpoints are recorded by the guest's monotonic clock.
            # They use the same frame's native timestamp, unlike hilog times.
            log_text = (trial / 'collect' / 'system.log').read_text()
            scene_times = {}
            for match in re.finditer(r'HarmoniosBenchmark: scene\.(\w+)(?: ns=(\d+))?', log_text):
                scene_times[match[1]] = int(match[2]) if match[2] else None
            if all(scene_times.get(key) is not None for key in ('begin', 'window', 'inspected')):
                row['timings']['sceneBeginToWindowMs'] = (scene_times['window'] - scene_times['begin']) / 1e6
                row['timings']['sceneBeginToInspectedMs'] = (scene_times['inspected'] - scene_times['begin']) / 1e6
            row['hostPid'] = find_pid()
            if collected.returncode or row['hostPid'] is None or row['timings']['abilityCreatedToFirstFrameMs'] is None:
                raise RuntimeError('trial did not reach a verified first frame; see collect.log')
            row['passed'] = True
        except (KeyError, OSError, ValueError, RuntimeError, subprocess.SubprocessError) as error:
            row['error'] = str(error)
        results.append(row)
        (output / 'trials.json').write_text(json.dumps(results, indent=2) + '\n')
        print(json.dumps(row), flush=True)
    return 0 if all(row['passed'] for row in results) else 1


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('bundle')
    parser.add_argument('--device', required=True)
    parser.add_argument('--output', type=Path, required=True)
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

#!/usr/bin/env python3
"""Check real UIKit clicks and continued timer/HTTP work in an existing host.

Requires the fixed DualGuestAcceptance A/B inputs and a live bounded receipt
server. Never installs, restarts or stops the host; failures preserve evidence.
This checks input/business isolation, not continuous display or lifecycle.
"""
import argparse
import json
import shutil
import subprocess
import time
from pathlib import Path

HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST = 'fun.oboard.hamintosh'
APPS = {'A': ('guest_dualcountera_1c93fad6', 'Guest_90b50c6cAbility'),
        'B': ('guest_dualcounterb_42a2bb6f', 'Guest_33410d70Ability')}


def verify(device, receipts, output, rounds):
    if shutil.disk_usage(output.parent).free < 8 * 1024**3:
        raise RuntimeError('8 GiB disk reserve')
    output.mkdir(exist_ok=False)

    def call(name, *args):
        result = subprocess.run([HDC, '-t', device, *args], capture_output=True,
                                text=True, timeout=45)
        (output / (name + '.log')).write_text(result.stdout + result.stderr)
        result.check_returncode()
        return result.stdout

    pid = call('pid-initial', 'shell', 'pidof', HOST).strip()
    if not pid.isdigit():
        raise RuntimeError('exactly one live host required')

    def latest():
        rows = []
        for line in receipts.read_text().splitlines():
            try:
                row = json.loads(line)
                if row.get('type') == 'receipt' and row.get('peer') == device.split(':')[0]:
                    rows.append(row)
            except json.JSONDecodeError:
                pass  # A concurrent final write is not a complete receipt yet.
        return {g: next((r for r in reversed(rows) if r['guest'] == g), None) for g in APPS}

    result = {'hostPid': int(pid), 'steps': [], 'inputBusinessAcceptance': False,
              'fullGoalAcceptance': False,
              'stateEvidenceScope': 'Latest logged state may precede a click; business progress uses fresh independent receipts, not state.running.'}
    for index, tag in enumerate(list(APPS) * rounds):
        prefix = f'{index + 1}-{tag}'
        module, ability = APPS[tag]
        launch = call(prefix + '-foreground', 'shell', 'aa', 'start', '-b', HOST,
                      '-m', module, '-a', ability)
        if 'start ability successfully' not in launch:
            raise RuntimeError('foreground rejected')
        time.sleep(2)
        before = latest()
        if any(not r or time.time_ns() - r['timeNs'] > 10_000_000_000 for r in before.values()):
            raise RuntimeError('fresh receipts required from both original guests')
        stamp = time.time_ns()
        call(prefix + '-click', 'shell', 'uitest', 'uiInput', 'click', '600', '1150')
        peer = 'B' if tag == 'A' else 'A'
        after = latest()
        deadline = time.monotonic() + 15
        passed = False
        while time.monotonic() < deadline:
            after = latest()
            passed = all(after[g] and after[g]['timeNs'] > stamp and
                         after[g]['seq'] > before[g]['seq'] and
                         after[g]['ticks'] >= before[g]['ticks'] + 2 for g in APPS)
            if passed:
                passed = (after[tag]['clicks'] == before[tag]['clicks'] + 1 and
                          after[peer]['clicks'] == before[peer]['clicks'])
            if passed:
                break
            time.sleep(0.5)
        same_pid = call(prefix + '-pid', 'shell', 'pidof', HOST).strip() == pid
        log = call(prefix + '-state', 'shell', 'hilog', '-x', '-T', 'ManagedGuestState,HarmoniosTouch')
        states = {}
        for line in log.splitlines():
            if len(line.split()) >= 3 and line.split()[2] == pid and 'ManagedGuestState:' in line:
                tail = line.split('ManagedGuestState:', 1)[1]
                state = json.loads(tail[tail.index('{'):])
                states[state['handle']] = state
        target_id = 1000 if tag == 'A' else 1001
        owner_ok = (len(states) == 2 and all(s.get('sceneEventSourceReady') and
                    s.get('sceneEventWrongOwner') == 0 and s.get('running') and
                    not s.get('finished') for s in states.values()) and
                    states.get(target_id, {}).get('sceneEventCallbacks', 0) > 0 and
                    states.get(target_id, {}).get('surfaceVisible') is True)
        passed = bool(passed and same_pid and owner_ok)
        result['steps'].append({'target': tag, 'clickTimeNs': stamp, 'before': before,
                                'after': after, 'states': states, 'passed': passed})
        (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
        if not passed:
            raise RuntimeError('input/business gate failed; keep the same host for diagnosis')
    result['inputBusinessAcceptance'] = True
    (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({'hostPid': int(pid), 'steps': len(result['steps']),
                      'inputBusinessAcceptance': True, 'fullGoalAcceptance': False}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--receipts', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--rounds', type=int, default=2)
    args = parser.parse_args()
    if not 1 <= args.rounds <= 10:
        parser.error('--rounds must be 1..10')
    verify(args.device, args.receipts, args.output, args.rounds)

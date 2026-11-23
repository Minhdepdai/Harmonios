#!/usr/bin/env python3
"""Verify live guest text and native new frames without clicks or app switching.

Uses fixed DualGuestAcceptance A/B, a live independent receipt server and local
Tesseract. Never installs/restarts the host. Screenshots are read, not modified.
This gate does not certify lifecycle, resize, teardown or long-term memory.
"""
import argparse
import json
import re
import shutil
import subprocess
import time
from pathlib import Path

HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST = 'fun.oboard.hamintosh'
APPS = {'A': ('guest_dualcountera_1c93fad6', 'Guest_90b50c6cAbility', 1000),
        'B': ('guest_dualcounterb_42a2bb6f', 'Guest_33410d70Ability', 1001)}


def verify(device, receipts, output):
    if shutil.disk_usage(output.parent).free < 8 * 1024**3:
        raise RuntimeError('8 GiB disk reserve')
    ocr = shutil.which('tesseract')
    if not ocr:
        raise RuntimeError('local Tesseract required')
    output.mkdir(exist_ok=False)

    def call(name, *args):
        proc = subprocess.run([HDC, '-t', device, *map(str, args)], capture_output=True,
                              text=True, timeout=45)
        (output / (name + '.log')).write_text(proc.stdout + proc.stderr)
        proc.check_returncode()
        if proc.stdout.lstrip().startswith('[Fail]'):
            raise RuntimeError(f'HDC command failed; inspect {output / (name + ".log")}')
        return proc.stdout

    def latest():
        rows = []
        for line in receipts.read_text().splitlines():
            try:
                row = json.loads(line)
                if row.get('type') == 'receipt' and row.get('peer') == device.split(':')[0]:
                    rows.append(row)
            except json.JSONDecodeError:
                pass
        return {g: next((r for r in reversed(rows) if r['guest'] == g), None) for g in APPS}

    pid = call('pid-initial', 'shell', 'pidof', HOST).strip()
    if not pid.isdigit():
        raise RuntimeError('one live host required')
    result = {'hostPid': int(pid), 'apps': [], 'liveDisplayAcceptance': False,
              'fullGoalAcceptance': False,
              'scope': 'Three screenshots per foreground guest without intervening input/switch; real timer text, native frames and fresh phone HTTP receipts.'}
    for tag, (module, ability, handle) in APPS.items():
        launch = call(tag + '-foreground', 'shell', 'aa', 'start', '-b', HOST,
                      '-m', module, '-a', ability)
        if 'start ability successfully' not in launch:
            raise RuntimeError('foreground rejected')
        time.sleep(2)
        before = latest()
        if any(not r or time.time_ns() - r['timeNs'] > 10_000_000_000 for r in before.values()):
            raise RuntimeError('fresh phone receipts required from both guests')
        entry = {'guest': tag, 'before': before, 'captures': [], 'passed': False}
        result['apps'].append(entry)
        for index in range(3):
            if index:
                time.sleep(3)
            name = f'{tag}-{index + 1}'
            start = time.time_ns()
            remote = '/data/local/tmp/dualcounter-live-display.jpeg'
            call(name + '-capture', 'shell', 'snapshot_display', '-f', remote)
            path = output / (name + '.jpeg')
            call(name + '-receive', 'file', 'recv', remote, path)
            stop = time.time_ns()
            proc = subprocess.run([ocr, str(path), 'stdout', '--psm', '11'],
                                  capture_output=True, text=True, timeout=30)
            (output / (name + '-ocr.txt')).write_text(proc.stdout)
            (output / (name + '-ocr.log')).write_text(proc.stderr)
            proc.check_returncode()
            text = proc.stdout
            timer = re.search(r'Timer:\s*([0-9Oo]+)', text)
            clicks = re.search(r'Clicks:\s*([0-9Oo]+)', text)
            business = latest()
            log = call(name + '-frames', 'shell', 'hilog', '-x', '-T', 'HarmoniosScene')
            frames = []
            for line in log.splitlines():
                if len(line.split()) < 3 or line.split()[2] != pid:
                    continue
                match = re.search(r'Continuous frame guest=(\d+) timerReceives=(\d+) paints=(\d+) frames=(.*)', line)
                if match and int(match[1]) == handle:
                    report = json.loads(match[4])
                    for frame in report['recentFrames']:
                        if (frame.get('guestSessionId') == handle and frame.get('presented') and
                                not frame.get('replayed') and frame.get('pixelMetricsSampled') is True):
                            frames.append(frame)
            same_pid = call(name + '-pid', 'shell', 'pidof', HOST).strip() == pid
            # Normalize only zero-shaped OCR glyphs in known numeric fields.
            # Raw OCR stays in the evidence; progression/lag checks still apply.
            number = lambda token: int(token.replace('O', '0').replace('o', '0'))
            value = number(timer[1]) if timer else None
            receipt = business[tag]
            good = bool(same_pid and re.search(r'Guest\s+' + tag + r'\b', text) and value is not None and
                        clicks and receipt and 0 <= receipt['ticks'] - value <= 3 and
                        number(clicks[1]) == receipt['clicks'] and
                        time.time_ns() - receipt['timeNs'] <= 10_000_000_000 and frames)
            entry['captures'].append({'startTimeNs': start, 'stopTimeNs': stop,
                                      'screenshot': path.name, 'ocr': text, 'timer': value,
                                      'business': business, 'nativeFrame': frames[-1] if frames else None,
                                      'passed': good})
            (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
            if not good:
                raise RuntimeError('live display capture failed; preserve the same host for diagnosis')
        captures = entry['captures']
        after = latest()
        entry['after'] = after
        entry['passed'] = all(captures[n + 1]['timer'] > captures[n]['timer'] and
                              captures[n + 1]['nativeFrame']['sequenceNumber'] > captures[n]['nativeFrame']['sequenceNumber'] and
                              captures[n + 1]['nativeFrame']['contentHash'] != captures[n]['nativeFrame']['contentHash']
                              for n in range(2)) and all(after[g] and after[g]['ticks'] >= before[g]['ticks'] + 5 and
                                                       after[g]['seq'] > before[g]['seq'] for g in APPS)
        (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
        if not entry['passed']:
            raise RuntimeError('timer text/new-frame/background business progression failed')
    result['liveDisplayAcceptance'] = True
    (output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({'hostPid': int(pid), 'liveDisplayAcceptance': True,
                      'fullGoalAcceptance': False}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--receipts', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    verify(args.device, args.receipts, args.output)

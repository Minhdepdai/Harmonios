#!/usr/bin/env python3
"""Measure real NavigationStack input and presented-content latency."""

import argparse
import json
import subprocess
import time
from pathlib import Path

import verify_toggle_native_input as toggle


HDC = toggle.HDC
GUEST = 'org.harmonios.navigationstack.path'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--pid', required=True, type=int)
    parser.add_argument('--image-uuid', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--harmonios', type=Path, required=True)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)

    def device(*command):
        response = subprocess.run([HDC, '-t', args.device, *map(str, command)],
                                  capture_output=True, text=True, timeout=30, check=True)
        return response.stdout

    def evidence():
        text = device('shell', 'hilog', '-x', '-P', str(args.pid), '-T',
                      'ManagedGuestState,RecoveryFrames')
        state, _, frame, _, _ = toggle.read_evidence(text, args.pid, args.image_uuid, GUEST)
        return state, frame

    def shot(name):
        remote = f'/data/local/tmp/harmonios-navigation-{name}.jpeg'
        device('shell', 'snapshot_display', '-f', remote)
        path = args.output / f'{name}.jpeg'
        device('file', 'recv', remote, path)
        return path

    def step(name, x, y, expected):
        _, before = evidence()
        before_ns = before['timestampNs']
        started = time.monotonic_ns()
        device('shell', 'uitest', 'uiInput', 'click', x, y)
        record = {'action': name, 'expected': expected, 'input': [x, y], 'startNs': started,
                  'beforeFrame': before['sequenceNumber'], 'passed': False}
        try:
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                _, frame = evidence()
                if 'firstFrameNs' not in record and frame['sequenceNumber'] > before['sequenceNumber'] and frame['timestampNs'] > before_ns:
                    record['firstFrameNs'] = frame['timestampNs']
                    record['frameNs'] = frame['timestampNs'] - started
                image = shot(name)
                record['screenshot'] = image.name
                text = subprocess.run(['tesseract', str(image), 'stdout'], capture_output=True,
                                      text=True, timeout=30, check=True).stdout
                record['recognizedText'] = text
                record['passed'] = expected in text
                if record['passed']:
                    break
                time.sleep(.5)
        except Exception as error:
            record['failure'] = str(error)
        record['wallToContentNs'] = time.monotonic_ns() - started
        return record

    initial = shot('home')
    recognized = subprocess.run(['tesseract', str(initial), 'stdout'], capture_output=True,
                                text=True, timeout=30, check=True).stdout
    if 'NavigationStack' not in recognized or 'Detail Page' in recognized:
        raise RuntimeError('Navigation benchmark must start at the Home page')

    report = {'guest': GUEST, 'steps': [], 'passed': False}
    try:
        for action, x, y, expected in [
            ('push-detail-1', 635, 1515, 'Detail Page 1'),
            ('push-detail-2', 635, 1515, 'Detail Page 2'),
            ('pop-detail-2', 635, 1980, 'Detail Page 1'),
            ('pop-detail-1', 635, 1745, 'Detail Page 1'),
            ('system-back', 188, 246, 'Push Detail 1'),
            ('push-detail-1-again', 635, 1515, 'Detail Page 1'),
            ('system-back-again', 188, 246, 'Push Detail 1'),
        ]:
            report['steps'].append(step(action, x, y, expected))
            if not report['steps'][-1]['passed']:
                break
        report['passed'] = all(step['passed'] for step in report['steps'])
    except Exception as error:
        report['failure'] = str(error)
    report['timingMs'] = {
        'frame': [step['frameNs'] / 1e6 for step in report['steps'] if 'frameNs' in step],
        'wallToContent': [step['wallToContentNs'] / 1e6 for step in report['steps']],
    }
    (args.output / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    if not report['passed']:
        raise RuntimeError('navigation acceptance failed; see result.json and screenshots')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()

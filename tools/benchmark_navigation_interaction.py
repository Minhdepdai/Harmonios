#!/usr/bin/env python3
"""Measure real NavigationStack input and presented-content latency."""

import argparse
import csv
import json
import re
import statistics
import subprocess
import time
from pathlib import Path

import verify_toggle_native_input as toggle


HDC = toggle.HDC
GUEST = 'org.harmonios.navigationstack.path'
HOME = 'NavigationStack'


def recognize(image):
    result = subprocess.run(['tesseract', str(image), 'stdout', 'tsv'], capture_output=True,
                            text=True, timeout=30, check=True)
    lines = {}
    for word in csv.DictReader(result.stdout.splitlines(), delimiter='\t'):
        if word['level'] == '5' and word['text'].strip():
            key = tuple(word[field] for field in ('page_num', 'block_num', 'par_num', 'line_num'))
            line = lines.setdefault(key, [])
            # Tesseract occasionally reads the navigation chevron as a euro
            # sign. Normalize the narrow leading glyph at the left edge.
            if (not line and word['text'] in ('€', '‹') and int(word['left']) < 100
                    and int(word['width']) <= int(word['height'])):
                word['text'] = '<'
            line.append(word)
    return lines.values()


def tap_point(lines, label):
    for line in lines:
        text = ' '.join(word['text'] for word in line)
        if label.startswith('< '):
            if not text.startswith(label):
                continue
            words = line[:len(label.split())]
        elif text == label:
            words = line
        else:
            continue
        left = min(int(word['left']) for word in words)
        right = max(int(word['left']) + int(word['width']) for word in words)
        top = min(int(word['top']) for word in words)
        bottom = max(int(word['top']) + int(word['height']) for word in words)
        return (left + right) // 2, (top + bottom) // 2
    raise RuntimeError(f'could not locate {label!r} in the previous screenshot')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--pid', required=True, type=int)
    parser.add_argument('--image-uuid', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--harmonios', type=Path, help=argparse.SUPPRESS)
    args = parser.parse_args()
    args.output.mkdir(parents=True, exist_ok=False)

    def device(*command):
        response = subprocess.run([HDC, '-t', args.device, *map(str, command)],
                                  capture_output=True, text=True, timeout=30, check=True)
        return response.stdout

    def evidence():
        text = device('shell', 'hilog', '-x', '-P', str(args.pid), '-T',
                      'ManagedGuestState,RecoveryFrames,HarmoniosScene,HarmoniosTouch,'
                      'HarmoniosClock,HarmoniosCARenderer,HarmoniosGuest')
        (args.output / 'interaction.log').write_text(text)
        _, _, latest, _, frames = toggle.read_evidence(text, args.pid, args.image_uuid, GUEST)
        return text, latest, {frame['sequenceNumber']: frame for frame, _ in frames}

    def shot(name):
        remote = f'/data/local/tmp/harmonios-navigation-{name}.jpeg'
        device('shell', 'snapshot_display', '-f', remote)
        path = args.output / f'{name}.jpeg'
        device('file', 'recv', remote, path)
        return path

    def step(name, lines, target, expected, back):
        x, y = tap_point(lines, target)
        old_log, before, _ = evidence()
        release_pattern = re.compile(r'Touch source time: phase=3 ns=(\d+)')
        previous_release = max(map(int, release_pattern.findall(old_log)), default=0)
        started = time.monotonic_ns()
        record = {'action': name, 'expected': expected, 'input': [x, y], 'startNs': started,
                  'expectedBack': back, 'beforeFrame': before['sequenceNumber'], 'passed': False}
        page_visible, log, frames = False, old_log, {}
        try:
            device('shell', 'uitest', 'uiInput', 'click', x, y)
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                image = shot(name)
                record['screenshot'] = image.name
                lines = recognize(image)
                text = [' '.join(word['text'] for word in line) for line in lines]
                record['recognizedText'] = '\n'.join(text)
                page_visible = expected in text
                if back:
                    page_visible &= any(line.startswith(back) for line in text)
                    page_visible &= 'Push Next' in text and ('Pop to Root' in text or 'Pop' in text)
                else:
                    page_visible &= 'Push Detail 1' in text and 'Push Next' not in text
                    page_visible &= not any(line.startswith('Detail Page ') for line in text)
                log, _, frames = evidence()
                if page_visible:
                    break
                time.sleep(.5)
        except Exception as error:
            record['failure'] = str(error)
        releases = [int(value) for value in release_pattern.findall(log) if int(value) > previous_release]
        if len(releases) == 1:
            release = releases[0]
            presented = sorted((sequence, frame['timestampNs']) for sequence, frame in frames.items()
                               if sequence > before['sequenceNumber'] and frame['timestampNs'] > release)
            if presented:
                record['releaseToFirstFrameMs'] = (presented[0][1] - release) / 1e6
                record['frameIntervalsMs'] = [
                    (b - a) / 1e6 for (previous, a), (sequence, b) in zip(presented, presented[1:])
                    if sequence == previous + 1
                ]
                record['passed'] = page_visible and 'failure' not in record
        record['wallToContentNs'] = time.monotonic_ns() - started
        return record, lines

    initial = shot('home')
    lines = recognize(initial)
    initial_text = [' '.join(word['text'] for word in line) for line in lines]
    if HOME not in initial_text or any(line.startswith('Detail Page ') for line in initial_text):
        raise RuntimeError('Navigation benchmark must start at the Home page')

    report = {'guest': GUEST, 'steps': [], 'passed': False}
    try:
        for action, target, expected, back in [
            ('push-detail-1', 'Push Detail 1', 'Detail Page 1', '< Home'),
            ('system-back', '< Home', HOME, None),
            ('push-detail-1-again', 'Push Detail 1', 'Detail Page 1', '< Home'),
            ('push-detail-2', 'Push Next', 'Detail Page 2', '< Detail 1'),
            ('push-detail-3', 'Push Next', 'Detail Page 3', '< Detail 2'),
            ('pop-detail-2', 'Pop', 'Detail Page 1', '< Home'),
            ('pop-to-root', 'Pop to Root', HOME, None),
        ]:
            result, lines = step(action, lines, target, expected, back)
            report['steps'].append(result)
            if not result['passed']:
                break
        report['passed'] = all(step['passed'] for step in report['steps'])
    except Exception as error:
        report['failure'] = str(error)
    intervals = [interval for step in report['steps'] for interval in step.get('frameIntervalsMs', [])]
    report['timingMs'] = {
        'releaseToFirstFrame': [step['releaseToFirstFrameMs'] for step in report['steps']
                                if 'releaseToFirstFrameMs' in step],
        'presentIntervalMedian': statistics.median(intervals) if intervals else None,
        'wallToContent': [step['wallToContentNs'] / 1e6 for step in report['steps']],
    }
    (args.output / 'result.json').write_text(json.dumps(report, indent=2) + '\n')
    if not report['passed']:
        raise RuntimeError('navigation acceptance failed; see result.json and screenshots')
    print(json.dumps(report, indent=2))


if __name__ == '__main__':
    main()

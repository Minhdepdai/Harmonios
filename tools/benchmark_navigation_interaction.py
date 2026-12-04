#!/usr/bin/env python3
"""Measure real NavigationStack input and presented-content latency."""

import argparse
import csv
import difflib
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
TIMELINE = re.compile(r'Frame timeline guest=(\d+) frames=(\d+)((?:\s+\d+:\d+)+)')


def timeline_entries(text, guest_handle):
    """Return the device-monotonic timestamp of every presented frame.

    The frame timeline is emitted by the host in the guest clock domain, so
    its timestamps can be compared directly with the touch release stamp.
    """
    entries = {}
    for match in TIMELINE.finditer(text):
        if int(match.group(1)) != guest_handle:
            continue
        for pair in match.group(3).split():
            sequence, timestamp = pair.split(':')
            entries[int(sequence)] = int(timestamp)
    return entries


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


def similar(text, expected, ratio=0.8):
    """Compare OCR output with the expected label.

    The guest draws the buttons in a low contrast colour, and the OCR
    misreads single characters ("Push 3 rages"). A near match still
    identifies the button, so the acceptance uses it for the labels.
    The first and the last word have to match closely, so "Push Detail 1"
    never matches "Push Detail 2".
    """
    if text == expected:
        return True
    text_words, expected_words = text.split(), expected.split()
    if len(text_words) != len(expected_words) or not text_words:
        return False
    if text_words[0] != expected_words[0]:
        return False
    if difflib.SequenceMatcher(None, text_words[-1], expected_words[-1]).ratio() < 0.6:
        return False
    return difflib.SequenceMatcher(None, text, expected).ratio() >= ratio


def tap_point(lines, label):
    for line in lines:
        text = ' '.join(word['text'] for word in line)
        if label.startswith('< '):
            if not text.startswith(label):
                continue
            words = line[:len(label.split())]
        elif similar(text, label):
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
    parser.add_argument('--guest', default=GUEST)
    parser.add_argument('--pid', required=True, type=int)
    parser.add_argument('--image-uuid', required=True)
    parser.add_argument('--output', type=Path, required=True)
    parser.add_argument('--scenario', choices=('full', 'three-at-once', 'direct-detail-2'), default='full')
    parser.add_argument('--stop-after', type=int, help='stop after this many attempted actions')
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
                      'HarmoniosClock,HarmoniosCARenderer,HarmoniosGuest,HarmoniosRefresh,'
                      'HarmoniosNavigation,HarmoniosModelTree')
        text += device('shell', 'hilog', '-x', '-P', str(args.pid), '-T', 'HarmoniosViewTree')
        (args.output / 'interaction.log').write_text(text)
        state, _, latest, _, frames = toggle.read_evidence(text, args.pid, args.image_uuid, args.guest)
        return text, state['handle'], latest, {
            frame['sequenceNumber']: frame for frame, _ in frames
            if frame.get('presented') and not frame.get('replayed')
        }

    def shot(name):
        remote = f'/data/local/tmp/harmonios-navigation-{name}.jpeg'
        device('shell', 'snapshot_display', '-f', remote)
        path = args.output / f'{name}.jpeg'
        device('file', 'recv', remote, path)
        return path

    def step(name, lines, target, expected, back):
        x, y = tap_point(lines, target)
        old_log, handle, before, old_frames = evidence()
        release_pattern = re.compile(r'Touch source time: phase=3 ns=(\d+)')
        previous_release = max(map(int, release_pattern.findall(old_log)), default=0)
        started = time.monotonic_ns()
        record = {'action': name, 'expected': expected, 'input': [x, y], 'startNs': started,
                  'expectedBack': back, 'beforeFrame': before['sequenceNumber'], 'passed': False}
        page_visible, log, frames = False, old_log, old_frames

        def presented_after_release():
            releases = [int(value) for value in release_pattern.findall(log) if int(value) > previous_release]
            if not releases:
                return []
            release = max(releases)
            entries = {sequence: frame['timestampNs'] for sequence, frame in frames.items()
                       if frame.get('timestampNs')}
            entries.update(timeline_entries(log, handle))
            return sorted((sequence, timestamp) for sequence, timestamp in entries.items()
                          if sequence > before['sequenceNumber'] and timestamp > release)
        try:
            device('shell', 'uitest', 'uiInput', 'click', x, y)
            deadline = time.monotonic() + 30
            while time.monotonic() < deadline:
                log, _, _, frames = evidence()
                image = shot(name)
                record['screenshot'] = image.name
                lines = recognize(image)
                text = [' '.join(word['text'] for word in line) for line in lines]
                record['recognizedText'] = '\n'.join(text)
                page_visible = expected in text
                if back:
                    page_visible &= any(line.startswith(back) for line in text)
                    page_visible &= all(label in text for label in ('Push Next', 'Pop', 'Pop to Root'))
                else:
                    page_visible &= all(any(similar(line, label) for line in text)
                                        for label in ('Push Detail 1', 'Push Detail 2', 'Push 3 Pages', 'Pop to Root'))
                    page_visible &= not any(line.startswith('Detail Page ') for line in text)
                if page_visible:
                    record.setdefault('contentVisibleNs', time.monotonic_ns() - started)
                    # The screenshot may already show a frame emitted just
                    # after the preceding log read.
                    log, _, _, frames = evidence()
                    if presented_after_release():
                        break
                time.sleep(.5)
        except Exception as error:
            record['failure'] = str(error)
        presented = presented_after_release()
        if presented:
            release = max(map(int, release_pattern.findall(log)))
            record['releaseToFirstFrameMs'] = (presented[0][1] - release) / 1e6
            record['frameIntervalsMs'] = [
                (b - a) / 1e6 for (left, a), (right, b) in zip(presented, presented[1:])
                if right == left + 1 and b > a
            ]
            record['transitionFrameCount'] = len(presented)
            record['transitionFps'] = 1000 / statistics.median(record['frameIntervalsMs']) \
                if record['frameIntervalsMs'] else None
            record['passed'] = page_visible and 'failure' not in record
        if not record['passed'] and 'failure' not in record:
            record['failure'] = ('expected page contents did not settle' if not page_visible
                                 else 'no new presented frame after the touch release')
        record['wallToContentNs'] = time.monotonic_ns() - started
        return record, lines

    deadline = time.monotonic() + 30
    while True:
        initial = shot('home')
        lines = recognize(initial)
        initial_text = [' '.join(word['text'] for word in line) for line in lines]
        if any(similar(text, HOME) for text in initial_text) and \
                any(similar(text, 'Push Detail 1') for text in initial_text) and \
                any(similar(text, 'Push 3 Pages') for text in initial_text):
            break
        if time.monotonic() >= deadline:
            failure = 'Navigation benchmark must start at the Home page'
            (args.output / 'result.json').write_text(json.dumps({
                'guest': args.guest, 'passed': False, 'failure': failure,
                'recognizedText': '\n'.join(initial_text), 'steps': [],
            }, indent=2) + '\n')
            raise RuntimeError(failure)
        time.sleep(.5)

    report = {'guest': args.guest, 'steps': [], 'passed': False}
    try:
        three_at_once = [
            ('push-three-at-once', 'Push 3 Pages', 'Detail Page 3', '< Detail 2'),
            ('three-at-once-back-2', '< Detail 2', 'Detail Page 2', '< Detail 1'),
            ('three-at-once-back-1', '< Detail 1', 'Detail Page 1', '< Home'),
            ('three-at-once-back-home', '< Home', HOME, None),
        ]
        direct_detail_2 = [
            ('push-detail-2-from-home', 'Push Detail 2', 'Detail Page 2', '< Home'),
            ('pop-direct-detail-2', 'Pop', HOME, None),
        ]
        full = [
            ('push-detail-1', 'Push Detail 1', 'Detail Page 1', '< Home'),
            ('system-back', '< Home', HOME, None),
            ('push-detail-1-again', 'Push Detail 1', 'Detail Page 1', '< Home'),
            ('push-detail-2', 'Push Next', 'Detail Page 2', '< Detail 1'),
            ('push-detail-3', 'Push Next', 'Detail Page 3', '< Detail 2'),
            ('pop-detail-3', 'Pop', 'Detail Page 2', '< Detail 1'),
            ('pop-detail-2', 'Pop', 'Detail Page 1', '< Home'),
            ('pop-to-root', 'Pop to Root', HOME, None),
            *direct_detail_2,
            *three_at_once,
        ]
        scenario = {'full': full, 'three-at-once': three_at_once, 'direct-detail-2': direct_detail_2}
        for action, target, expected, back in scenario[args.scenario]:
            if args.stop_after is not None and len(report['steps']) >= args.stop_after:
                break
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

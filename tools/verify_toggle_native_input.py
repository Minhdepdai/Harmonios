#!/usr/bin/env python3
"""Tap an already installed original Toggle and verify callbacks and native pixels.

Does not install, launch, restart, or mutate guest state directly. Coordinates
are physical display pixels measured for the selected fixture. Use the state
swatch to check SwiftUI body refresh independently of the native switch.
"""
import argparse
import hashlib
import json
import math
from pathlib import Path
import re
import statistics
import subprocess
import time
from PIL import Image

HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'
HOST = 'fun.oboard.harmonios'
GUEST = 'org.harmonios.components.swiftui.toggle'
CASE = 'swiftui.toggle'


def read_evidence(text, pid, image_uuid, guest=GUEST):
    states, frames, events = {}, [], {}
    latest_callback = None
    for line in text.splitlines():
        parts = line.split()
        if len(parts) < 3 or parts[2] != str(pid):
            continue
        if 'ManagedGuestState:' in line:
            tail = line.split('ManagedGuestState:', 1)[1]
            if not tail.lstrip().startswith(('guest=' + guest + ' ', '{')):
                continue
            state = json.loads(tail[tail.index('{'):])
            states[state['handle']] = state
        if 'HarmoniosScene:' in line and 'Continuous frame guest=' in line and ' frames=' in line:
            frames.extend((frame, latest_callback) for frame in
                          json.loads(line.split(' frames=', 1)[1]).get('recentFrames', []))
        if 'RecoveryFrames: guest=' + guest + ' frames=' in line:
            # A periodic report can repeat a frame logged before the callback.
            frames.extend((frame, None) for frame in
                          json.loads(line.split(' frames=', 1)[1]).get('recentFrames', []))
        if '[HarmoniosProbe] {' in line:
            event = json.loads(line.split('[HarmoniosProbe] ', 1)[1])
            if event.get('caseId') == CASE and event.get('event') == 'valueChanged':
                events[event['sequence']] = event
                latest_callback = event['sequence']
    candidates = [s for s in states.values() if s.get('sourceImageUuid') == image_uuid
                  and s.get('surfaceVisible')]
    if len(candidates) != 1:
        raise RuntimeError('missing or ambiguous visible guest identity')
    state = candidates[0]
    if not state.get('running') or state.get('finished') or state.get('stopRequested'):
        raise RuntimeError('guest terminal or stopping; preserve original process')
    valid = [(f, callback) for f, callback in frames
             if f.get('guestSessionId') == state['handle'] and f.get('presented')
             and not f.get('replayed') and f.get('source') == 'guest-layer-snapshot']
    if not valid:
        raise RuntimeError('no real frame for the selected guest')
    frame = max((f for f, _ in valid), key=lambda f: f['sequenceNumber'])
    post_callback = {}
    for f, callback in valid:
        if callback is None:
            continue
        # Continuous logs can contain a frame history. The guest fixture and
        # OHOS frame recorder both read the host monotonic clock.
        callback_uptime = events[callback].get('uptime')
        if (callback_uptime is not None
                and f.get('timestampNs', 0) > round(callback_uptime * 1_000_000_000)
                and (callback not in post_callback
                     or f['timestampNs'] < post_callback[callback]['timestampNs'])):
            post_callback[callback] = f
    return state, [events[k] for k in sorted(events)], frame, post_callback, valid


def color_fractions(path, region):
    with Image.open(path) as image:
        x, y, width, height = region
        if width <= 0 or height <= 0 or not (0 <= x < x + width <= image.width
                                           and 0 <= y < y + height <= image.height):
            raise ValueError('sample region must lie inside screenshot')
        pixels = image.convert('RGB').crop((x, y, x + width, y + height)).tobytes()
    red = green = blue = 0
    for r, g, b in zip(pixels[0::3], pixels[1::3], pixels[2::3]):
        red += r > 100 and r > g + 40 and r > b + 40
        green += g > 100 and g > r + 40 and g > b + 40
        blue += b > 100 and b > r + 40 and b > g + 40
    count = len(pixels) // 3
    return {'red': red / count, 'green': green / count, 'blue': blue / count}


def swatch_agrees(fractions, on):
    expected, opposite = ('blue', 'red') if on else ('red', 'blue')
    return fractions[expected] > .8 and fractions[opposite] < .05


def thumb_position(path, region, on):
    """Measure the white thumb on the track's horizontal centre line.

    The fixture has a white background, so reject runs touching either ROI
    edge rather than mistaking the background for the thumb.
    """
    x, y, width, height = region
    with Image.open(path) as image:
        row = image.convert('RGB').crop((x, y + height // 2, x + width, y + height // 2 + 1))
        pixels = list(row.getdata())
    runs = []
    start = None
    for i, pixel in enumerate(pixels + [(0, 0, 0)]):
        if min(pixel) >= 245:
            if start is None:
                start = i
        elif start is not None:
            if start > 0 and i < width and width * .25 <= i - start <= width * .75:
                runs.append((start, i))
            start = None
    if not runs:
        return {'passed': False, 'reason': 'no enclosed white thumb run'}
    start, end = max(runs, key=lambda run: run[1] - run[0])
    center = (start + end - 1) / 2
    passed = center > width * .54 if on else center < width * .46
    return {'centerX': x + center, 'runWidth': end - start,
            'trackMidX': x + width / 2, 'passed': passed}


def short_press_trace(text, pid, callback_ns, previous_ns):
    pattern = re.compile(r'HarmoniosGesture: stage=before touch=(\S+) ns=(\d+) '
                         r'phase=([03]) class=UILongPressGestureRecognizer '
                         r'recognizer=(\S+) state=(\d+) touches=\d+ events=\d+ dispatchNs=(\d+)')
    contacts = {}
    for line in text.splitlines():
        fields = line.split(maxsplit=3)
        if len(fields) < 4 or fields[2] != str(pid):
            continue
        match = pattern.search(line)
        if not match:
            continue
        touch, ns, phase, recognizer, state, dispatch_ns = match.groups()
        timestamp = int(ns)
        if previous_ns < timestamp <= callback_ns:
            contacts.setdefault((touch, recognizer), {})[phase] = (timestamp, int(state), int(dispatch_ns))
    if not contacts or any(set(phases) != {'0', '3'} for phases in contacts.values()):
        raise RuntimeError('missing or incomplete long-press recognizer trace')
    samples = []
    for began, ended in ((phases['0'], phases['3']) for phases in contacts.values()):
        source_ns, guest_ns = ended[0] - began[0], ended[2] - began[2]
        if not began[2] or not ended[2] or not 0 < source_ns <= 200_000_000 or guest_ns < 0:
            raise RuntimeError('missing timing or source contact exceeds the short tap window')
        samples.append({'sourceDurationNs': source_ns, 'guestDurationNs': guest_ns,
                        'longPressStateBeforeRelease': ended[1]})
    return {'contacts': samples, 'timely': all(
        s['guestDurationNs'] <= s['sourceDurationNs'] + 150_000_000 for s in samples)}


def corner_roundness(picture, track):
    """Whether the track's four corners are background, i.e. rounded.

    A square-cornered track paints its own colour into the corners (measured
    green at 0.474 of the track area); the rounded one leaves them as the
    background white (0.423-0.434). Report both the corner whiteness and the
    green fraction so a caller can assert roundness without hard-coding pixels.
    """
    image = Image.open(picture).convert('RGB')
    x, y, w, h = track
    # The caller's track box is a generous region, not the track itself. Find
    # the track's own extent inside it, then sample just inside its corners:
    # the rounded clip leaves background there, the square one paints colour.
    green = lambda p: p[1] > 150 and p[1] > p[0] * 1.6 and p[1] > p[2] * 1.4
    xs = [xx for xx in range(x, x + w) if green(image.getpixel((xx, y + h // 2)))]
    ys = [yy for yy in range(y, y + h) if green(image.getpixel((x + w // 2, yy)))]
    if not xs or not ys:
        return {'whiteCorners': 0, 'of': 4, 'green': 0.0, 'rounded': False}
    x0, x1, y0, y1 = min(xs), max(xs), min(ys), max(ys)
    inset = max(2, (y1 - y0) // 8)
    corners = [(x0 + inset, y0 + inset), (x1 - inset, y0 + inset),
               (x0 + inset, y1 - inset), (x1 - inset, y1 - inset)]
    # JPEG ringing around a hard cliff keeps the background a few counts below
    # pure white, so accept 235 as "background" rather than 245.
    white = sum(1 for point in corners if min(image.getpixel(point)) >= 235)
    return {'whiteCorners': white, 'of': len(corners),
            'green': color_fractions(picture, track)['green'],
            'rounded': white >= 3}


def callback_latency(text, pid, previous_ns, callback_ns):
    """Join a callback to exactly one source touch release on the monotonic clock."""
    releases = []
    for line in text.splitlines():
        fields = line.split(maxsplit=3)
        if len(fields) < 4 or fields[2] != str(pid):
            continue
        match = re.search(r'HarmoniosTouch: Touch source time: phase=3 ns=(\d+)', line)
        if match and previous_ns < int(match[1]) <= callback_ns:
            releases.append(int(match[1]))
    if len(releases) != 1:
        return {'sourceReleaseNs': None, 'callbackLatencyNs': None,
                'reason': 'missing or ambiguous release'}
    return {'sourceReleaseNs': releases[0], 'callbackLatencyNs': callback_ns - releases[0]}


def callback_latency_verdict(latency, maximum_ms):
    """Return None for missing evidence; never equate it with a passing value."""
    if maximum_ms is None or latency.get('callbackLatencyNs') is None:
        return None
    return latency['callbackLatencyNs'] <= maximum_ms * 1_000_000


def timing_summary(steps):
    def summarize(field):
        samples = sorted(step['timingNs'][field] / 1_000_000 for step in steps
                         if step.get('passed') and step.get('swiftUIBodyPassed') is not False
                         and step.get('timingNs', {}).get(field) is not None)
        if not samples:
            return {'samples': 0, 'medianMs': None, 'p95Ms': None}
        return {'samples': len(samples), 'medianMs': statistics.median(samples),
                'p95Ms': samples[math.ceil(len(samples) * .95) - 1]}

    return {field: summarize(field) for field in (
        'releaseToCallback', 'callbackToObservedFrame', 'releaseToObservedFrame')}


def frame_pacing(frames):
    """Measure adjacent real presents, excluding waits before and after a tap."""
    times = sorted({frame['timestampNs'] for frame in frames})
    intervals = sorted((b - a) / 1e6 for a, b in zip(times, times[1:]))
    if not intervals:
        return {'samples': 0, 'medianMs': None, 'p95Ms': None, 'effectiveFps': None}
    median = statistics.median(intervals)
    return {'samples': len(intervals), 'medianMs': median,
            'p95Ms': intervals[math.ceil(len(intervals) * .95) - 1],
            'maxMs': intervals[-1], 'effectiveFps': 1000 / median,
            'intervalsMs': intervals}


def observe_content_latency(output, release_ns, expected, state_swatch):
    """Sample visible state beyond the first native frame after a callback.

    This intentionally measures the user's content-change wait even when the
    native switch moves before its SwiftUI body. A failed body does not erase
    the callback or frame timing already established by the main verifier.
    """
    result = {'sourceReleaseNs': release_ns, 'expectedOn': expected,
              'observed': False, 'samples': []}
    started = time.monotonic()
    for index in range(12):
        name = 'content-' + str(index)
        remote = '/data/local/tmp/harmonios-toggle-' + name + '.jpeg'
        subprocess.run([HDC, '-t', output['device'], 'shell', 'snapshot_display', '-f', remote],
                       capture_output=True, text=True, timeout=30, check=True)
        path = output['directory'] / (name + '.jpeg')
        subprocess.run([HDC, '-t', output['device'], 'file', 'recv', remote, path],
                       capture_output=True, text=True, timeout=30, check=True)
        fractions = color_fractions(path, state_swatch)
        sample = {'screenshot': path.name, 'stateSwatchFractions': fractions,
                  'agrees': swatch_agrees(fractions, expected),
                  'elapsedMs': (time.monotonic() - started) * 1000}
        result['samples'].append(sample)
        if sample['agrees']:
            result['observed'] = True
            result['releaseToContentChangeMs'] = time.monotonic_ns() / 1e6 - release_ns / 1e6
            break
        time.sleep(.2)
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--device', required=True)
    parser.add_argument('--pid', required=True, type=int)
    parser.add_argument('--image-uuid', required=True)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--track', nargs=4, type=int, required=True)
    parser.add_argument('--state-swatch', nargs=4, type=int,
                        help='interior of the original SwiftUI red/blue state rectangle')
    parser.add_argument('--off-x', type=int, required=True)
    parser.add_argument('--on-x', type=int, required=True)
    parser.add_argument('--y', type=int, required=True)
    parser.add_argument('--initial-state', choices=['off', 'on'], required=True)
    parser.add_argument('--rounds', type=int, default=4)
    parser.add_argument('--max-callback-ms', type=float,
                        help='fail if source release to valueChanged exceeds this limit or lacks evidence')
    parser.add_argument('--require-short-recognizer-trace', action='store_true',
                        help='require matching guest and host touch timing evidence')
    args = parser.parse_args()
    if not 1 <= args.rounds <= 20:
        parser.error('rounds must be 1..20')
    if args.max_callback_ms is not None and not 0 < args.max_callback_ms < float('inf'):
        parser.error('max-callback-ms must be finite and positive')
    args.output.mkdir(parents=True, exist_ok=False)
    result = {'hostPid': args.pid, 'steps': [], 'nativeToggleInputAcceptance': False,
              'swiftUIBodyAcceptance': False if args.state_swatch else None,
              'liquidGlassAcceptance': None,
              'transitionClipAcceptance': None, 'framePacingAcceptance': None,
              'callbackLatencyLimitMs': args.max_callback_ms,
              'callbackLatencyAcceptance': False if args.max_callback_ms is not None else None,
              'fullGoalAcceptance': False,
              'scope': 'original Toggle callback, switch pixels, and optional SwiftUI state swatch'}

    def h(name, *command):
        response = subprocess.run([HDC, '-t', args.device, *map(str, command)],
                                  capture_output=True, text=True, timeout=30)
        text = response.stdout + response.stderr
        (args.output / (name + '.log')).write_text(text)
        response.check_returncode()
        if '[Fail]' in text:
            raise RuntimeError('HDC failure; inspect saved response')
        return text

    latest_log = ''

    def evidence(name):
        nonlocal latest_log
        if h(name + '-pid', 'shell', 'pidof', HOST).strip() != str(args.pid):
            raise RuntimeError('original host changed; no automatic restart')
        tags = 'ManagedGuestState,HarmoniosProbe,RecoveryFrames,HarmoniosScene,HarmoniosSignal,Harmonios,HarmoniosTouch'
        if args.require_short_recognizer_trace:
            tags += ',HarmoniosGesture'
        latest_log = h(name, 'shell', 'hilog', '-x', '-P', args.pid, '-T', tags)
        return read_evidence(latest_log, args.pid, args.image_uuid)

    def shot(name):
        remote = '/data/local/tmp/harmonios-toggle-input-' + name + '.jpeg'
        h(name + '-capture', 'shell', 'snapshot_display', '-f', remote)
        path = args.output / (name + '.jpeg')
        h(name + '-receive', 'file', 'recv', remote, path)
        return path

    try:
        state, events, frame, _, _ = evidence('initial')
        result['initial'] = {'state': state, 'frame': frame}
        previous_frame = frame['sequenceNumber']
        current = args.initial_state == 'on'
        if events and bool(events[-1]['isOn']) != current:
            raise RuntimeError('initial callback state disagrees with requested setup')
        initial_picture = shot('initial')
        if (color_fractions(initial_picture, args.track)['green'] > .15) != current:
            raise RuntimeError('initial native pixels disagree with requested setup')
        result['initial']['thumb'] = thumb_position(initial_picture, args.track, current)
        if not result['initial']['thumb']['passed']:
            raise RuntimeError('initial thumb position disagrees with requested setup')
        if args.state_swatch:
            fractions = color_fractions(initial_picture, args.state_swatch)
            result['initial']['stateSwatchFractions'] = fractions
            if not swatch_agrees(fractions, current):
                raise RuntimeError('initial SwiftUI swatch disagrees with requested setup')
        sequence = max((e['sequence'] for e in events), default=0)
        previous_callback_ns = max((round(e['uptime'] * 1_000_000_000) for e in events), default=0)
        for index in range(args.rounds):
            name = 'tap-' + str(index + 1)
            h(name + '-input', 'shell', 'uitest', 'uiInput', 'click',
              args.on_x if current else args.off_x, args.y)
            expected = not current
            start = time.monotonic()
            poll = 0
            while True:
                state, events, frame, post_callback, frames = evidence(name + '-poll-' + str(poll))
                poll += 1
                fresh = [e for e in events if e['sequence'] > sequence]
                if fresh:
                    if len(fresh) != 1 or bool(fresh[0]['isOn']) != expected:
                        raise RuntimeError('duplicate or incorrect native valueChanged')
                    first_frame = post_callback.get(fresh[0]['sequence'])
                    if first_frame and first_frame['sequenceNumber'] > previous_frame:
                        break
                if time.monotonic() - start >= 12:
                    picture = shot(name + '-timeout')
                    result['timeout'] = {'events': fresh, 'state': state, 'frame': frame,
                                         'screenshot': picture.name,
                                         'trackFractions': color_fractions(picture, args.track),
                                         'stateSwatchFractions': color_fractions(picture, args.state_swatch)
                                         if args.state_swatch else None}
                    raise RuntimeError('short tap lacks a presented frame after its callback')
                time.sleep(.5)
            # Capture a settled real frame, not only the structured callback.
            time.sleep(1)
            picture = shot(name)
            state, settled, frame, post_callback, frames = evidence(name + '-settled')
            if [e for e in settled if e['sequence'] > sequence] != fresh:
                raise RuntimeError('late duplicate callback or rotated evidence; preserve logs')
            settled_first = post_callback.get(fresh[0]['sequence'])
            if settled_first and settled_first['sequenceNumber'] > previous_frame:
                first_frame = min(first_frame, settled_first, key=lambda f: f['timestampNs'])
            if first_frame['sequenceNumber'] <= previous_frame:
                result['steps'].append({'expectedOn': expected, 'event': fresh[0],
                    'greenFraction': None, 'screenshot': picture.name,
                    'stateSwatchFractions': None, 'swiftUIBodyPassed': False,
                    'state': state, 'frame': frame,
                    'screenshotSHA256': hashlib.sha256(picture.read_bytes()).hexdigest(),
                    'postCallbackFrame': False, 'passed': False})
                raise RuntimeError('callback arrived, but no post-callback frame was presented')
            roundness = corner_roundness(picture, args.track)
            fraction = color_fractions(picture, args.track)['green']
            thumb = thumb_position(picture, args.track, expected)
            passed = (fraction > .15) == expected and thumb['passed']
            swatch = color_fractions(picture, args.state_swatch) if args.state_swatch else None
            body_passed = swatch_agrees(swatch, expected) if swatch is not None else None
            result['steps'].append({'expectedOn': expected, 'event': fresh[0],
                                    'greenFraction': fraction, 'screenshot': picture.name,
                                    'cornerRoundness': roundness, 'thumb': thumb,
                                    'stateSwatchFractions': swatch, 'swiftUIBodyPassed': body_passed,
                                    'state': state, 'frame': frame, 'postCallbackFrame': True,
                                    'screenshotSHA256': hashlib.sha256(picture.read_bytes()).hexdigest(),
                                    'passed': passed})
            callback_ns = round(fresh[0]['uptime'] * 1_000_000_000)
            result['steps'][-1]['callbackLatency'] = callback_latency(
                latest_log, args.pid, previous_callback_ns, callback_ns)
            release_ns = result['steps'][-1]['callbackLatency']['sourceReleaseNs']
            frame_ns = first_frame['timestampNs']
            result['steps'][-1]['firstObservedFrame'] = first_frame
            result['steps'][-1]['framePacing'] = frame_pacing([
                presented for presented, callback in frames
                if presented['timestampNs'] >= frame_ns])
            result['steps'][-1]['timingNs'] = {
                'releaseToCallback': callback_ns - release_ns if release_ns is not None else None,
                'callbackToObservedFrame': frame_ns - callback_ns,
                'releaseToObservedFrame': frame_ns - release_ns if release_ns is not None else None,
            }
            result['steps'][-1]['paintGrowth'] = (
                state['scenePaints'] - result['initial']['state']['scenePaints'])
            latency_passed = callback_latency_verdict(result['steps'][-1]['callbackLatency'], args.max_callback_ms)
            result['steps'][-1]['callbackLatencyPassed'] = latency_passed
            if args.require_short_recognizer_trace:
                step = result['steps'][-1]
                step['passed'] = False
                trace = short_press_trace(latest_log, args.pid, callback_ns, previous_callback_ns)
                step['shortPressTrace'] = trace
                if not trace['timely']:
                    raise RuntimeError('guest delivery stretched the short tap by more than 150 ms')
                step['passed'] = passed
            if not passed:
                raise RuntimeError('callback changed but native pixels did not')
            if body_passed is False:
                result['steps'][-1]['contentObservation'] = observe_content_latency(
                    {'device': args.device, 'directory': args.output},
                    release_ns, expected, args.state_swatch)
                raise RuntimeError('native Toggle changed but the SwiftUI state swatch did not')
            if args.max_callback_ms is not None and latency_passed is not True:
                raise RuntimeError('callback latency exceeds limit or lacks unique release evidence')
            sequence, current = fresh[0]['sequence'], expected
            previous_callback_ns = callback_ns
            previous_frame = frame['sequenceNumber']
        result['nativeToggleInputAcceptance'] = True
        if args.state_swatch:
            result['swiftUIBodyAcceptance'] = True
        if args.max_callback_ms is not None:
            result['callbackLatencyAcceptance'] = True
    except Exception as error:
        result['failure'] = str(error)
        raise
    finally:
        result['timingSummary'] = timing_summary(result['steps'])
        (args.output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({'hostPid': args.pid, 'rounds': len(result['steps']),
                      'nativeToggleInputAcceptance': result['nativeToggleInputAcceptance']}))


if __name__ == '__main__':
    main()

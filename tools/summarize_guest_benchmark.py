#!/usr/bin/env python3
"""Summarize benchmarkRun traces read from the device."""

import argparse
import json
import math
from pathlib import Path
from statistics import median


def summarize(rows):
    if not rows or rows[0]['event'] != 'ability-created':
        raise ValueError('trace must start with one ability-created event')
    if any(a['observedNs'] > b['observedNs'] for a, b in zip(rows, rows[1:])):
        raise ValueError('trace timestamps are out of order')
    if any(row['event'] == 'ability-created' for row in rows[1:]):
        raise ValueError('benchmark run ID was reused; use a fresh ID for each cold run')

    def first(event):
        return next((row for row in rows if row['event'] == event), None)

    def elapsed(start, end):
        return (end - start) / 1_000_000 if start is not None and end is not None and end >= start else None

    def observed(row):
        return row['observedNs'] if row is not None else None

    frame = first('first-frame-observed')
    ready = first('guest-handle-ready')
    if frame and (not ready or not frame['handle'] or frame['handle'] != ready['handle']):
        raise ValueError('first frame must belong to the guest session started in this run')
    launch = rows[0]['observedNs']
    surface = observed(first('surface-ready'))
    start = observed(first('guest-start-request'))
    presented = frame['frameNs'] if frame else None

    def native_time(event):
        row = first(event)
        if row is None:
            return None
        if not ready or not row['handle'] or row['handle'] != ready['handle']:
            raise ValueError(f'{event} must belong to the guest session started in this run')
        timestamp = row['eventNs']
        if not 0 < timestamp <= row['observedNs']:
            raise ValueError(f'invalid time for {event}')
        return timestamp

    dyld = native_time('dyld-entry')
    entry = native_time('app-entry')
    checkpoints = [value for value in (start, dyld, entry, presented) if value is not None]
    if (dyld is not None or entry is not None) and checkpoints != sorted(checkpoints):
        raise ValueError('native launch milestones are out of order')

    foregrounds = []
    backgrounded = False
    foreground = None
    for row in rows:
        if row['event'] == 'background':
            foreground = None
            backgrounded = True
        elif row['event'] == 'foreground' and backgrounded:
            foreground = {'foregroundNs': row['observedNs'], 'firstAcceptedTouchMs': None}
            foregrounds.append(foreground)
            backgrounded = False
        elif row['event'] == 'touch-up-accepted' and foreground is not None:
            if ready and row['handle'] == ready['handle'] and foreground['firstAcceptedTouchMs'] is None:
                foreground['firstAcceptedTouchMs'] = elapsed(foreground['foregroundNs'], row['observedNs'])

    return {
        'abilityCreatedToSurfaceMs': elapsed(launch, surface),
        'surfaceToGuestStartRequestMs': elapsed(surface, start),
        'guestStartRequestToFirstFrameMs': elapsed(start, presented),
        'guestStartRequestToDyldEntryMs': elapsed(start, dyld),
        'dyldEntryToAppEntryMs': elapsed(dyld, entry),
        'appEntryToFirstFrameMs': elapsed(entry, presented),
        'abilityCreatedToFirstFrameMs': elapsed(launch, presented),
        'frameToObservationMs': elapsed(presented, observed(frame)),
        'foregrounds': foregrounds,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('trace', type=Path, nargs='+')
    args = parser.parse_args()
    try:
        if len({trace.resolve() for trace in args.trace}) != len(args.trace):
            raise ValueError('each trace may be supplied only once')
        runs = []
        for trace in args.trace:
            try:
                rows = [json.loads(line) for line in trace.read_text().splitlines() if line.strip()]
                runs.append(summarize(rows))
            except (KeyError, OSError, TypeError, ValueError) as error:
                raise ValueError(f'{trace}: {error}') from error
        report = runs[0]
        if len(runs) > 1:
            def distribution(values):
                samples = sorted(value for value in values if value is not None)
                return {
                    'samples': len(samples),
                    'missing': len(values) - len(samples),
                    'medianMs': median(samples) if samples else None,
                    'p95Ms': samples[math.ceil(len(samples) * 0.95) - 1] if samples else None,
                }

            timings = {key: distribution([run[key] for run in runs])
                       for key in report if key != 'foregrounds'}
            timings['foregroundToFirstAcceptedTouchMs'] = distribution([
                item['firstAcceptedTouchMs'] for run in runs for item in run['foregrounds']
            ])
            report = {'traces': len(runs), 'timings': timings, 'runs': runs}
        print(json.dumps(report, indent=2))
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()

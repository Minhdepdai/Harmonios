#!/usr/bin/env python3
"""Summarize a single benchmarkRun trace read from the device."""

import argparse
import json
from pathlib import Path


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
        'abilityCreatedToFirstFrameMs': elapsed(launch, presented),
        'frameToObservationMs': elapsed(presented, observed(frame)),
        'foregrounds': foregrounds,
    }


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('trace', type=Path)
    args = parser.parse_args()
    try:
        rows = [json.loads(line) for line in args.trace.read_text().splitlines() if line.strip()]
        print(json.dumps(summarize(rows), indent=2))
    except (KeyError, OSError, TypeError, ValueError) as error:
        parser.exit(1, f'{error}\n')


if __name__ == '__main__':
    main()

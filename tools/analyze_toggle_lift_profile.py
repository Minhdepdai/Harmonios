#!/usr/bin/env python3
"""Count raw hiperf samples in the 24A437 Toggle lift path."""

import argparse
import json
import re
from pathlib import Path


PREFERRED_BASE = 0x180000000
SITES = {
    'lift': 0x1863D71F4,
    'insert_view': 0x18486A198,
    'safe_area': 0x18498FD0C,
    'root_settings': 0x2244440C0,
}


def samples(lines):
    timestamp = None
    frames = set()
    in_sample = raw_chain = False
    for line in lines:
        if line.startswith('record '):
            if timestamp is not None:
                yield timestamp, frames
            timestamp, frames, raw_chain = None, set(), False
            in_sample = line.startswith('record sample:')
        elif not in_sample:
            continue
        elif match := re.fullmatch(r'  time (\d+)\s*', line):
            timestamp = int(match[1])
        elif line.startswith('  callchain nr='):
            raw_chain = True
        elif raw_chain:
            if match := re.fullmatch(r'    (0x[0-9a-fA-F]+)\s*', line):
                frames.add(int(match[1], 16))
            else:
                raw_chain = False
    if timestamp is not None:
        yield timestamp, frames


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('dump', type=Path)
    parser.add_argument('--cache-base', required=True, type=lambda s: int(s, 0))
    parser.add_argument('--start-ns', required=True, type=int)
    parser.add_argument('--end-ns', required=True, type=int)
    args = parser.parse_args()
    if not 0 <= args.start_ns < args.end_ns or args.cache_base <= 0:
        parser.error('expected a positive cache base and ordered time bounds')
    sites = {name: args.cache_base + pc - PREFERRED_BASE for name, pc in SITES.items()}
    counts = dict.fromkeys(sites, 0)
    total = overlap = 0
    with args.dump.open() as stream:
        for timestamp, frames in samples(stream):
            if not args.start_ns <= timestamp < args.end_ns:
                continue
            total += 1
            if sites['lift'] not in frames:
                continue
            for name, pc in sites.items():
                counts[name] += pc in frames
            overlap += sites['insert_view'] in frames and sites['root_settings'] in frames
    if not counts['lift']:
        parser.error('no matching lift frames; check cache build, base and window')
    print(json.dumps({'window_samples': total, 'lift_path_samples': counts,
                      'insert_view_and_root_settings': overlap}, indent=2))


if __name__ == '__main__':
    main()

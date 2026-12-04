#!/usr/bin/env python3
"""Package one captured Toggle shader and its constants as a local C++ include."""

import argparse
from pathlib import Path
import re


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('log', type=Path)
    parser.add_argument('pid', type=int)
    parser.add_argument('handle', type=int)
    parser.add_argument('air', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--allow-live', action='store_true',
                        help='package a complete constant group before its first pipeline failure')
    args = parser.parse_args()
    rows = {}
    failed = False
    pattern = re.compile(r'ordinal=(\d+)/60 key=(fc_\w+) type=(49|50|52|53) bytes=([0-9a-f]+)$')
    for line in args.log.read_text().splitlines():
        fields = line.split(maxsplit=4)
        if len(fields) != 5 or fields[2] != str(args.pid):
            continue
        failed |= line.endswith(f'CA_FETCH_AUDIT failed fragment={args.handle}')
        marker = f'CA_FETCH_AUDIT fragment={args.handle} '
        if marker not in line:
            continue
        row = pattern.fullmatch(line.split(marker, 1)[1])
        if not row:
            parser.error('invalid constant row')
        ordinal, name, kind, raw = row.groups()
        raw = bytes.fromhex(raw)
        if int(ordinal) in rows or len(raw) != {49: 1, 50: 2, 52: 4, 53: 1}[int(kind)]:
            parser.error('duplicate ordinal or invalid constant size')
        rows[int(ordinal)] = (name, kind, raw)
    if (not failed and not args.allow_live) or set(rows) != set(range(60)) or len({row[0] for row in rows.values()}) != 60:
        parser.error('missing failed pipeline or incomplete constant group')
    air = args.air.read_bytes()
    if not air.startswith((b'BC\xc0\xde', b'\xde\xc0\x17\x0b')) or not 0 < len(air) <= 16384:
        parser.error('expected locally generated snapshot AIR')
    with args.output.open('x') as output:
        output.write('static constexpr struct { const char *name; unsigned type, size; uint8_t bytes[4]; } kSnapshotConstants[] = {\n')
        for name, kind, raw in rows.values():
            output.write(f'    {{"{name}", {kind}, {len(raw)}, {{' + ', '.join(map(str, raw)) + '}},\n')
        output.write('};\nstatic constexpr uint8_t kSnapshotAir[] = {\n')
        for i in range(0, len(air), 16):
            output.write('    ' + ', '.join(map(str, air[i:i + 16])) + ',\n')
        output.write('};\n')


if __name__ == '__main__':
    main()

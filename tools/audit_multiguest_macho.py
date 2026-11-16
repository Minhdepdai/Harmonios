#!/usr/bin/env python3
"""Audit the actual signed HAP's Mach-O probe entry and all bridged SVC sites."""
import argparse
import hashlib
import json
from pathlib import Path
import struct
import subprocess
import zipfile

ROOT = Path(__file__).resolve().parents[1]
READELF = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/native/llvm/bin/llvm-readelf'


def audit(hap, output):
    output.mkdir(parents=True, exist_ok=True)
    manifest = json.loads((ROOT / 'artifacts/multiguest-macho/manifest.json').read_text())
    with zipfile.ZipFile(hap) as archive:
        data = archive.read('libs/arm64-v8a/libhm_guest_macho_fixture.so')
    library = output / 'libhm_guest_macho_fixture.so'
    library.write_bytes(data)
    symbols = subprocess.check_output([READELF, '--dyn-syms', str(library)], text=True)
    (output / 'symbols.txt').write_text(symbols)
    line = next(line for line in symbols.splitlines() if line.strip().endswith('hm_guest_macho_entry'))
    entry = int(line.split()[1], 16)
    base = entry - manifest['entryOffset']
    phoff = struct.unpack_from('<Q', data, 32)[0]
    phsize, phcount = struct.unpack_from('<HH', data, 54)
    segments = [struct.unpack_from('<IIQQQQQQ', data, phoff + i * phsize) for i in range(phcount)]
    patches = []
    for offset in manifest['svcPatchFileOffsets']:
        address = base + offset
        segment = next(s for s in segments if s[0] == 1 and s[3] <= address and address + 4 <= s[3] + s[5])
        word = struct.unpack_from('<I', data, segment[2] + address - segment[3])[0]
        if word != 0xd42909a0 or not segment[1] & 1 or segment[1] & 2:
            raise RuntimeError('SVC bridge bytes or executable protection mismatch in packaged ELF')
        patches.append({'machoOffset': offset, 'elfAddress': address,
                        'instruction': hex(word), 'executable': True, 'writable': False})
    if not patches:
        raise RuntimeError('no bridged syscalls in fixture')
    result = {'entryAddress': entry, 'machoBaseAddress': base,
              'sha256': hashlib.sha256(data).hexdigest(), 'patchedSites': patches,
              'sourceSHA256': hashlib.sha256((ROOT / 'tests/multiguest_macho/guest.c').read_bytes()).hexdigest(),
              'passed': True, 'executionVerified': False}
    (output / 'verdict.json').write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps({'passed': True, 'executionVerified': False, 'sites': len(patches)}))


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('hap', type=Path)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    audit(args.hap.resolve(), args.output.resolve())

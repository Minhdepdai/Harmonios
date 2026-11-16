#!/usr/bin/env python3
"""Preserve target bytes while sharing matching APFS blocks with a reference.

Reference is never modified. Creates a clone, changes only differing blocks,
verifies SHA-256, then atomically replaces target. Refuses broad differences.
"""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import subprocess

BLOCK = 1024 * 1024
MAX_CHANGED = 64 * BLOCK


def digest(path):
    with path.open('rb') as stream:
        return hashlib.file_digest(stream, 'sha256').hexdigest()


def deduplicate(reference, target):
    reference, target = reference.resolve(), target.absolute()
    if target.is_symlink() or not target.is_file() or reference == target:
        raise ValueError('target must be a distinct regular file')
    before = shutil.disk_usage(target.parent).free
    if before < 8 * 1024**3 + MAX_CHANGED:
        raise ValueError('insufficient space to preserve 8 GiB reserve')
    expected = digest(target)
    size = target.stat().st_size
    if abs(size - reference.stat().st_size) > MAX_CHANGED:
        raise ValueError('sizes differ too much; not a deduplication candidate')
    temporary = target.with_name(target.name + '.apfs-clone')
    if temporary.exists():
        raise ValueError(f'temporary already exists: {temporary}')
    subprocess.run(['cp', '-c', str(reference), str(temporary)], check=True)
    changed = 0
    try:
        with reference.open('rb') as base, target.open('rb') as original, temporary.open('r+b') as clone:
            offset = 0
            while data := original.read(BLOCK):
                if base.read(len(data)) != data:
                    changed += len(data)
                    if changed > MAX_CHANGED:
                        raise ValueError('more than 64 MiB differs; target preserved')
                    clone.seek(offset)
                    clone.write(data)
                offset += len(data)
            clone.truncate(size)
            clone.flush()
            os.fsync(clone.fileno())
        if digest(temporary) != expected:
            raise ValueError('clone verification failed; target preserved')
        # Detect replacement/edits while reading. Call only with builds stopped.
        if digest(target) != expected:
            raise ValueError('target changed during operation; target preserved')
        shutil.copystat(target, temporary)
        os.replace(temporary, target)
    finally:
        temporary.unlink(missing_ok=True)
    return {'reference': str(reference), 'target': str(target), 'sha256': expected,
            'bytes': size, 'changedBlockBytes': changed,
            'freeBefore': before, 'freeAfter': shutil.disk_usage(target.parent).free}


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('reference', type=Path)
    parser.add_argument('target', type=Path)
    args = parser.parse_args()
    print(json.dumps(deduplicate(args.reference, args.target), indent=2))

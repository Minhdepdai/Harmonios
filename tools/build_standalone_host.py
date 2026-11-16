#!/usr/bin/env python3
"""Build one generated standalone project with a disk reserve and bounded cache cleanup."""
import argparse
import json
from pathlib import Path
import shutil
import subprocess
import os

ROOT = Path(__file__).resolve().parents[1]
HVIGOR = Path('/Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw')
GIB = 1024 ** 3


def build(project):
    project = project.resolve()
    metadata = json.loads((project / 'host.json').read_text())
    if metadata['workspace'] != str(ROOT):
        raise ValueError('project belongs to a different source workspace')
    guest = metadata['guestModule']
    payload = (ROOT / 'ioscache/libs/arm64-v8a/libhm_ioscache.so').stat().st_size if guest else 0
    required = 8 * GIB + (4 * payload if guest else GIB)
    free = shutil.disk_usage(project).free
    if free < required:
        raise ValueError(f'build not started: {free / GIB:.1f} GiB free; '
                         f'{required / GIB:.1f} GiB required including 8 GiB reserve')
    env = dict(os.environ)
    env['PATH'] = '/Applications/DevEco-Studio.app/Contents/tools/node/bin:' + env['PATH']
    env['JAVA_HOME'] = '/Applications/DevEco-Studio.app/Contents/jbr/Contents/Home'
    env['HARMONIOS_TOOLS_BINARY'] = str(ROOT / 'artifacts/bin/harmonios')
    tasks = [('ioscache', 'assembleHsp'), ('hmruntime', 'assembleHsp'), (guest, 'assembleHap')] if guest else [(metadata.get('diagnosticModule', 'entry'), 'assembleHap')]
    for module, task in tasks:
        try:
            with (project / f'build-{module}.log').open('w') as log:
                result = subprocess.run([str(HVIGOR), task, '--mode', 'module', '-p',
                    f'module={module}@default', '-p', 'product=default', '-p',
                    'buildMode=debug', '--no-daemon'], cwd=project, env=env, stdout=log, stderr=subprocess.STDOUT)
            if result.returncode:
                raise ValueError(f'{module} failed; see {project / f"build-{module}.log"}')
        finally:
            # Only generated cache packaging intermediates; preserve all signed outputs.
            cache = project / 'ioscache/build/default'
            shutil.rmtree(cache / 'cache', ignore_errors=True)
            for name in ['ioscache-default-unsigned.hsp', 'ioscache.har', 'ioscache.tgz']:
                (cache / 'outputs/default' / name).unlink(missing_ok=True)
    print(project)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('project', type=Path)
    args = parser.parse_args()
    try:
        build(args.project)
    except (ValueError, OSError) as error:
        parser.exit(1, f'{error}\n')

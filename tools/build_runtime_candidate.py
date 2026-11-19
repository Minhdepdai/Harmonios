#!/usr/bin/env python3
"""Build and freeze a small runtime HSP without installing or stopping an app."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import shutil
import signal
import subprocess
import time
import zipfile

ROOT = Path(__file__).resolve().parents[1]
DEVECO = Path('/Applications/DevEco-Studio.app/Contents')


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        parser.error('9 GiB free required, including 8 GiB reserve')
    output = args.output.resolve()
    output.mkdir(parents=True, exist_ok=False)
    def git(*args, cwd=ROOT):
        return subprocess.check_output(['git', *args], cwd=cwd)
    patch = git('diff', 'HEAD', '--binary')
    (output / 'worktree.patch').write_bytes(patch)
    changed = git('diff', '--name-only', 'HEAD').decode().splitlines()
    untracked = git('ls-files', '--others', '--exclude-standard').decode().splitlines()
    tracked = git('ls-files', '-z').decode().split('\0')
    dirty = set(changed + untracked + ['tools/build_runtime_candidate.py'])
    sources = {}
    for name in sorted(set(tracked) | dirty):
        source = ROOT / name
        if not source.is_file() or (source.name != 'CMakeLists.txt' and source.suffix not in {
                '.c', '.cpp', '.h', '.mm', '.rs', '.ets', '.json5', '.py', '.cmake', '.toml', '.lock'}):
            continue
        # Only source files, never firmware, HAPs, caches or build products.
        data = source.read_bytes()
        if name in dirty:
            target = output / 'sources' / name
            target.parent.mkdir(parents=True, exist_ok=True)
            target.write_bytes(data)
        sources[name] = hashlib.sha256(data).hexdigest()
    command = [str(DEVECO / 'tools/hvigor/bin/hvigorw'), 'assembleHsp', '--mode', 'module',
               '-p', 'module=hmruntime@default', '-p', 'product=default', '-p', 'buildMode=debug', '--no-daemon']
    manifest = {'baseCommit': git('rev-parse', 'HEAD').decode().strip(),
                'hasUncommittedCandidates': bool(patch or untracked),
                'metal2vulkanCommit': git('rev-parse', 'HEAD', cwd=ROOT / 'external_refs/metal2vulkan').decode().strip(),
                'sourceSHA256': sources, 'argv': command, 'installed': False}
    def save():
        (output / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')
    save()
    environment = os.environ.copy()
    environment['PATH'] = str(DEVECO / 'tools/node/bin') + ':' + environment['PATH']
    environment['JAVA_HOME'] = str(DEVECO / 'jbr/Contents/Home')
    environment['HARMONIOS_TOOLS_BINARY'] = str(ROOT / 'artifacts/bin/harmonios')
    with (output / 'build.log').open('w') as log:
        process = subprocess.Popen(command, cwd=ROOT, env=environment, stdout=log,
                                   stderr=subprocess.STDOUT, start_new_session=True)
        manifest['buildPid'] = process.pid
        save()
        while process.poll() is None:
            if shutil.disk_usage(ROOT).free < 8 * 1024**3:
                manifest['cancelReason'] = '8 GiB disk reserve'
                os.killpg(process.pid, signal.SIGTERM)
                try:
                    process.wait(timeout=10)
                except subprocess.TimeoutExpired:
                    os.killpg(process.pid, signal.SIGKILL)
                    process.wait()
                break
            time.sleep(1)
    manifest['buildExitCode'] = process.returncode
    save()
    if process.returncode != 0:
        return 1
    for name, digest in sources.items():
        if hashlib.sha256((ROOT / name).read_bytes()).hexdigest() != digest:
            manifest['sourceChangedDuringBuild'] = name
            save()
            raise RuntimeError('source changed during build; do not deploy this candidate')
    hsp = ROOT / 'hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp'
    with zipfile.ZipFile(hsp) as archive:
        info = json.loads(archive.read('module.json'))
        assert (info['app']['bundleName'], info['app']['versionCode'], info['module']['name']) == (
            'fun.oboard.hamintosh', 1000041, 'hmruntime')
    subprocess.run(['cp', '-c', str(hsp), str(output / 'runtime-1000041.hsp')], check=True)
    manifest['hspSHA256'] = hashlib.sha256(hsp.read_bytes()).hexdigest()
    save()
    print(json.dumps({'buildExitCode': 0, 'hspSHA256': manifest['hspSHA256'], 'installed': False}))
    return 0


if __name__ == '__main__':
    raise SystemExit(main())

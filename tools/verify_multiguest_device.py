#!/usr/bin/env python3
"""Install/run the signed single-host kernel + mapping probe via HDC.

Does not accept full iOS application compatibility; raw results remain separate.
"""
import argparse
import hashlib
import json
from pathlib import Path
import subprocess
import time
import zipfile

HDC = '/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony/toolchains/hdc'


def verify(project, device, output, require_macho=False, require_cache=False, require_memory=False, require_bootstrap=False, require_target=False, require_session=False, require_objc=False):
    project, output = project.resolve(), output.resolve()
    metadata = json.loads((project / 'host.json').read_text())
    if metadata.get('purpose') not in ('multiguest-kernel-probe','single-host-cache-leaf-probe'):
        raise ValueError('only the generated diagnostic probe can be replaced')
    bundle = metadata['bundleName']
    module = metadata.get('diagnosticModule','entry')
    hap = project / f'entry/build/default/outputs/default/{module}-default-signed.hap'
    output.mkdir(parents=True, exist_ok=True)
    def call(name, *args):
        command = [HDC, '-t', device, *map(str, args)]
        result = subprocess.run(command, capture_output=True, text=True, timeout=30)
        text = result.stdout + result.stderr
        (output / (name + '.log')).write_text(text)
        result.check_returncode()
        return text
    with hap.open('rb') as stream:
        package_sha = hashlib.file_digest(stream, 'sha256').hexdigest()
    with zipfile.ZipFile(hap) as archive:
        packaged = json.loads(archive.read('module.json'))
        if packaged['app']['bundleName'] != bundle:
            raise ValueError('signed HAP bundle mismatch')
        manifest = {'hap': str(hap), 'sha256': package_sha, 'bundle': bundle,
                    'versionCode': packaged['app']['versionCode'], 'libraries': []}
        for member in archive.namelist():
            if member.endswith('.so'):
                with archive.open(member) as stream:
                    digest = hashlib.file_digest(stream, 'sha256').hexdigest()
                manifest['libraries'].append({'path': member, 'sha256': digest})
    if require_macho and not any(item['path'].endswith('/libhm_guest_macho_fixture.so') for item in manifest['libraries']):
        raise RuntimeError('signed HAP is missing Mach-O fixture library; device installation was not started')
    if require_bootstrap and not any(item['path'].endswith('/libhm_guest_dyld_fixture.so') for item in manifest['libraries']):
        raise RuntimeError('signed HAP is missing audited dyld fixture; installation was not started')
    (output / 'package.json').write_text(json.dumps(manifest, indent=2) + '\n')
    inventory = None
    if metadata.get('diagnosticModule'):
        dumped = call('bundle-before', 'shell', 'bm', 'dump', '-n', bundle)
        start = dumped.find('{')
        if start < 0:
            raise RuntimeError('existing shared host is not installed; refusing diagnostic-only install')
        inventory = json.loads(dumped[start:])
        if inventory.get('versionCode') != metadata.get('expectedHostVersion'):
            raise RuntimeError('existing host version changed; refusing to replace or downgrade it')
    call('stop', 'shell', 'aa', 'force-stop', bundle)
    installed_modules = inventory.get('hapModuleInfos', inventory.get('hapModulesInfo', [])) if inventory else []
    if any(item.get('name', item.get('moduleName')) == module for item in installed_modules):
        call('replace-diagnostic', 'shell', 'bm', 'uninstall', '-n', bundle, '-m', module, '-k')
    if 'install bundle successfully' not in call('install', 'install', hap):
        raise RuntimeError('installation was not accepted')
    call('wakeup', 'shell', 'power-shell', 'wakeup')
    if 'start ability successfully' not in call('launch', 'shell', 'aa', 'start', '-b', bundle, '-m', module, '-a', 'EntryAbility'):
        raise RuntimeError('ability did not start')
    start = time.monotonic()
    verdict = None
    pid = None
    while time.monotonic() - start < 20:
        processes = call('processes', 'shell', 'ps', '-A', '-o', 'PID,ARGS')
        pid = next((line.split()[0] for line in processes.splitlines() if line.split()[1:] == [bundle]), None)
        log = call('hilog', 'shell', 'hilog', '-x', '-T', 'MultiGuestKernel,MultiGuestKernelUI')
        for line in log.splitlines():
            if 'MultiGuestKernel:' in line and '{"kernel":' in line:
                candidate = json.loads(line[line.index('{"kernel":'):])
                if str(candidate['kernel']['hostPid']) == pid:
                    verdict = candidate
        if verdict:
            break
        time.sleep(1)
    observation = {'device': device, 'pid': pid, 'elapsed': time.monotonic() - start, 'result': verdict}
    (output / 'observation.json').write_text(json.dumps(observation, indent=2) + '\n')
    if verdict:
        call('memory', 'shell', 'hidumper', '--mem', pid)
        smaps = call('smaps', 'shell', 'hidumper', '--mem-smaps', pid, '-v')
        columns = ['sizeKb', 'rssKb', 'pssKb', 'sharedCleanKb', 'sharedDirtyKb',
                   'privateCleanKb', 'privateDirtyKb', 'swapKb', 'swapPssKb']
        rows = []
        for line in smaps.splitlines():
            if line.rstrip().endswith('/libhm_guest_alias_fixture.so'):
                fields = line.split()
                if len(fields) >= 11 and all(field.isdigit() for field in fields[:9]):
                    rows.append(dict(zip(columns, map(int, fields[:9]))))
        sharing = {'rows': rows, 'sharedCleanMappings': sum(row['sharedCleanKb'] > 0 for row in rows),
                   'privateDirtyMappings': sum(row['privateDirtyKb'] > 0 for row in rows),
                   'scope': 'minimal signed fixture only; not Apple cache',
                   'rawProbeClaimsPhysicalMeasurement': False}
        (output / 'fixture-sharing.json').write_text(json.dumps(sharing, indent=2) + '\n')
    print(json.dumps(observation))
    if verdict and 'machoGuests' in verdict:
        if str(verdict['machoGuests'].get('hostPid', pid)) != pid:
            raise RuntimeError('Mach-O and kernel probes did not run in the observed host PID')
    if not verdict or not verdict['kernel'].get('passed') or not verdict['signedCodeAlias'].get('passed') or (require_macho and not verdict.get('machoGuests', {}).get('passed')) or (require_cache and not verdict.get('appleCacheLeaf', {}).get('passed')) or (require_memory and not verdict.get('cacheMemory', {}).get('passed')) or (require_bootstrap and (not verdict.get('cacheMemory', {}).get('passed') or verdict['cacheMemory'].get('bootstrapViews') != 2)) or (require_target and (not verdict.get('cacheMemory', {}).get('passed') or verdict['cacheMemory'].get('targetViews') != 2)) or (require_session and (not verdict.get('guestSessions', {}).get('passed') or not verdict.get('machoGuests', {}).get('sessionGatesUsed'))) or (require_objc and not verdict.get('cacheMemory', {}).get('objcAot', {}).get('passed')):
        raise RuntimeError('probe missing or a component did not pass; inspect separate verdicts')


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('project', type=Path)
    parser.add_argument('--device', required=True)
    parser.add_argument('--output', required=True, type=Path)
    parser.add_argument('--require-macho', action='store_true')
    parser.add_argument('--require-cache', action='store_true')
    parser.add_argument('--require-memory', action='store_true')
    parser.add_argument('--require-bootstrap', action='store_true')
    parser.add_argument('--require-target', action='store_true')
    parser.add_argument('--require-session', action='store_true')
    parser.add_argument('--require-objc', action='store_true')
    args = parser.parse_args()
    verify(args.project, args.device, args.output, args.require_macho, args.require_cache, args.require_memory, args.require_bootstrap, args.require_target, args.require_session, args.require_objc)

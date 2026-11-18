#!/usr/bin/env python3
"""Stage owned fixture variants into existing generated guest modules, saving recovery inputs."""
import argparse
import hashlib
import json
import plistlib
import shutil
import subprocess
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
MODULES = {'A': 'guest_dualcountera_1c93fad6', 'B': 'guest_dualcounterb_42a2bb6f'}
p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--tags', choices=['A','B'], nargs='+', default=['A','B'])
p.add_argument('--input', type=Path, required=True)
p.add_argument('--backup', type=Path, required=True)
a = p.parse_args()
if shutil.disk_usage(ROOT).free < 8 * 1024**3:
    raise SystemExit('8 GiB disk reserve')
if a.backup.exists():
    raise SystemExit('refusing to overwrite recovery evidence')
inputs = json.loads((a.input / 'manifest.json').read_text())
plan = []
for tag in dict.fromkeys(a.tags):
    module = MODULES[tag]
    entry = next(x for x in inputs['apps'] if x['tag'] == tag)
    source = a.input / ('DualCounter' + tag + '.app')
    info = plistlib.loads((source / 'Info.plist').read_bytes())
    target = ROOT / 'apps' / module / 'src/main/resources/rawfile/target'
    previous = json.loads((target / 'manifest.json').read_text())
    expected = 'org.harmonios.dualcounter.' + tag.lower()
    if info['CFBundleIdentifier'] != expected or previous['bundleId'] != expected:
        raise SystemExit('fixture identity mismatch')
    executable = source / info['CFBundleExecutable']
    digest = hashlib.sha256(executable.read_bytes()).hexdigest()
    if digest != entry['executableSha256']:
        raise SystemExit('fixture executable hash mismatch')
    if not (ROOT / 'apps' / module / '.harmonios-generated').is_file():
        raise SystemExit('refusing non-generated module')
    plan.append((tag, module, source, target, previous, entry))

def clone(source, destination):
    subprocess.run(['cp', '-c', str(source), str(destination)], check=True)
    return str(destination)

a.backup.mkdir(parents=True)
for tag, module, source, target, previous, entry in plan:
    shutil.copytree(target, a.backup / (tag + '-target'), copy_function=clone)
    hap = ROOT / 'apps' / module / 'build/default/outputs/default' / (module + '-default-signed.hap')
    if hap.exists():
        clone(hap, a.backup / (tag + '-original.hap'))
    shutil.rmtree(target / 'bundle')
    shutil.copytree(source, target / 'bundle', copy_function=clone)
    clone(source / previous['executable'], target / 'executable')
    # APFS clones can retain an old mtime. Ninja must repack restored bytes.
    (target / 'executable').touch()
    previous['sha256'] = entry['executableSha256']
    previous['sourceIPA'] = entry['ipa']
    previous['bundleFiles'] = sorted(str(x.relative_to(source)) for x in source.rglob('*') if x.is_file())
    (target / 'manifest.json').write_text(json.dumps(previous, indent=2) + '\n')
(a.backup / 'staged-inputs.json').write_text(json.dumps(inputs, indent=2) + '\n')
print(json.dumps({'buttonStyle': inputs['buttonStyle'], 'backup': str(a.backup), 'modules': {tag:MODULES[tag] for tag in a.tags}}))

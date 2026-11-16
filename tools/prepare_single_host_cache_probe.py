#!/usr/bin/env python3
"""Prepare a diagnostic feature HAP in the existing host, reusing its installed cache.
No new app bundle or multi-GB HSP is built. Uses the existing host signing config.
"""
import json
from pathlib import Path
import shutil
import subprocess
from prepare_standalone_host import copy_source

ROOT = Path(__file__).resolve().parents[1]
SOURCE = ROOT / 'artifacts/standalone-hosts/fun.oboard.harmonios.probea'
OUTPUT = ROOT / 'artifacts/single-host-cache-probe'
if shutil.disk_usage(ROOT).free < 9 * 1024**3:
    raise SystemExit('9 GiB free required including 8 GiB reserve')
if OUTPUT.exists():
    raise SystemExit(f'refusing to overwrite {OUTPUT}; update generated sources explicitly')
OUTPUT.mkdir(parents=True)
for name in ['AppScope', 'entry', 'hvigor']:
    copy_source(SOURCE / name, OUTPUT / name)
for name in ['hvigorfile.ts','oh-package.json5','local.properties']:
    shutil.copy2(SOURCE / name, OUTPUT / name)
(OUTPUT/'oh_modules').symlink_to((ROOT/'oh_modules').resolve(),target_is_directory=True)
node='/Applications/DevEco-Studio.app/Contents/tools/node/bin/node'
# Keep signing material only inside the ignored local project; never print it.
script="const fs=require('fs'); const j=require(process.argv[1]); process.stdout.write(JSON.stringify(j.parse(fs.readFileSync(process.argv[2],'utf8'))));"
json5=ROOT/'artifacts/deveco-cli/node_modules/json5'
profile=json.loads(subprocess.check_output([node,'-e',script,str(json5),str(ROOT/'build-profile.json5')]))
profile['modules']=[{'name':'multiguestdiag','srcPath':'./entry','targets':[{'name':'default','applyToProducts':['default']}]}]
(OUTPUT/'build-profile.json5').write_text(json.dumps(profile,indent=2))
app=json.loads((ROOT/'AppScope/app.json5').read_text())
assert app['app']['bundleName']=='fun.oboard.hamintosh'
(OUTPUT/'AppScope/app.json5').write_text(json.dumps(app,indent=2))
p=OUTPUT/'entry/src/main/module.json5';manifest=json.loads(p.read_text());manifest['module']['name']='multiguestdiag';manifest['module']['type']='feature'
for ability in manifest['module']['abilities']:ability.pop('skills',None)
p.write_text(json.dumps(manifest,indent=2))
p=OUTPUT/'entry/build-profile.json5';config=json.loads(p.read_text());config['buildOption']['externalNativeOptions']['arguments']+= ' -DHM_CACHE_LEAF_PROBE=ON -DHM_CACHE_MEMORY_PROBE=ON';p.write_text(json.dumps(config,indent=2))
(OUTPUT/'entry/src/main/cpp/CMakeLists.txt').write_text((ROOT/'tests/multiguest_kernel/CMakeLists.txt').read_text())
types=OUTPUT/'entry/src/main/cpp/types/libmultiguest_kernel'
link=OUTPUT/'entry/oh_modules/libmultiguest_kernel.so';link.parent.mkdir(exist_ok=True);link.symlink_to(types)
(OUTPUT/'host.json').write_text(json.dumps({'bundleName':app['app']['bundleName'],'guestModule':None,'workspace':str(ROOT),'purpose':'single-host-cache-leaf-probe','diagnosticModule':'multiguestdiag','expectedHostVersion':app['app']['versionCode'],'largeInputs':'installed ioscache HSP is reused; no library copied'},indent=2))
print(OUTPUT)

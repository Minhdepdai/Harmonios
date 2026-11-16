#!/usr/bin/env python3
"""Turn an existing generated, signed small probe into a single-host kernel check.

Preserves its signing config. No Apple cache or per-guest application is added.
"""
import argparse
import json
from pathlib import Path
import shutil

ROOT = Path(__file__).resolve().parents[1]


def write(path, data):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(data, indent=2) + '\n')


def prepare(project):
    project = project.resolve()
    metadata = json.loads((project / 'host.json').read_text())
    if metadata.get('guestModule') or metadata.get('workspace') != str(ROOT):
        raise ValueError('requires a generated lightweight probe from this workspace')
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        raise ValueError('requires 9 GiB free including 8 GiB reserve')
    entry = project / 'entry'
    app = json.loads((project / 'AppScope/app.json5').read_text())
    app['app']['versionCode'] += 1
    write(project / 'AppScope/app.json5', app)
    manifest = json.loads((entry / 'src/main/module.json5').read_text())
    manifest['module']['requestPermissions'] = [{'name': 'ohos.permission.INTERNET'}]
    write(entry / 'src/main/module.json5', manifest)
    cpp = entry / 'src/main/cpp'
    cpp.mkdir(parents=True, exist_ok=True)
    shutil.copy2(ROOT / 'tests/multiguest_kernel/CMakeLists.txt', cpp / 'CMakeLists.txt')
    write(entry / 'build-profile.json5', {'apiType': 'stageMode', 'buildOption': {
        'externalNativeOptions': {'path': './src/main/cpp/CMakeLists.txt',
            'arguments': f'-DHM_ROOT={ROOT}', 'cppFlags': '', 'abiFilters': ['arm64-v8a']}},
        'targets': [{'name': 'default'}]})
    types = cpp / 'types/libmultiguest_kernel'
    types.mkdir(parents=True, exist_ok=True)
    (types / 'index.d.ts').write_text('export const run: () => Promise<string>;\n')
    write(types / 'oh-package.json5', {'name': 'libmultiguest_kernel.so', 'version': '1.0.0', 'types': './index.d.ts'})
    write(entry / 'oh-package.json5', {'name': 'entry', 'version': '1.0.0', 'dependencies': {
        'libmultiguest_kernel.so': 'file:./src/main/cpp/types/libmultiguest_kernel'}})
    link = entry / 'oh_modules/libmultiguest_kernel.so'
    link.parent.mkdir(exist_ok=True)
    if not link.exists():
        link.symlink_to(types)
    (entry / 'src/main/ets/EntryAbility.ets').write_text("""import { UIAbility } from '@kit.AbilityKit';
import { window } from '@kit.ArkUI';
export default class EntryAbility extends UIAbility {
  onWindowStageCreate(stage: window.WindowStage): void {
    stage.getMainWindowSync().setWindowKeepScreenOn(true).catch((error: Error) => {});
    stage.loadContent('pages/Index');
  }
}
""")
    (entry / 'src/main/ets/pages/Index.ets').write_text("""import { run } from 'libmultiguest_kernel.so';
import { hilog } from '@kit.PerformanceAnalysisKit';
@Entry
@Component
struct Index {
  @State status: string = 'Testing two logical processes';
  aboutToAppear(): void {
    run().then((result: string) => {
      this.status = result;
      hilog.info(0x484d, 'MultiGuestKernelUI', '%{public}s', result);
    }).catch((error: Error) => { this.status = String(error); });
  }
  build() {
    Column() { Text(this.status).fontSize(12) }
      .width('100%').height('100%').justifyContent(FlexAlign.Center).padding(20)
  }
}
""")
    metadata['purpose'] = 'multiguest-kernel-probe'
    write(project / 'host.json', metadata)
    print(project)


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('project', type=Path)
    args = parser.parse_args()
    prepare(args.project)

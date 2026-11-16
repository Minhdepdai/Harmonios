#!/usr/bin/env python3
"""Prepare a separate Harmony bundle without copying the Apple cache or Rust build.

Default: a tiny signing/process probe. --guest MODULE uses an already staged
normal guest with the verified shared native runtime. Generated projects contain
no signing credentials; configure automatic signing in DevEco before deployment.
"""
import argparse
import json
from pathlib import Path
import re
import shutil

ROOT = Path(__file__).resolve().parents[1]


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(json.dumps(value, indent=2) + '\n')


def copy_source(source, destination):
    shutil.copytree(source, destination, ignore=shutil.ignore_patterns(
        'build', '.cxx', '.hvigor', 'oh_modules', 'libs', '.DS_Store'))


def link(source, destination):
    if not source.exists():
        raise ValueError(f'missing input: {source}')
    destination.parent.mkdir(parents=True, exist_ok=True)
    destination.symlink_to(source.resolve(), target_is_directory=source.is_dir())


def prepare(bundle, output, guest=None):
    if not re.fullmatch(r'[A-Za-z][A-Za-z0-9_]*(?:\.[A-Za-z][A-Za-z0-9_]*){2,}', bundle):
        raise ValueError('bundle must be a Harmony reverse-domain identifier')
    if bundle == 'fun.oboard.hamintosh':
        raise ValueError('standalone host must have a distinct bundle name')
    if output.exists():
        raise ValueError(f'refusing to overwrite {output}')
    if guest and not re.fullmatch(r'guest_[a-z0-9_]+', guest):
        raise ValueError('guest must name an already generated module')
    source = ROOT / 'apps' / guest if guest else None
    if source and not (source / '.harmonios-generated').is_file():
        raise ValueError('guest module has not been staged by harmonios install')
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        raise ValueError('preparation requires 9 GiB free including the 8 GiB reserve')
    output.mkdir(parents=True)
    copy_source(ROOT / 'AppScope', output / 'AppScope')
    app = json.loads((ROOT / 'AppScope/app.json5').read_text())
    app['app'].update(bundleName=bundle, versionCode=1000000, versionName='1.0.0')
    write(output / 'AppScope/app.json5', app)
    for filename in ['hvigorfile.ts', 'oh-package.json5', 'local.properties']:
        shutil.copy2(ROOT / filename, output / filename)
    copy_source(ROOT / 'hvigor', output / 'hvigor')
    link(ROOT / 'oh_modules', output / 'oh_modules')
    module = guest or 'entry'
    modules = [module]
    if guest:
        # Copy only small sources. Large immutable libraries remain one host copy.
        copy_source(source, output / 'apps' / guest)
        guest_dir = output / 'apps' / guest
        shutil.copy2(ROOT / 'templates/apphost/src/main/cpp/CMakeLists.txt',
                     guest_dir / 'src/main/cpp/CMakeLists.txt')
        native = {'externalNativeOptions': {
            'path': './src/main/cpp/CMakeLists.txt',
            'arguments': f'-DHM_ROOT={ROOT} -DHM_HOST_BUNDLE_ID={bundle}',
            'cppFlags': '', 'abiFilters': ['arm64-v8a']},
            'resOptions': {'copyCodeResource': {'enable': False}}}
        write(guest_dir / 'build-profile.json5', {'apiType': 'stageMode',
              'buildOption': native, 'targets': [{'name': 'default'}]})
        manifest = json.loads((guest_dir / 'src/main/module.json5').read_text())
        manifest['module']['type'] = 'entry'
        for ability in manifest['module']['abilities']:
            ability.pop('isolationProcess', None)
        write(guest_dir / 'src/main/module.json5', manifest)
        runner = guest_dir / 'src/main/ets/pages/AppRunner.ets'
        runner_text = runner.read_text()
        start = runner_text.index('  private guestActiveChanged(): void {')
        end = runner_text.index('  private targetAppChanged(): void {', start)
        runner.write_text(runner_text[:start] +
            "  private guestActiveChanged(): void {\n"
            "    // A separate bundle owns this runtime. Switching applications\n"
            "    // must not cancel its guest workers. OS background policy still applies.\n"
            "    hilog.info(0x484d, 'StandaloneHost', 'guest foreground=%{public}s', String(this.guestActive));\n"
            "  }\n\n" + runner_text[end:])
        modules = ['ioscache', 'hmruntime', module]
        for shared in modules[:2]:
            copy_source(ROOT / shared, output / shared)
            write(output / shared / 'build-profile.json5', {'apiType': 'stageMode',
                  'buildOption': {}, 'targets': [{'name': 'default'}]})
        libraries = {
            'hmruntime': ROOT / 'hmruntime/build/default/intermediates/libs/default/arm64-v8a',
            'ioscache': ROOT / 'ioscache/libs/arm64-v8a'}
        for shared, directory in libraries.items():
            files = sorted(directory.glob('*.so'))
            if not files:
                raise ValueError(f'no built libraries in {directory}')
            for library in files:
                link(library, output / shared / 'libs/arm64-v8a' / library.name)
        for shared in modules[:2]:
            link(output / shared, guest_dir / 'oh_modules' / shared)
        link(output / 'ioscache', output / 'hmruntime/oh_modules/ioscache')
        link(guest_dir / 'src/main/cpp/types/libhm_load_probe',
             guest_dir / 'oh_modules' / f'libhm_load_probe_{module}.so')
    else:
        entry = output / 'entry'
        copy_source(ROOT / 'templates/apphost/src/main/resources', entry / 'src/main/resources')
        write(entry / 'src/main/resources/base/profile/main_pages.json', {'src': ['pages/Index']})
        write(entry / 'oh-package.json5', {'name': 'entry', 'version': '1.0.0', 'dependencies': {}})
        shutil.copy2(ROOT / 'templates/apphost/hvigorfile.ts', entry / 'hvigorfile.ts')
        write(entry / 'build-profile.json5', {'apiType': 'stageMode', 'buildOption': {},
              'targets': [{'name': 'default'}]})
        write(entry / 'src/main/module.json5', {'module': {'name': 'entry', 'type': 'entry',
              'mainElement': 'EntryAbility', 'deviceTypes': ['phone', 'tablet'],
              'deliveryWithInstall': True, 'installationFree': False, 'pages': '$profile:main_pages',
              'abilities': [{'name': 'EntryAbility', 'srcEntry': './ets/EntryAbility.ets',
                  'label': '$string:GuestAbility_label', 'icon': '$media:startIcon',
                  'startWindowIcon': '$media:startIcon',
                  'startWindowBackground': '$color:start_window_background', 'exported': True,
                  'launchType': 'singleton', 'skills': [{'entities': ['entity.system.home'],
                  'actions': ['ohos.want.action.home']}]}]}})
        ets = entry / 'src/main/ets'
        (ets / 'pages').mkdir(parents=True)
        (ets / 'EntryAbility.ets').write_text("import { UIAbility } from '@kit.AbilityKit';\n"
            "import { window } from '@kit.ArkUI';\n"
            "export default class EntryAbility extends UIAbility {\n"
            "  onWindowStageCreate(stage: window.WindowStage): void { stage.loadContent('pages/Index'); }\n}\n")
        (ets / 'pages/Index.ets').write_text("import { hilog } from '@kit.PerformanceAnalysisKit';\n"
            "@Entry\n@Component\nstruct Index {\n  @State count: number = 0;\n"
            "  aboutToAppear(): void { hilog.info(0x484d, 'StandaloneHost', 'created " + bundle + "'); }\n"
            "  build() { Column({ space: 20 }) {\n    Text('" + bundle + "')\n"
            "    Text(`Counter ${this.count}`)\n"
            "    Button('Increment').onClick(() => { this.count += 1; })\n"
            "  }.width('100%').height('100%').justifyContent(FlexAlign.Center) }\n}\n")
    write(output / 'build-profile.json5', {'app': {'signingConfigs': [], 'products': [{
        'name': 'default', 'targetSdkVersion': '26.0.0', 'compatibleSdkVersion': '26.0.0',
        'runtimeOS': 'HarmonyOS', 'buildOption': {'nativeCompiler': 'BiSheng',
        'strictMode': {'caseSensitiveCheck': True, 'useNormalizedOHMUrl': True}}}],
        'buildModeSet': [{'name': 'debug'}, {'name': 'release'}]},
        'modules': [{'name': name, 'srcPath': f'./apps/{name}' if name == guest else f'./{name}',
                     'targets': [{'name': 'default', 'applyToProducts': ['default']}]} for name in modules]})
    write(output / 'host.json', {'bundleName': bundle, 'guestModule': guest,
          'workspace': str(ROOT), 'signingConfigured': False,
          'purpose': 'guest-host' if guest else 'signing-and-process-probe',
          'largeInputs': 'symlinked; do not mutate or remove the source workspace'})
    return output


if __name__ == '__main__':
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--bundle', required=True)
    parser.add_argument('--guest')
    parser.add_argument('--output', type=Path)
    args = parser.parse_args()
    destination = args.output or ROOT / 'artifacts/standalone-hosts' / args.bundle
    try:
        print(prepare(args.bundle, destination.resolve(), args.guest))
    except (ValueError, OSError) as error:
        parser.exit(1, f'{error}\n')

#!/usr/bin/env python3
"""Generate and execute Apple's extract_right wire codec on macOS.

Requires an existing hermeticbuild/apple_mig checkout at MIG_REVISION and an
installed Xcode SDK. Generated Apple sources stay in the evidence directory;
this tool does not install, reboot, or send Mach messages to a guest.
"""
import argparse
import hashlib
import json
from pathlib import Path
import shutil
import subprocess

ROOT = Path(__file__).resolve().parents[1]
MIG_REVISION = 'ace2b84201d22a6a6f7bfeced344078ff8a13f04'


def digest(path):
    return hashlib.sha256(path.read_bytes()).hexdigest()


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--mig-root', type=Path, required=True)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    if shutil.disk_usage(ROOT).free < 9 * 1024**3:
        parser.error('9 GiB free required, including 8 GiB reserve')
    mig = args.mig_root.resolve()
    revision = subprocess.check_output(['git', '-C', str(mig), 'rev-parse', 'HEAD'], text=True).strip()
    if revision != MIG_REVISION:
        parser.error('unexpected MIG revision')
    subprocess.run(['git', '-C', str(mig), 'diff', '--exit-code', 'HEAD'], check=True, stdout=subprocess.DEVNULL)
    out = args.output.resolve()
    out.mkdir(parents=True, exist_ok=False)
    manifest = {'migRevision': revision, 'migSourceURL': 'https://github.com/hermeticbuild/apple_mig',
                'operations': [], 'codecSendsKernelMessages': False,
                'nativeReferenceUsesOnlyOwnPorts': True}

    def save():
        (out / 'manifest.json').write_text(json.dumps(manifest, indent=2) + '\n')

    def run(name, command):
        manifest['operations'].append({'name': name, 'argv': command})
        save()
        result = subprocess.run(command, cwd=out, capture_output=True, text=True)
        (out / (name + '.log')).write_text(result.stdout + result.stderr)
        manifest['operations'][-1]['exitCode'] = result.returncode
        save()
        result.check_returncode()
        return result.stdout

    sdk = Path(subprocess.check_output(['xcrun', '--sdk', 'macosx', '--show-sdk-path'], text=True).strip())
    source = sdk / 'usr/include/mach/mach_port.defs'
    text = source.read_text()
    start = text.index('routine mach_port_extract_right(')
    end = text.index(');', start) + 2
    # Preserve the original file notices with the verbatim routine declaration.
    definitions = (text[:text.index('subsystem')] +
                   'subsystem HMPort 3215;\nServerPrefix hm_oracle_;\n'
                   '#include <mach/std_types.defs>\n#include <mach/mach_types.defs>\n' +
                   text[start:end] + '\n')
    (out / 'extract.defs').write_text(definitions)
    # Build the pinned generator from its checked-in parser/lexer. No autotools,
    # parser regeneration, extra target directory, or network checkout needed.
    sources = ['error', 'global', 'header', 'mig', 'routine', 'server',
               'statement', 'string', 'type', 'user', 'utils', 'lexxer', 'parser']
    inputs = [mig / 'migcom.tproj' / (name + '.c') for name in sources]
    manifest.update(sdk=str(sdk), sdkDefsSHA256=digest(source),
                    oracleSHA256=digest(ROOT / 'tests/mig_extract_right_oracle.c'),
                    generatorSources={str(p.relative_to(mig)): digest(p) for p in inputs})
    run('build-mig', ['xcrun', 'clang', '-O2', '-DMIG_VERSION="bootstrap_cmds-138"',
                     '-I', str(mig / 'migcom.tproj'), *map(str, inputs), '-o', str(out / 'migcom')])
    # mig.sh honors MIGCOM; use the freshly compiled, pinned binary.
    run('generate', ['env', 'MIGCOM=' + str(out / 'migcom'), 'bash', str(mig / 'migcom.tproj/mig.sh'),
                     '-isysroot', str(sdk), '-arch', 'arm64', '-user', 'extractUser.c',
                     '-server', 'extractServer.c', '-header', 'extract.h',
                     '-sheader', 'extractServer.h', 'extract.defs'])
    run('build-oracle', ['xcrun', 'clang', '-arch', 'arm64', '-Wall', '-Wextra', '-I', str(out),
                         str(out / 'extractServer.c'), str(ROOT / 'tests/mig_extract_right_oracle.c'),
                         '-o', str(out / 'oracle')])
    result = json.loads(run('run-oracle', [str(out / 'oracle')]))
    (out / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
    native_source = ROOT / 'tests/mach_send_once_reference.c'
    manifest['nativeReferenceSHA256'] = digest(native_source)
    run('build-native-reference', ['xcrun', 'clang', '-arch', 'arm64', '-Wall', '-Wextra',
                                  str(native_source), '-o', str(out / 'native-reference')])
    native = json.loads(run('run-native-reference', [str(out / 'native-reference')]))
    (out / 'native-reference.json').write_text(json.dumps(native, indent=2) + '\n')
    manifest['generatedSHA256'] = {p.name: digest(p) for p in out.glob('extract*')}
    manifest['binarySHA256'] = {name: digest(out / name) for name in ['oracle', 'migcom', 'native-reference']}
    save()
    # Only successful binaries owned by this invocation are removed.
    (out / 'oracle').unlink()
    (out / 'migcom').unlink()
    (out / 'native-reference').unlink()
    print(json.dumps(result))


if __name__ == '__main__':
    main()

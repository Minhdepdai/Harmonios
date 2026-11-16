#!/usr/bin/env python3
"""Build a freestanding iOS Mach-O, bridge its SVC sites and use the existing AOT packer.
This probe has no Apple frameworks/dyld; it is not full UIKit acceptance.
"""
from pathlib import Path
import hashlib
import json
import shutil
import struct
import subprocess
ROOT = Path(__file__).resolve().parents[1]
OUT = ROOT / 'artifacts/multiguest-macho'
if shutil.disk_usage(ROOT).free < 9 * 1024**3:
    raise SystemExit('9 GiB free required including 8 GiB reserve')
OUT.mkdir(parents=True, exist_ok=True)
clang = '/Applications/Xcode.app/Contents/Developer/Toolchains/XcodeDefault.xctoolchain/usr/bin/clang'
sdk=subprocess.check_output(['xcrun','--sdk','iphoneos','--show-sdk-path'],text=True).strip()
subprocess.run([clang, '-isysroot', sdk, '-target', 'arm64-apple-ios27.0', '-nostdlib', '-ffreestanding',
    '-fno-builtin', '-fno-stack-protector', '-mno-outline-atomics', '-O1',
    '-lSystem', '-Wl,-e,_guest_main', '-Wl,-no_fixup_chains', str(ROOT/'tests/multiguest_macho/guest.c'),
    '-o', str(OUT/'ConcurrentGuest')], check=True)
original = (OUT/'ConcurrentGuest').read_bytes()
b = bytearray(original)
assert struct.unpack_from('<I',b)[0] == 0xfeedfacf
commands = struct.unpack_from('<I',b,16)[0]
p=32; patches=[]; base=None; entry=None; text_size=None; dependencies=[]; undefined=None
for _ in range(commands):
    cmd,size=struct.unpack_from('<II',b,p)
    if cmd == 0x19:
        name=bytes(b[p+8:p+24]).rstrip(b'\0')
        va,span,offset,length=struct.unpack_from('<QQQQ',b,p+24)
        if name==b'__TEXT':base=va;text_size=length
        sections=struct.unpack_from('<I',b,p+64)[0]
        for i in range(sections):
            s=p+72+i*80
            length,offset=struct.unpack_from('<QI',b,s+40)
            flags=struct.unpack_from('<I',b,s+64)[0]
            if flags & 0x80000400:
                for at in range(offset,offset+length,4):
                    if struct.unpack_from('<I',b,at)[0]==0xd4001001:
                        struct.pack_into('<I',b,at,0xd42909a0);patches.append(at)
    elif cmd==0x80000028:entry=struct.unpack_from('<Q',b,p+8)[0]
    elif cmd in [0xc,0x18,0x1f,0x80000018,0x8000001f]:
        nameOffset=struct.unpack_from('<I',b,p+8)[0]
        dependencies.append(bytes(b[p+nameOffset:p+size]).split(b'\0')[0].decode())
    elif cmd==0xb:undefined=struct.unpack_from('<I',b,p+28)[0]
    p+=size
assert undefined == 0, "fixture may not have undefined symbol bindings"
assert base is not None and entry is not None and entry < text_size and patches
(OUT/'ConcurrentGuest.bridged').write_bytes(b)
subprocess.run([str(ROOT/'artifacts/bin/harmonios'),'pack-macho',str(OUT/'ConcurrentGuest.bridged'),str(OUT),'--role','bootstrap'],check=True)
# Export the existing packed Mach-O's function entry without adding a host code stub.
(OUT/'entry.S').write_text(f'.global hm_guest_macho_entry\n.set hm_guest_macho_entry, hm_bootstrap_image + {entry}\n')
# .set to an external symbol is not always retained by the assembler. Append to
# the defining translation unit so the alias is owned by the same object.
with (OUT/'packed_bootstrap.S').open('a') as stream:
    stream.write((OUT/'entry.S').read_text())
report={'originalSHA256':hashlib.sha256(original).hexdigest(),'bridgedSHA256':hashlib.sha256(b).hexdigest(),
    'entryOffset':entry,'svcPatchFileOffsets':patches,'dependencies':dependencies,'undefinedSymbols':undefined,'platform':'arm64 iOS27',
    'guestSource':str(ROOT/'tests/multiguest_macho/guest.c'),'guestSourceSHA256':hashlib.sha256((ROOT/'tests/multiguest_macho/guest.c').read_bytes()).hexdigest(),'appleCodeSignaturePreservedAfterBridging':False,
    'executionAuthorization':'bridged bytes will be packaged into a signed Harmony ELF/HAP',
    'fullIOSAppAcceptance':False}
(OUT/'manifest.json').write_text(json.dumps(report,indent=2)+'\n');print(json.dumps(report))

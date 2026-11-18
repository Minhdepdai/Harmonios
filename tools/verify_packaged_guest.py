#!/usr/bin/env python3
"""Verify a guest HAP's raw hash and native Mach-O UUID identity witness.

UUID presence is an image-identity witness, not a proof of every AOT transform
or a device-side readback of all HAP bytes.
"""
import argparse
import hashlib
import json
import struct
import zipfile

def macho_uuid(data):
    if len(data) < 32 or struct.unpack_from('<I', data)[0] != 0xfeedfacf:
        raise ValueError('expected a thin little-endian 64-bit Mach-O')
    count, command_bytes = struct.unpack_from('<II', data, 16)
    limit = 32 + command_bytes
    if count > 4096 or limit > len(data):
        raise ValueError('invalid Mach-O command range')
    offset = 32
    for _ in range(count):
        if offset + 8 > limit:
            raise ValueError('truncated Mach-O command')
        command, size = struct.unpack_from('<II', data, offset)
        if size < 8 or offset + size > limit:
            raise ValueError('invalid Mach-O command size')
        if command == 0x1b:
            if size < 24:
                raise ValueError('truncated LC_UUID')
            return data[offset+8:offset+24]
        offset += size
    raise ValueError('guest has no LC_UUID identity witness')

def inspect_guest_package(path, module):
    with zipfile.ZipFile(path) as archive:
        raw = archive.read('resources/rawfile/target/executable')
        manifest = json.loads(archive.read('resources/rawfile/target/manifest.json'))
        native_name = 'libs/arm64-v8a/libhm_target_' + module + '.so'
        native = archive.read(native_name)
    digest = hashlib.sha256(raw).hexdigest()
    if manifest.get('sha256') != digest:
        raise ValueError('packaged executable does not match its manifest SHA256')
    identity = macho_uuid(raw)
    if identity not in native:
        raise ValueError('native target UUID does not match packaged raw input; repack stale AOT outputs')
    return {'sourceImageUuid':identity.hex(), 'sourceExecutableSHA256':digest,
            'nativeTargetSHA256':hashlib.sha256(native).hexdigest(),
            'identityWitness':'raw LC_UUID found in packaged target ELF'}

if __name__ == '__main__':
    p = argparse.ArgumentParser(description=__doc__)
    p.add_argument('hap')
    p.add_argument('--module', required=True)
    a = p.parse_args()
    print(json.dumps(inspect_guest_package(a.hap, a.module), indent=2))

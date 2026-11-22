#!/usr/bin/env python3
"""Convert an audited CA destination mix into a dual-source host probe."""

import argparse
from pathlib import Path
import re
import subprocess
import tempfile


def lower(ir, snapshot=False):
    def one(pattern, text=ir):
        matches = list(re.finditer(pattern, text, re.M))
        if len(matches) != 1:
            raise ValueError(f"expected exactly one match: {pattern}")
        return matches[0]

    entry = one(r'^define <\{ <4 x half> \}> @(fixed_frag_lph_cpf|TbdsXhfc_Icir_Isrc)\((.*)\) ([^\n]+) \{\n([\s\S]*?)^\}')
    name, parameters, attrs, body = entry.groups()
    if len(re.findall(r'^define ', ir, re.M)) != 1:
        raise ValueError('expected one specialized entry and no other definitions')
    dest = one(r'^!(\d+) = !\{i32 (\d+), !"air.render_target", i32 0, !"air.arg_type_name", !"half4", !"air.arg_name", !"dest_0"\}$')
    node, ordinal = dest.groups()
    slot = int(ordinal)
    args = parameters.split(', ')
    if args[slot] != f'<4 x half> noundef %{slot}':
        raise ValueError('unexpected destination argument')
    if len(re.findall(rf'%{slot}\b', body)) != 1:
        raise ValueError('destination is used outside the final mix')
    tail = one(
        rf'^  (%\d+) = tail call fast <4 x half> @air\.mix\.v4f16\(<4 x half> (%\d+), <4 x half> %{slot}, <4 x half> (%\d+)\) #\d+\n'
        r'  (%\d+) = insertvalue <\{ <4 x half> \}> undef, <4 x half> \1, 0\n'
        r'  ret <\{ <4 x half> \}> \4\n\Z', body)
    _, sample, weight, _ = tail.groups()
    one(rf'^  {weight} = shufflevector <4 x half> %\d+, <4 x half> undef, <4 x i32> <i32 3, i32 3, i32 3, i32 3>$', body)
    if snapshot:
        position = one(r'^!\d+ = !\{i32 0, !"air.position", [^\n]+, !"air.arg_unused"\}$')
        if re.search(r'!"air.texture", !"air.location_index", i32 31,', ir):
            raise ValueError('snapshot texture slot already occupied')
        lookup = (
            '  %snapshot.xy = shufflevector <4 x float> %0, <4 x float> poison, <2 x i32> <i32 0, i32 1>\n'
            '  %snapshot.coord = call <2 x i32> @air.convert.u.v2i32.f.v2f32(<2 x float> %snapshot.xy)\n'
            '  %snapshot.sampler = call ptr addrspace(2) @air.get_read_sampler()\n'
            f'  %snapshot.texel = call {{ <4 x half>, i8 }} @air.read_texture_2d.v4f16(ptr addrspace(1) %{slot}, ptr addrspace(2) %snapshot.sampler, <2 x i32> %snapshot.coord, <2 x i32> zeroinitializer, i32 0, i32 1)\n'
            '  %snapshot.color = extractvalue { <4 x half>, i8 } %snapshot.texel, 0\n'
        )
        args[slot] = f'ptr addrspace(1) %{slot}'
        patched = body[:tail.start()] + lookup + tail[0].replace(f'<4 x half> %{slot},', '<4 x half> %snapshot.color,', 1)
        replacement = f'define <{{ <4 x half> }}> @hm_ca_fetch_snapshot({", ".join(args)}) {attrs} {{\n{patched}}}'
        ir = ir[:entry.start()] + replacement + ir[entry.end():]
        ir = ir.replace(position[0], position[0].replace(', !"air.arg_unused"', ''), 1)
        ir = ir.replace(dest[0], f'!{node} = !{{i32 {slot}, !"air.texture", !"air.location_index", i32 31, i32 1, !"air.read", !"air.arg_type_name", !"texture2d<half, read>", !"air.arg_name", !"snapshot"}}', 1)
        ir = ir.replace(f'!{{ptr @{name}, ', '!{ptr @hm_ca_fetch_snapshot, ', 1)
        return ir + (
            '\ndeclare <2 x i32> @air.convert.u.v2i32.f.v2f32(<2 x float>)\n'
            'declare ptr addrspace(2) @air.get_read_sampler()\n'
            'declare { <4 x half>, i8 } @air.read_texture_2d.v4f16(ptr addrspace(1), ptr addrspace(2), <2 x i32>, <2 x i32>, i32, i32)\n'
        )
    output_type = '<{ <4 x half>, <4 x half> }>'
    body = body[:tail.start()] + (
        f'  %blend.color = insertvalue {output_type} undef, <4 x half> {sample}, 0\n'
        f'  %blend.output = insertvalue {output_type} %blend.color, <4 x half> {weight}, 1\n'
        f'  ret {output_type} %blend.output\n'
    )
    del args[slot]

    def renumber(match):
        value = int(match[2])
        return match[1] + str(value - (value > slot))

    params = re.sub(r'(%)(\d+)\b', renumber, ', '.join(args))
    body = re.sub(r'(%)(\d+)\b', renumber, body)
    body = re.sub(r'^( *)(\d+)(?=:)', renumber, body, flags=re.M)
    # Name the probe explicitly so it cannot pick up the original blend state.
    replacement = f'define {output_type} @hm_ca_fetch_dual({params}) {attrs} {{\n{body}}}'
    ir = ir[:entry.start()] + replacement + ir[entry.end():]
    fragment = one(r'^!air.fragment = !\{!(\d+)\}$')[1]
    binding = one(rf'^!{fragment} = !\{{ptr @{name}, !(\d+), !(\d+)\}}$', ir)
    outputs, inputs = binding.groups()
    input_list = one(rf'^!{inputs} = !\{{([^}}]+)\}}$', ir)
    fields = input_list[1].split(', ')
    if fields[slot] != f'!{node}':
        raise ValueError('destination ABI index mismatch')
    for i, field in enumerate(fields):
        if i > slot:
            old = one(rf'^{field} = !\{{i32 {i}, ', ir)[0]
            ir = ir.replace(old, f'{field} = !{{i32 {i - 1}, ', 1)
    del fields[slot]
    ir = ir.replace(input_list[0], f'!{inputs} = !{{{", ".join(fields)}}}', 1)
    output_list = one(rf'^!{outputs} = !\{{!(\d+)\}}$', ir)
    one(rf'^!{output_list[1]} = !\{{!"air.render_target", i32 0, i32 0, ', ir)
    extra = max(map(int, re.findall(r'^!(\d+) =', ir, re.M))) + 1
    ir = ir.replace(output_list[0], f'!{outputs} = !{{!{output_list[1]}, !{extra}}}', 1)
    ir = ir.replace(binding[0], f'!{fragment} = !{{ptr @hm_ca_fetch_dual, !{outputs}, !{inputs}}}', 1)
    return ir + f'\n!{extra} = !{{!"air.render_target", i32 0, i32 1, !"air.arg_type_name", !"half4", !"air.arg_name", !"weight"}}\n'


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('input', type=Path)
    parser.add_argument('output', type=Path)
    parser.add_argument('--snapshot', action='store_true', help='read destination from texture slot 31')
    parser.add_argument('--llvm-bin', type=Path, default=Path('/opt/homebrew/opt/llvm/bin'))
    args = parser.parse_args()
    if args.output.exists():
        parser.error('output already exists')
    ir = subprocess.check_output([args.llvm_bin / 'llvm-dis', args.input, '-o', '-'], text=True)
    try:
        rewritten = lower(ir, args.snapshot)
    except ValueError as error:
        parser.error(str(error))
    with tempfile.TemporaryDirectory(prefix='harmonios-dual-', dir=args.output.parent) as temp:
        assembled = Path(temp) / 'corner.air'
        subprocess.run([args.llvm_bin / 'llvm-as', '-o', assembled], input=rewritten, text=True, check=True)
        args.output.hardlink_to(assembled)


if __name__ == '__main__':
    main()

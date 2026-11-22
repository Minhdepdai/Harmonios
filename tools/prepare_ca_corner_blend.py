#!/usr/bin/env python3
"""Prepare the macOS rounded-clip probe's fixed-blend AIR control."""

import argparse
from pathlib import Path
import re
import subprocess
import tempfile


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("input", type=Path, help="locally dumped TbdsXc_Icir_Isrc AIR")
    parser.add_argument("output", type=Path, help="new AIR file for HM_CA_CORNER_BLEND_AIR")
    parser.add_argument("--llvm-bin", type=Path, default=Path("/opt/homebrew/opt/llvm/bin"))
    args = parser.parse_args()
    if args.output.exists():
        parser.error("output already exists")

    ir = subprocess.check_output([args.llvm_bin / "llvm-dis", args.input, "-o", "-"], text=True)
    entries = re.findall(r"^define .*?@([^\s(]+)\(", ir, re.M)
    if entries != ["TbdsXc_Icir_Isrc"]:
        parser.error("expected only the specialized non-fetch circle fragment entry")
    mix = re.compile(
        r"^  (%\d+) = tail call fast <4 x half> @air\.mix\.v4f16\("
        r"<4 x half> (%\d+), <4 x half> splat \(half 0xH7E00\), <4 x half> (%\d+)\) #\d+\n"
        r"(?=  %\d+ = insertvalue <\{ <4 x half> \}> undef, <4 x half> \1, 0\n)",
        re.M,
    )

    def replace(match):
        result, sample, weight = match.groups()
        return (
            f"  %corner.src_weight = fsub <4 x half> splat (half 0xH3C00), {weight}\n"
            f"  %corner.src = fmul <4 x half> {sample}, %corner.src_weight\n"
            "  %corner.alpha = extractelement <4 x half> %corner.src_weight, i64 3\n"
            f"  {result} = insertelement <4 x half> %corner.src, half %corner.alpha, i64 3\n"
        )

    patched, count = mix.subn(replace, ir)
    if count != 1:
        parser.error("expected exactly one destination-sentinel mix feeding the color output")
    with tempfile.TemporaryDirectory(prefix="harmonios-corner-", dir=args.output.parent) as temp:
        assembled = Path(temp) / "corner.air"
        subprocess.run([args.llvm_bin / "llvm-as", "-o", assembled], input=patched, text=True, check=True)
        # Publish only complete bytecode and do not replace an existing input.
        args.output.hardlink_to(assembled)


if __name__ == "__main__":
    main()

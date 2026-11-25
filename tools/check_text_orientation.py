#!/usr/bin/env python3
"""Tell whether a line of text in a screenshot is upside down.

A rendered line of text is not vertically symmetric: lowercase letters carry
more ink in the x-height band, capitals and ascenders reach above it, and
descenders drop below. Turned over, that profile reverses. Measuring the ink
distribution over the top and bottom halves of a text band is therefore enough
to say which way up it is, without needing to recognise the letters.

The tool takes a screenshot, a rectangle around one line of text, and prints the
ink profile together with a verdict. It is meant for the settings screen's
statistic labels, which this project renders the wrong way up while the labels
beside them read normally.
"""

from __future__ import annotations

import argparse
import sys
from pathlib import Path

from PIL import Image

# A pixel counts as ink when it differs from the row's most common colour by more
# than this in any channel. Text sits on a flat background in this app, so the
# background is unambiguous.
INK_DELTA = 60


def ink_rows(image: Image.Image, box: tuple[int, int, int, int]) -> list[int]:
    """Count ink pixels per row inside `box`."""
    region = image.crop(box).convert("RGB")
    width, height = region.size
    pixels = region.load()
    counts = [0] * height
    for y in range(height):
        # The row's background is its most common colour.
        seen: dict[tuple[int, int, int], int] = {}
        for x in range(width):
            colour = pixels[x, y]
            seen[colour] = seen.get(colour, 0) + 1
        background = max(seen, key=seen.get)
        ink = 0
        for x in range(width):
            r, g, b = pixels[x, y]
            if (abs(r - background[0]) > INK_DELTA or abs(g - background[1]) > INK_DELTA
                    or abs(b - background[2]) > INK_DELTA):
                ink += 1
        counts[y] = ink
    return counts


def profile(counts: list[int]) -> dict[str, float]:
    """Summarise where the ink sits vertically.

    The sign that survives measurement is the baseline: an upright line of text
    ends in a dense row of glyph bottoms, so its last sixth of the band carries
    about a fifth of the ink. Turned over, that dense row sits at the top and the
    bottom sixth is nearly empty because it is above the tallest ascender.

    Comparing ink above and below the midline does *not* work: a capital G and a
    descender in the same line ("Guest B", whose g drops) put more ink below the
    midline than above, which made an upright line look inverted.
    """
    height = len(counts)
    if height < 6:
        return {"top": 0.0, "bottom": 0.0, "edge": 0.0, "total": 0.0}
    total = float(sum(counts))
    step = height // 6
    top_sixth = float(sum(counts[:step]))
    bottom_sixth = float(sum(counts[height - step:]))
    # How much more crowded the leading edge is than the trailing one, as a
    # fraction of the whole line. An upright line has its baseline at the bottom,
    # so the bottom sixth is the fuller of the two.
    edge = (top_sixth - bottom_sixth) / total if total else 0.0
    return {"top": top_sixth, "bottom": bottom_sixth, "edge": edge, "total": total}


def main(argv: list[str]) -> int:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("image", type=Path, help="screenshot to inspect")
    parser.add_argument("--box", type=int, nargs=4, required=True,
                        metavar=("X", "Y", "W", "H"),
                        help="rectangle around one line of text")
    parser.add_argument("--min-ink", type=int, default=200,
                        help="refuse to judge a box with less ink than this")
    parser.add_argument("--json", action="store_true", help="print the numbers only")
    args = parser.parse_args(argv)

    if not args.image.is_file():
        print(f"no such image: {args.image}", file=sys.stderr)
        return 2
    x, y, w, h = args.box
    if w <= 0 or h <= 0:
        print("box needs a positive size", file=sys.stderr)
        return 2
    image = Image.open(args.image)
    if x < 0 or y < 0 or x + w > image.width or y + h > image.height:
        print(f"box {args.box} lies outside {image.size}", file=sys.stderr)
        return 2

    counts = ink_rows(image, (x, y, x + w, y + h))
    result = profile(counts)
    if result["total"] < args.min_ink:
        print(f"only {result['total']:.0f} ink pixels, raise the box or lower --min-ink",
              file=sys.stderr)
        return 3

    if args.json:
        print(f'{{"edge": {result["edge"]:.4f}, "top": {result["top"]:.0f}, '
              f'"bottom": {result["bottom"]:.0f}}}')
        return 0

    print(f"ink in the top sixth: {result['top']:.0f}")
    print(f"ink in the bottom sixth: {result['bottom']:.0f}")
    print(f"leading edge bias: {result['edge']:+.4f}")
    # An upright line ends on its baseline, so the bottom sixth is full. A turned
    # over line puts that dense row at the top instead.
    if result["edge"] < -0.04:
        print("verdict: upright")
        return 0
    if result["edge"] > 0.04:
        print("verdict: upside down")
        return 1
    print("verdict: inconclusive (the two edges are similarly full)")
    return 4


if __name__ == "__main__":
    raise SystemExit(main(sys.argv[1:]))

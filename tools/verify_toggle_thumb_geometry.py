#!/usr/bin/env python3
"""Check a resting white toggle thumb against measured track geometry.

Supply physical screenshot coordinates from the guest layer/asset evidence.
This gate checks vertical alignment/containment only, not gestures or glass.
Diameter is reported separately: the on/off assets can have different cores.
"""
import argparse
import json
import math
from pathlib import Path
from PIL import Image


def measure(image, track, thumb_x, radius, tolerance=2):
    x, y, width, height = track
    if width <= 0 or height <= 0 or radius <= 0 or tolerance < 0:
        raise ValueError('positive track size/radius and nonnegative tolerance required')
    column = round(thumb_x)
    low, high = math.ceil(y), math.ceil(y + height) - 1
    if not (0 <= x < x + width <= image.width and 0 <= low <= high < image.height
            and x <= column < x + width):
        raise ValueError('track and thumb column must lie inside screenshot')
    pixels = image.convert('RGB')
    runs, start = [], None
    for row in range(low, high + 2):
        white = row <= high and min(pixels.getpixel((column, row))) >= 249
        if white and start is None:
            start = row
        elif not white and start is not None:
            runs.append((start, row - 1))
            start = None
    # Ignore isolated JPEG/edge pixels; a disk's central chord spans its diameter.
    candidates = [r for r in runs if r[1] - r[0] + 1 >= radius]
    if not candidates:
        return {'passed': False, 'reason': 'no white thumb chord', 'whiteRuns': runs}
    first, last = max(candidates, key=lambda r: r[1] - r[0])
    contained = first > low and last < high
    center = (first + last) / 2 if contained else first + radius
    expected = y + height / 2
    diameter_error = abs(last - first + 1 - 2 * radius)
    result = {'passed': contained and abs(center - expected) <= tolerance,
              'track': list(track), 'thumbColumn': column, 'whiteChord': [first, last],
              'contained': contained, 'centerY': center, 'expectedCenterY': expected,
              'verticalErrorPixels': center - expected,
              'diameterErrorPixels': diameter_error, 'tolerancePixels': tolerance,
              'scope': 'resting thumb vertical geometry; not toggle or Liquid Glass acceptance'}
    return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument('--image', type=Path, required=True)
    parser.add_argument('--track', type=float, nargs=4, required=True, metavar=('X', 'Y', 'W', 'H'))
    parser.add_argument('--thumb-x', type=float, required=True)
    parser.add_argument('--radius', type=float, required=True)
    parser.add_argument('--tolerance', type=float, default=2)
    parser.add_argument('--output', type=Path, required=True)
    args = parser.parse_args()
    with Image.open(args.image) as image:
        result = measure(image, args.track, args.thumb_x, args.radius, args.tolerance)
    result['image'] = str(args.image.resolve())
    args.output.parent.mkdir(parents=True, exist_ok=True)
    args.output.write_text(json.dumps(result, indent=2) + '\n')
    print(json.dumps(result))
    raise SystemExit(0 if result['passed'] else 1)


if __name__ == '__main__':
    main()

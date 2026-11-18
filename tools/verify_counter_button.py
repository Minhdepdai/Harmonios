#!/usr/bin/env python3
"""Check the fixed Counter button's upright title and corner pixels in a raw screenshot.

Only image analysis: no screenshot or displayed pixels are rewritten. Does not
certify Liquid Glass, input delivery or general UIKit compatibility.
"""
import argparse
import hashlib
import io
import json
import re
import shutil
import subprocess
from pathlib import Path
from PIL import Image

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--screenshot', type=Path, required=True)
p.add_argument('--output', type=Path, required=True)
p.add_argument('--shape', choices=['legacy', 'rounded'], required=True)
p.add_argument('--scale', type=float, default=3.5)
a = p.parse_args()
if not 0 < a.scale <= 8:
    p.error('invalid display scale')
if shutil.disk_usage(a.output.parent).free < 8 * 1024**3:
    raise SystemExit('8 GiB disk reserve')
a.output.mkdir(exist_ok=False)
image = Image.open(a.screenshot).convert('RGB')
box = tuple(round(x * a.scale) for x in (20, 300, 300, 364))
if box[2] > image.width or box[3] > image.height:
    raise SystemExit('fixed Counter rectangle outside screenshot')
button = image.crop(box)
stream = io.BytesIO()
button.save(stream, format='PNG')
ocr = subprocess.run(['tesseract', 'stdin', 'stdout', '--psm', '7'],
                     input=stream.getvalue(), capture_output=True, timeout=30)
(a.output / 'ocr.txt').write_bytes(ocr.stdout)
(a.output / 'ocr.log').write_bytes(ocr.stderr)
ocr.check_returncode()
text = ocr.stdout.decode()
upright = 'addoneclick' in re.sub('[^a-z]', '', text.lower())
w, h = button.size
patch = max(2, round(a.scale * 2))
background = image.getpixel((box[0] - patch * 2, box[1] + h // 2))
def is_white(rgb):
    return min(rgb) > 225
corners = []
for x, y in [(0, 0), (w-patch, 0), (0, h-patch), (w-patch, h-patch)]:
    pixels = [button.getpixel((x+dx, y+dy)) for dy in range(patch) for dx in range(patch)]
    corners.append({'whiteFraction': sum(is_white(c) for c in pixels) / len(pixels),
                    'backgroundFraction': sum(max(abs(c[i]-background[i]) for i in range(3)) < 35
                                              for c in pixels) / len(pixels)})
center_white = is_white(button.getpixel((w // 2, h // 4)))
rounded = center_white and all(c['backgroundFraction'] >= .85 for c in corners)
legacy = center_white and all(c['whiteFraction'] >= .85 for c in corners)
shape_ok = rounded if a.shape == 'rounded' else legacy
result = {'screenshot': str(a.screenshot.resolve()),
          'sha256': hashlib.sha256(a.screenshot.read_bytes()).hexdigest(),
          'scope': 'Fixed Counter title orientation and corner pixels; not Glass or input acceptance',
          'rectangle': box, 'displayScale': a.scale, 'ocr': text, 'uprightTitle': upright,
          'expectedShape': a.shape, 'cornerSamples': corners, 'roundedCorners': rounded,
          'legacyCorners': legacy, 'buttonAppearanceAcceptance': bool(upright and shape_ok),
          'liquidGlassAcceptance': False, 'fullGoalAcceptance': False}
(a.output / 'result.json').write_text(json.dumps(result, indent=2) + '\n')
print(json.dumps(result))
raise SystemExit(0 if result['buttonAppearanceAcceptance'] else 1)

#!/usr/bin/env python3
"""Measure stripe edge spread inside/outside the Counter glass diagnostic.

A background edge observation alone never certifies Liquid Glass or refraction.
The source screenshot is read without modification.
"""
import argparse
import hashlib
import json
import statistics
import shutil
from pathlib import Path
from PIL import Image

p = argparse.ArgumentParser(description=__doc__)
p.add_argument('--screenshot', required=True)
p.add_argument('--output', required=True)
p.add_argument('--scale', type=float, default=3.5)
a = p.parse_args()
if shutil.disk_usage(Path(a.output).parent).free < 8 * 1024**3:
    raise SystemExit('8 GiB disk reserve')
image = Image.open(a.screenshot).convert('RGB')
if not 0 < a.scale <= 8 or round(384*a.scale) >= image.height or round(300*a.scale) >= image.width:
    p.error('fixed diagnostic geometry does not fit')
def profile(y):
    row = round(y*a.scale)
    return [sum(.2126*r+.7152*g+.0722*b for r,g,b in
                [image.getpixel((x, row+dy)) for dy in range(-2,3)]) / 5
            for x in range(image.width)]
def edges(values):
    rows = []
    for i in range(3,18):
        x = round((20+i*14)*a.scale)
        reach = round(6*a.scale)
        left = statistics.mean(values[x-reach:x-reach+4])
        right = statistics.mean(values[x+reach-3:x+reach+1])
        delta = right-left
        width = None
        if abs(delta) >= 8:
            normalized = [(values[z]-left)/delta for z in range(x-reach, x+reach+1)]
            def crossing(level):
                for n in range(1,len(normalized)):
                    before, after = normalized[n-1:n+1]
                    if before <= level <= after and after > before:
                        return n-1+(level-before)/(after-before)
                return None
            low, high = crossing(.1), crossing(.9)
            if low is not None and high is not None:
                width = high-low
        rows.append({'x':x, 'contrast':abs(delta), 'edgeWidth10to90Pixels':width})
    return rows
outside, inside = edges(profile(285)), edges(profile(350))
def median(rows,key):
    values = [r[key] for r in rows if r[key] is not None]
    return statistics.median(values) if values else None
out_width, in_width = median(outside,'edgeWidth10to90Pixels'), median(inside,'edgeWidth10to90Pixels')
out_contrast, in_contrast = median(outside,'contrast'), median(inside,'contrast')
if out_contrast < 160 or in_width is None or out_width is None or in_contrast < 8:
    classification = 'inconclusive_background_or_opacity'
elif in_width > out_width+3:
    classification = 'broadened_background_edges_observed'
else:
    classification = 'sharp_background_edges_remain_visible'
result = {'scope':'Fixed diagnostic stripe edges; does not certify full glass, refraction, policies or input',
          'screenshot':a.screenshot, 'sha256':hashlib.sha256(Path(a.screenshot).read_bytes()).hexdigest(),
          'outsideYPoints':285,'insideYPoints':350,'displayScale':a.scale,
          'outsideMedianContrast':out_contrast,'insideMedianContrast':in_contrast,
          'outsideMedianEdgeWidthPixels':out_width,'insideMedianEdgeWidthPixels':in_width,
          'classification':classification,'outsideEdges':outside,'insideEdges':inside,
          'liquidGlassAcceptance':False,'fullGoalAcceptance':False}
with open(a.output,'x') as f:json.dump(result,f,indent=2);f.write('\n')
print(json.dumps({k:result[k] for k in ['classification','outsideMedianContrast','insideMedianContrast','outsideMedianEdgeWidthPixels','insideMedianEdgeWidthPixels']}))

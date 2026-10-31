#!/usr/bin/env python3
"""Reprocess existing native PNG evidence; never launches or rebuilds apps."""
import hashlib
import json
import sys
from collections import Counter
from pathlib import Path

from PIL import Image

from analyze_screenshot import DEFINITIONS, analyze_screenshot, counts

RENDER_NAMES = ("window-layer.png", "window-hierarchy.png", "content-layer.png", "content-hierarchy.png")


def observe(path, image=None):
    raw = path.read_bytes()
    if image is None:
        image = Image.open(path)
        image.load()
    rgba = image.convert("RGBA")
    exact = Counter(rgba.getdata())
    total = rgba.width * rgba.height
    return {
        "file": path.name,
        "sha256": hashlib.sha256(raw).hexdigest() if image is None else hashlib.sha256(raw).hexdigest(),
        "pixelSize": {"width": rgba.width, "height": rgba.height},
        "pixelCounts": counts(rgba),
        "topExactRGBAColors": [
            {"rgba": list(color), "count": count, "fraction": count / total if total else 0}
            for color, count in exact.most_common(16)
        ],
        "exactRGBAColorCount": len(exact),
    }


def diagnostic_path(run):
    return next((path for path in (
        run / "native" / "diagnostics.json",
        run / "native" / "diagnostics" / "diagnostics.json",
        run / "native" / "Documents" / "diagnostics" / "diagnostics.json",
    ) if path.is_file()), None)


def main():
    if len(sys.argv) != 2:
        raise SystemExit("Usage: reprocess.py ARTIFACT_NATIVE_DIRECTORY")
    root = Path(sys.argv[1]).resolve()
    for variant in "ABC":
        run = root / "runs" / variant
        diagnostic = diagnostic_path(run)
        screenshot = run / "device-screenshot.png"
        if diagnostic is None or not screenshot.is_file():
            print(f"{variant}: missing diagnostics or physical screenshot", file=sys.stderr)
            continue
        analysis = run / "screenshot-analysis.json"
        analyze_screenshot(diagnostic, screenshot, analysis)
        screen_analysis = json.loads(analysis.read_text())
        box = screen_analysis["contentCropPixels"]
        crop_box = (box["left"], box["top"], box["right"], box["bottom"])
        native = diagnostic.parent
        renders = {}
        for name in RENDER_NAMES:
            path = native / name
            if path.is_file():
                renders[name] = observe(path)
        image = Image.open(screenshot)
        image.load()
        document = {
            "schemaVersion": 1,
            "variant": variant,
            "definitions": DEFINITIONS,
            "nativeRenders": renders,
            "physicalScreen": {
                "full": observe(screenshot),
                "contentCrop": observe(screenshot, image.crop(crop_box)),
                "contentCropPixels": screen_analysis["contentCropPixels"],
            },
            "evidenceBoundary": "Native offscreen renders and physical-screen pixels are separate. Exact colors and black safe-area coverage are preserved; pureRed is not required for native SwiftUI Color.red.",
        }
        (run / "color-observations.json").write_text(json.dumps(document, indent=2, sort_keys=True) + "\n")
        crop_counts = document["physicalScreen"]["contentCrop"]["pixelCounts"]
        print(f"{variant}: redDominant={crop_counts['redDominantFraction']:.6%} pureRed={crop_counts['pureRedFraction']:.6%} black={crop_counts['blackFraction']:.6%}")


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Count physical-device screen pixels without conflating offscreen renders."""
import hashlib
import json
import math
import sys
from pathlib import Path

from PIL import Image

DEFINITIONS = {
    "pureRed": "a>=240, r>=240, g<=15, b<=15; informational subset of redDominant",
    "redDominant": "a>=240, r>=240, g<=100, b<=100; includes native SwiftUI Color.red RGBA(255,66,70)",
    "blue": "a>=240, r<=15, g<=15, b>=240",
    "black": "a>=240, r<=15, g<=15, b<=15",
    "white": "a>=240, r>=240, g>=240, b>=240",
    "other": "remaining pixels, including transparency and anti-aliasing",
}


def counts(image):
    result = {key: 0 for key in ("pureRed", "redDominant", "blue", "black", "white", "other")}
    for r, g, b, a in image.convert("RGBA").getdata():
        if a >= 240 and r >= 240 and g <= 100 and b <= 100:
            result["redDominant"] += 1
            if g <= 15 and b <= 15:
                result["pureRed"] += 1
        elif a >= 240 and r <= 15 and g <= 15 and b >= 240:
            result["blue"] += 1
        elif a >= 240 and r <= 15 and g <= 15 and b <= 15:
            result["black"] += 1
        elif a >= 240 and r >= 240 and g >= 240 and b >= 240:
            result["white"] += 1
        else:
            result["other"] += 1
    result["total"] = image.width * image.height
    total = result["total"]
    for key in ("pureRed", "redDominant", "blue", "black", "white", "other"):
        result[f"{key}Fraction"] = result[key] / total if total else 0
    # Backward-compatible aliases: these mean pure red, not red-dominant.
    result["red"] = result["pureRed"]
    result["redFraction"] = result["pureRedFraction"]
    result["definitions"] = DEFINITIONS
    return result


def analyze_screenshot(diagnostic_path, screenshot_path, output_path):
    diagnostic = json.loads(diagnostic_path.read_text())
    screenshot_bytes = screenshot_path.read_bytes()
    image = Image.open(screenshot_path)
    image.load()
    screen = diagnostic["scene"]["screenBounds"]
    rect = diagnostic["content"]["rectInScreen"]
    sx = image.width / screen["width"]
    sy = image.height / screen["height"]
    box = (
        math.floor((rect["x"] - screen["x"]) * sx),
        math.floor((rect["y"] - screen["y"]) * sy),
        math.ceil((rect["x"] - screen["x"] + rect["width"]) * sx),
        math.ceil((rect["y"] - screen["y"] + rect["height"]) * sy),
    )
    document = {
        "schemaVersion": 2,
        "variant": diagnostic["variant"],
        "source": "xcrun devicectl device capture screenshot (actual physical-device screen)",
        "screenshotFile": screenshot_path.name,
        "screenshotSHA256": hashlib.sha256(screenshot_bytes).hexdigest(),
        "screenshotPixelSize": {"width": image.width, "height": image.height},
        "pointToPixelScale": {"x": sx, "y": sy},
        "contentCropPixels": {"left": box[0], "top": box[1], "right": box[2], "bottom": box[3]},
        "fullScreenPixelCounts": counts(image),
        "contentCropPixelCounts": counts(image.crop(box)),
        "caveat": "This screenshot is screen evidence; native diagnostics.json render entries are offscreen evidence. redDominant and pureRed are reported separately; black safe-area pixels are not recolored or excluded.",
    }
    output_path.write_text(json.dumps(document, indent=2, sort_keys=True) + "\n")


def main():
    if len(sys.argv) != 4:
        raise SystemExit("Usage: analyze_screenshot.py diagnostics.json screenshot.png output.json")
    diagnostic_path, screenshot_path, output_path = map(Path, sys.argv[1:])
    analyze_screenshot(diagnostic_path, screenshot_path, output_path)


if __name__ == "__main__":
    main()

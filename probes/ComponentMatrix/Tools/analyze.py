"""Feature checks on the actual component ROI; never equates an opaque frame with content."""
from pathlib import Path
import json
import re
import subprocess
from PIL import Image


def pixels(image):
    return image.get_flattened_data() if hasattr(image, "get_flattened_data") else image.getdata()


def component_box(events, size, name="primary"):
    targets = [e for e in events if e.get("event") == "target" and e.get("name") == name]
    geometries = [e for e in events if e.get("event") == "geometry"]
    if not targets or not geometries:
        return None
    logical = geometries[-1].get("window", [])
    if len(logical) != 2 or min(logical) <= 0:
        return None
    rect = targets[-1].get("rect", [])
    if len(rect) != 4:
        return None
    sx, sy = size[0] / logical[0], size[1] / logical[1]
    x, y, w, h = rect
    return [max(0, round(x * sx)), max(0, round(y * sy)), min(size[0], round((x + w) * sx)), min(size[1], round((y + h) * sy))]


def features(case, image_path, events, ocr):
    image = Image.open(image_path).convert("RGB")
    box = component_box(events, image.size)
    if not box or box[2] <= box[0] or box[3] <= box[1]:
        return {"status": "unverified", "reason": "missing valid guest component/window geometry"}
    region = image.crop(box)
    count = region.width * region.height
    red = green = blue = dark = nonwhite = 0
    for r, g, b in pixels(region):
        red += r > 180 and g < 130 and b < 130
        green += g > 150 and r < 140 and b < 140
        blue += b > 170 and r < 140 and g < 160
        dark += max(r, g, b) < 140
        nonwhite += min(r, g, b) < 220
    rates = {name: value / count for name, value in [("red", red), ("green", green), ("blue", blue), ("dark", dark), ("nonwhite", nonwhite)]}
    name = case.split(".")[-1]
    expected_text = {"text": "Hello " + ("UIKit" if case.startswith("uikit") else "SwiftUI"),
                     "button": "Tap me", "textfield": "Type here", "navigation": "Push detail",
                     "table": "Row", "list": "Row", "toggle": "Enable"}.get(name)
    recognized = []
    ocr_error = None
    inset = min(10, max(0, min(region.size) // 8))
    interior = region.crop((inset, inset, region.width - inset, region.height - inset))
    flat_interior = all(high - low <= 32 for low, high in interior.getextrema())
    if expected_text and not flat_interior:
        x0, y0, x1, y1 = box
        command = [str(ocr), str(image_path), str(x0 / image.width), str(1 - y1 / image.height),
                   str((x1 - x0) / image.width), str((y1 - y0) / image.height)]
        try:
            result = subprocess.run(command, capture_output=True, text=True, timeout=5)
            if result.returncode == 0:
                recognized = json.loads(result.stdout)
            else:
                ocr_error = result.stderr or "OCR failed"
        except subprocess.TimeoutExpired:
            ocr_error = "native Vision OCR timed out; text cannot be verified automatically"
    normalize = lambda s: re.sub(r"[^\w]", "", s).lower()
    text_match = expected_text is not None and normalize(expected_text) in normalize(" ".join(recognized))
    chinese_match = "鸿蒙" in " ".join(recognized) if name == "text" else None
    def sample_color(fx, fy):
        return region.getpixel((min(region.width-1, int(fx*region.width)), min(region.height-1, int(fy*region.height))))
    shape_corners = [sample_color(x,y) for x,y in ((.01,.01),(.99,.01),(.01,.99),(.99,.99))]
    corners_clipped = all(not (g > 150 and r < 140 and b < 140) for r,g,b in shape_corners)
    gradient_samples = [sample_color(x,.5) for x in (.1,.5,.9)]
    gradient_continuous = gradient_samples[0][0] > gradient_samples[0][2] and gradient_samples[2][2] > gradient_samples[2][0] and min(gradient_samples[1][0],gradient_samples[1][2]) > 80
    checker_matches = sum(max(range(3), key=lambda k: sample_color((x+.5)/6,(y+.5)/6)[k]) == (x+y)%3 for x in range(6) for y in range(6))
    if expected_text:
        passed = text_match and (chinese_match if name == "text" else True)
    elif name == "color": passed = rates["red"] >= .6
    elif name == "shape": passed = rates["green"] >= .4 and corners_clipped
    elif name == "image": passed = min(rates[k] for k in ("red", "green", "blue")) >= .12 and checker_matches >= 32
    elif name == "gradient": passed = min(rates[k] for k in ("red", "blue")) >= .07 and gradient_continuous
    elif name == "slider": passed = rates["blue"] >= .001 and rates["nonwhite"] >= .004
    elif name == "switch": passed = rates["nonwhite"] >= .03
    elif name == "scroll": passed = rates["red"] >= .05 and rates["green"] >= .05
    else: passed = False
    return {"status": "unverified" if ocr_error else ("feature-check-pass" if passed else "feature-check-fail"), "roi": box,
            "rates": rates, "shapeCornersClipped": corners_clipped if name == "shape" else None,
            "gradientSamples": gradient_samples if name == "gradient" else None,
            "checkerMatches": checker_matches if name == "image" else None, "recognizedText": recognized, "expectedText": expected_text,
            "chineseTextRecognized": chinese_match, "ocrError": ocr_error,
            "flatInterior": flat_interior,
            "ocrSkippedReason": "uniform component interior; no visible text contrast" if expected_text and flat_interior else None,
            "scope": "ROI feature evidence only; native pixel equivalence not established"}


def changed_fraction(before, after, box):
    a = Image.open(before).convert("RGB").crop(box)
    b = Image.open(after).convert("RGB").crop(box)
    if a.size != b.size:
        return None
    return sum(max(abs(x - y) for x, y in zip(p, q)) > 30 for p, q in zip(pixels(a), pixels(b))) / (a.width * a.height)

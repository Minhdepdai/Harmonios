#!/usr/bin/env python3
"""Generate a mechanical pass/fail matrix; raw evidence remains authoritative."""
import json
import sys
from pathlib import Path

RED_DOMINANT_THRESHOLD = 0.85


def red_layers(tree):
    if not isinstance(tree, dict):
        return []
    color = tree.get("backgroundRGBA") or {}
    found = []
    if (color.get("alpha", 0) >= 0.94 and color.get("red", 0) >= 0.94
            and color.get("green", 1) <= 0.4 and color.get("blue", 1) <= 0.4):
        bounds = tree.get("bounds", {})
        if bounds.get("width", 0) > 0 and bounds.get("height", 0) > 0:
            found.append({"class": tree.get("class"), "delegateClass": tree.get("delegateClass"), "bounds": bounds, "backgroundRGBA": color})
    for child in tree.get("sublayers", []):
        found.extend(red_layers(child))
    return found


def main():
    if len(sys.argv) != 2:
        raise SystemExit("Usage: summarize.py ARTIFACT_NATIVE_DIRECTORY")
    root = Path(sys.argv[1]).resolve()
    variants = {}
    for variant in "ABC":
        run = root / "runs" / variant
        binary = root / "build" / variant / f"ContentMatrix{variant}.app" / f"ContentMatrix{variant}"
        diagnostic_path = next((path for path in (
            run / "native" / "diagnostics.json",
            run / "native" / "diagnostics" / "diagnostics.json",
            run / "native" / "Documents" / "diagnostics" / "diagnostics.json",
        ) if path.is_file()), run / "native" / "diagnostics.json")
        screenshot_path = run / "screenshot-analysis.json"
        color_path = run / "color-observations.json"
        diagnostic = json.loads(diagnostic_path.read_text()) if diagnostic_path.is_file() else {}
        screenshot = json.loads(screenshot_path.read_text()) if screenshot_path.is_file() else {}
        colors = json.loads(color_path.read_text()) if color_path.is_file() else {}
        counts = diagnostic.get("eventCounts", {})
        layer_counts = colors.get("nativeRenders", {}).get("content-layer.png", {}).get("pixelCounts", {})
        screen_counts = screenshot.get("contentCropPixelCounts", {})
        geometry = diagnostic.get("content", {}).get("bounds", {})
        red_layer_evidence = red_layers(diagnostic.get("layerTree", {}))
        controller_tree = diagnostic.get("viewControllerTree", {})
        hosted_children = controller_tree.get("children", []) if isinstance(controller_tree, dict) else []
        containment_ok = any("UIHostingController" in child.get("class", "")
                             and child.get("parentClass") == "ProbeViewController"
                             and child.get("view", {}).get("windowIsProbeWindow") is True
                             for child in hosted_children)
        checks = {
            "build": binary.is_file(),
            "diagnosticsComplete": diagnostic.get("runComplete") is True,
            "diagnosticsErrorsEmpty": diagnostic.get("errors") == [] if diagnostic else False,
            "foregroundActiveScene": diagnostic.get("scene", {}).get("activationState") == "foregroundActive",
            "keyVisibleWindow": diagnostic.get("window", {}).get("isKeyWindow") is True and diagnostic.get("window", {}).get("isHidden") is False,
            "swiftUIOnAppear": counts.get("swiftUIOnAppear", 0) > 0 if variant in "BC" else True,
            "hostingContainment": containment_ok if variant == "B" else True,
            "displayLink24Frames": diagnostic.get("displayLink", {}).get("frameCount", 0) >= 24,
            "transactionCompletion": diagnostic.get("transactionCompletionCount", 0) > 0,
            "fixedContent320x480": geometry.get("width") == 320 and geometry.get("height") == 480 if variant in "AB" else True,
            "redLayerEvidence": bool(red_layer_evidence),
            "offscreenContentAtLeast85PercentRedDominant": layer_counts.get("redDominantFraction", 0) >= RED_DOMINANT_THRESHOLD,
            "screenContentAtLeast85PercentRedDominant": screen_counts.get("redDominantFraction", 0) >= RED_DOMINANT_THRESHOLD,
            "physicalScreenshotCollected": (run / "device-screenshot.png").is_file(),
        }
        variants[variant] = {
            "checks": checks,
            "pass": all(checks.values()),
            "capture": diagnostic.get("capture"),
            "actualContentBoundsPoints": geometry,
            "actualContentSafeAreaInsets": diagnostic.get("content", {}).get("safeAreaInsets"),
            "eventCounts": counts,
            "redLayerEvidence": red_layer_evidence,
            "offscreenContentLayerPixelCounts": layer_counts,
            "screenContentCropPixelCounts": screen_counts,
            "diagnostics": str(diagnostic_path.relative_to(root)) if diagnostic else None,
            "colorObservations": str(color_path.relative_to(root)) if colors else None,
            "screenshotAnalysis": str(screenshot_path.relative_to(root)) if screenshot else None,
        }
    document = {
        "schemaVersion": 2,
        "policy": "Mechanical native-reference checks only. Offscreen red and physical-screen red are independent checks. Pure red is informational; native SwiftUI Color.red may be RGBA(255,66,70). Black safe-area coverage remains visible in fractions. Render Server usage is not tested and would not prove a local-generation requirement.",
        "redDominantPassThreshold": RED_DOMINANT_THRESHOLD,
        "variants": variants,
        "allPass": all(item["pass"] for item in variants.values()),
    }
    (root / "summary.json").write_text(json.dumps(document, indent=2, sort_keys=True) + "\n")
    for variant, item in variants.items():
        failed = [name for name, passed in item["checks"].items() if not passed]
        print(f"{variant}: {'PASS' if item['pass'] else 'FAIL'}" + (f" ({', '.join(failed)})" if failed else ""))


if __name__ == "__main__":
    main()

#!/usr/bin/env python3
"""Create a review table/contact sheet from separate saved evidence analyses."""
import argparse
from collections import Counter
import json
import os
from pathlib import Path
import re
import sys
from PIL import Image, ImageDraw, ImageOps

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from build import ROOT
from Tools.analyze import component_box


def contact_sheet_entries(results, batch):
    return [r for r in results if r.get("captureGate", {}).get("ready") is True
            and (batch / r["caseId"] / "before.jpeg").exists()]


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("batch", type=Path)
    parser.add_argument("--markdown", type=Path)
    args = parser.parse_args()
    batch = args.batch.absolute()
    data = json.loads((batch / "analysis-summary.json").read_text())
    builds = json.loads((batch / "builds-used.json").read_text())
    results = data["results"]
    counts = Counter(r["render"]["status"] for r in results)
    text = ["# Component matrix results", "", f"Batch updated (UTC): `{data.get('capturedBatchUpdatedUTC', 'unknown')}`. Native reference execution was not run.", "",
        f"Evidence: `{batch.relative_to(ROOT)}` (local ignored artifacts).",
        f"Device executable SHA-256: `{builds['builds'][0]['executableSha256']}`.",
        f"Source SHA-256: `{builds['sourceSha256']}`. SDK: `{builds['sdkVersion']}`.", "",
        "Verdicts below come from bound screenshot/ROI evidence. Raw live results are",
        "preserved separately. Screenshots without confirmed guest launch, component",
        "presentation, geometry and visible guest frame are excluded from analysis",
        "and the contact sheet. Offline image pixels never override readiness.", "",
        "| Case | Component pixel features | Touch | Post-touch update | Main signal |",
        "| --- | --- | --- | --- | --- |"]
    for r in results:
        raw = r.get("raw", {})
        runtime = r.get("runtime", raw.get("runtime", {})) or {}
        touch = r.get("touch", raw.get("touch", {})) or {}
        text.append(f"| `{r['caseId']}` | {r['render']['status']} | {touch.get('status','not-tested')} | {touch.get('postTouchUpdate','—')} | {runtime.get('signal','—')} |")
    text += ["", "Render feature counts: " + ", ".join(f"{k}={v}" for k,v in sorted(counts.items())) + ".", "",
        f"Remaining/unrun cases: {len(data.get('unrunCases',[]))}.", "",
        "## Interpretation", "",
        "Feature passes cover the named ROI features, not native visual identity or a",
        "stable interactive application. A blank enabled high-contrast text interior",
        "fails without OCR; other text requires recognition of the expected strings.",
        "Missing/timed-out Vision OCR is unverified. Runtime signals, incomplete",
        "captures and component features remain independent evidence.", "",
        "The shared touch queue has no UIKit consumer in the current runtime. Some",
        "probes also finish or fault before input can be exercised. Host Down/Up logs",
        "and a successful input command are insufficient for a control pass. The",
        "existing host onTouch log uses unsupported float formatting, so its displayed",
        "handled field is not interpreted by the runner.", "",
        "## First fault locations", "", "| Case | Status | Cache PC |", "| --- | --- | --- |"]
    for r in results:
        path = batch / r["caseId"] / "report/device-compat-report.json"
        if path.exists():
            report = json.loads(path.read_text()); bootstrap = report.get("dyldBootstrap", {})
            if bootstrap.get("signal",0):
                match = re.search(r"PC cache\+(0x[0-9a-f]+)", bootstrap.get("detail", ""))
                text.append(f"| `{r['caseId']}` | {bootstrap.get('status')} | `{match.group(1) if match else 'unknown'}` |")
    text += ["", "These offsets are observations tied to this cache build, not addresses to",
        "patch or reuse in a different system image. No rendering/root-cause claim is",
        "inferred solely from a crash being inside libobjc.", ""]
    if args.markdown:
        args.markdown.write_text("\n".join(text))
    else:
        print("\n".join(text))
    # Contact sheet is a review aid only. Original full-resolution JPEGs remain.
    eligible = contact_sheet_entries(results, batch)
    columns, tile_w, tile_h = 4, 320, 230
    sheet = Image.new("RGB", (columns*tile_w, max(1, (len(eligible)+columns-1)//columns)*tile_h), "#dddddd")
    draw = ImageDraw.Draw(sheet)
    if not eligible:
        draw.text((12, 12), "No display-ready guest captures. See status table and logs.", fill="black")
    for index, r in enumerate(eligible):
        x, y = (index % columns)*tile_w, (index // columns)*tile_h
        draw.text((x+8, y+6), r["caseId"], fill="black")
        draw.text((x+8, y+22), r["render"]["status"], fill="black")
        directory = batch / r["caseId"]
        image_path = directory / "before.jpeg"
        if image_path.exists():
            image = Image.open(image_path).convert("RGB")
            events_path = directory / "events-before.json"
            box = component_box(json.loads(events_path.read_text()), image.size) if events_path.exists() else None
            if box and box[2] > box[0] and box[3] > box[1]: image = image.crop(box)
            preview = ImageOps.contain(image, (tile_w-16,tile_h-52))
            sheet.paste(preview, (x+8+(tile_w-16-preview.width)//2, y+44))
    sheet.save(batch / "contact-sheet.png")
    print(f"Contact sheet: {batch / 'contact-sheet.png'}", file=sys.stderr)


if __name__ == "__main__":
    main()

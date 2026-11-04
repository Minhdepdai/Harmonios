#!/usr/bin/env python3
"""Recheck saved screenshots offline without changing raw run results or replaying input."""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from build import ROOT
from Tools.analyze import features
from Tools.capture import stored_capture_readiness


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("batch", type=Path)
    args = parser.parse_args()
    batch = args.batch.absolute()
    summary = json.loads((batch / "summary.json").read_text())
    analysis = []
    for raw in summary["results"]:
        case = raw["caseId"]
        directory = batch / case
        events_path, image = directory / "events-before.json", directory / "before.jpeg"
        if not events_path.exists() or not image.exists():
            analysis.append({"caseId":case, "render":{"status":"not-tested","reason":raw.get("error") or raw.get("render", {}).get("reason") or "no permitted screenshot"}, "raw":raw})
            continue
        events = json.loads(events_path.read_text())
        capture = stored_capture_readiness(raw, events)
        observed = features(case, image, events, ROOT / "artifacts/component-matrix/ocr") if capture["ready"] else {
            "status":"not-tested", "reason":"screenshot excluded: guest/display readiness not confirmed"}
        entry = {"caseId":case, "render":observed, "captureGate":capture, "touch":raw.get("touch"),
                 "runtime":raw.get("runtime"), "rawVisibilityMarkerObserved":raw.get("hostFrameVisible"),
                 "rawRenderVerdict":raw.get("render"), "evidenceBound":raw.get("reportMatchesCase") is True,
                 "scope":"Offline screenshot features only. No touch verdict is promoted; raw result.json is unchanged."}
        (directory / "analysis.json").write_text(json.dumps(entry,indent=2,ensure_ascii=False) + "\n")
        analysis.append(entry)
    result = {"schemaVersion":1, "batch":str(batch), "unrunCases":summary.get("unrunCases",[]),
              "results":analysis, "nativeReference":"not-run", "capturedBatchUpdatedUTC":summary.get("updatedUTC")}
    (batch / "analysis-summary.json").write_text(json.dumps(result,indent=2,ensure_ascii=False) + "\n")
    print(json.dumps({"cases":len(analysis), "output":str(batch / "analysis-summary.json")},indent=2))


if __name__ == "__main__":
    main()

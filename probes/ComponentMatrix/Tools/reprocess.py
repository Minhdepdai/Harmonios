#!/usr/bin/env python3
"""Recheck saved screenshots offline without changing raw run results or replaying input."""
import argparse
import json
from pathlib import Path
import sys

sys.path.insert(0, str(Path(__file__).resolve().parents[1]))
from build import ROOT
from Tools.analyze import features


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
            analysis.append({"caseId":case, "render":{"status":"not-tested","reason":raw.get("error")}, "raw":raw})
            continue
        events = json.loads(events_path.read_text())
        valid_case = bool(events) and all(e.get("caseId") == case for e in events)
        frames = raw.get("runtime", {}).get("frameDiagnostics", {}).get("recentFrames", [])
        valid_frame = any(f.get("nonBlackPixels",0) > 0 and f.get("nonTransparentPixels",0) > 0 for f in frames)
        bound = valid_case and raw.get("reportMatchesCase") is True
        observed = features(case, image, events, ROOT / "artifacts/component-matrix/ocr") if bound and valid_frame else {
            "status":"not-rendered" if bound else "unverified", "reason":"no bound valid guest frame"}
        entry = {"caseId":case, "render":observed, "touch":raw.get("touch"),
                 "runtime":raw.get("runtime"), "rawVisibilityMarkerObserved":raw.get("hostFrameVisible"),
                 "rawRenderVerdict":raw.get("render"), "evidenceBound":bound,
                 "scope":"Offline screenshot features only. No touch verdict is promoted; raw result.json is unchanged."}
        (directory / "analysis.json").write_text(json.dumps(entry,indent=2,ensure_ascii=False) + "\n")
        analysis.append(entry)
    result = {"schemaVersion":1, "batch":str(batch), "unrunCases":summary.get("unrunCases",[]),
              "results":analysis, "nativeReference":"not-run", "capturedBatchUpdatedUTC":summary.get("updatedUTC")}
    (batch / "analysis-summary.json").write_text(json.dumps(result,indent=2,ensure_ascii=False) + "\n")
    print(json.dumps({"cases":len(analysis), "output":str(batch / "analysis-summary.json")},indent=2))


if __name__ == "__main__":
    main()

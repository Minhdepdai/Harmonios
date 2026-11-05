#!/usr/bin/env python3
"""Serial, bounded Harmony component rendering/input matrix with independent verdicts."""
import argparse
from datetime import datetime, timezone
import hashlib
import json
from pathlib import Path
import re
import shutil
import subprocess
import sys
import time

from build import CASES, ROOT, digest
from Tools.analyze import features, changed_fraction, component_box
from Tools.capture import capture_readiness

HOST = "fun.oboard.hamintosh"
TAGS = "HarmoniosProbe,HarmoniosTouch,HarmoniosGuest,HarmoniosScene,HarmoniosCARenderer,AppRunner,HarmoniosSignal,Harmonios"
INTERACTIVE = {"button", "switch", "toggle", "slider", "textfield", "scroll", "table", "list", "navigation", "counter", "weather"}


def write(path, value):
    path.parent.mkdir(parents=True, exist_ok=True)
    temp = path.with_suffix(path.suffix + ".tmp")
    temp.write_text(json.dumps(value, indent=2, ensure_ascii=False) + "\n")
    temp.replace(path)


def command(args, log=None, timeout=40):
    result = subprocess.run(list(map(str, args)), capture_output=True, text=True, timeout=timeout)
    text = result.stdout + result.stderr
    if log:
        Path(log).write_text(text)
    if result.returncode or "[Fail]" in text or "Permission denied" in text:
        raise RuntimeError(f"command failed ({result.returncode}): {args}: {text[-1500:]}")
    return text


def events_from(text, case):
    found = {}
    for line in text.splitlines():
        prefix = "[HarmoniosProbe] " if "[HarmoniosProbe] {" in line else "[ComponentMatrix] "
        at = line.find(prefix + "{")
        if at < 0:
            continue
        try:
            event, _ = json.JSONDecoder().raw_decode(line[at + len(prefix):])
        except ValueError:
            continue
        if event.get("caseId") == case:
            found[event["sequence"]] = event
    return [found[k] for k in sorted(found)]


def report_is_current(report, bundle, start_ms):
    return report.get("target", {}).get("bundleId") == bundle and report.get("timestamp", 0) >= start_ms


def touch_status(callback, host_events):
    if any("g_activeProcess=(nil)" in line for line in host_events):
        return "blocked-guest-runtime-ended"
    return "callback-observed" if callback else "blocked-no-component-callback"


class Runner:
    def __init__(self, device, output, timeout):
        self.device, self.output, self.timeout = device, output, timeout
        self.hdc = ["hdc", "-t", device]
        self.cli = ["harmonios"]
        self.ocr = ROOT / "artifacts/component-matrix/ocr"
        self.manifest = json.loads((ROOT / "artifacts/component-matrix/device/builds.json").read_text())
        write(output / "builds-used.json", self.manifest)
        snapshot = ROOT / "artifacts/component-matrix/device/source-used.swift"
        if snapshot.exists(): shutil.copy2(snapshot, output / "source-used.swift")
        self.builds = {b["caseId"]: b for b in self.manifest["builds"]}
        self.binary = None

    def h(self, *args, **kwargs):
        try:
            return command(self.hdc + list(args), **kwargs)
        except Exception as e:
            if "Device not found" in str(e) or "timed out" in str(e):
                subprocess.run(["hdc", "tconn", self.device], timeout=10)
                return command(self.hdc + list(args), **kwargs)
            raise

    def shot(self, output, gate):
        if gate.get("ready") is not True:
            return False
        remote = f"/data/local/tmp/component-matrix-{output.stem}.jpeg"
        self.h("shell", "snapshot_display", "-f", remote)
        if output.exists(): output.unlink()
        self.h("file", "recv", remote, output)
        data = output.read_bytes()
        if not data.startswith(b"\xff\xd8") or not data.endswith(b"\xff\xd9"):
            raise RuntimeError("invalid JPEG capture")
        self.h("shell", "rm", "-f", remote)
        return True

    def install(self, case, reuse):
        build = self.builds[case]
        binary = Path(build["app"]) / "ComponentMatrix"
        if digest(binary) != build["executableSha256"]:
            raise RuntimeError("built executable changed; rebuild the fixture manifest")
        if reuse:
            staged = ROOT / "harmonios/src/main/resources/rawfile/target/executable"
            if not staged.exists() or digest(staged) != digest(binary):
                raise RuntimeError("guest-only reuse requires the identical staged executable; remove --reuse-host")
        command(self.cli + ["install", build["app"], "--device", self.device, "--output", self.output / case / "install"]
                + (["--guest-only"] if reuse else []), self.output / case / "install.log", timeout=900)
        asset = Path(build["app"]) / "fixture.png"
        app_dir = Path(build["app"]).name
        remote = f"data/storage/el2/base/haps/harmonios/files/apps/{app_dir}/fixture.png"
        # Full installs stage packaged resources on launch; guest-only installs
        # already copied them. Verify the latter before interpreting image loss.
        if reuse:
            observed = self.h("shell", "-b", HOST, "sha256sum", remote).split()[0]
            expected = digest(asset)
            write(self.output / case / "asset-verification.json", {"localSha256":expected,
                "remoteSha256":observed,"verified":observed == expected,
                "scope":"File transport only; guest ImageIO decode is not established"})
            if observed != expected: raise RuntimeError("fixture asset transfer hash mismatch")
        self.binary = build["executableSha256"]

    def run_one(self, case, reuse):
        out = self.output / case
        out.mkdir(parents=True, exist_ok=True)
        # Clear owned capture slots on rerun so a skipped capture cannot expose
        # an image left by the previous run in this output directory.
        for name in ("before.jpeg", "after.jpeg", "failure.jpeg", "report/harmonios-latest.jpeg"):
            (out / name).unlink(missing_ok=True)
        result = {"caseId": case, "bundleId": self.builds[case]["bundleId"], "render": {"status": "not-tested"},
                  "touch": {"status": "not-tested"}, "completed": False}
        write(out / "result.json", result)
        try:
            self.install(case, reuse)
            start_ms = int(self.h("shell", "date", "+%s%3N").strip())
            result["startedDeviceMillis"] = start_ms
            command(self.cli + ["run", result["bundleId"], "--fast", "--device", self.device,
                    "--output", out / "launch"], out / "launch.log", timeout=90)
            frame_marker = "First valid guest frame visible"
            deadline = time.monotonic() + self.timeout
            logs, events = "", []
            report_check = time.monotonic() + 15
            while time.monotonic() < deadline:
                logs = self.h("shell", "hilog", "-x", "-T", TAGS)
                events = events_from(logs, case)
                if any(e["event"] == "target" and e.get("name") == "primary" for e in events) and frame_marker in logs:
                    break
                if time.monotonic() >= report_check:
                    report_check = time.monotonic() + 5
                    try:
                        partial = out / "polled-report.json"
                        self.h("file", "recv", "-b", HOST,
                               "data/storage/el2/base/haps/harmonios/files/compat-report.json", partial)
                        observed = json.loads(partial.read_text())
                        if report_is_current(observed, result["bundleId"], start_ms):
                            result["runtimeEndedBeforeInput"] = True
                            result["runtime"] = {"status": observed.get("dyldBootstrap", {}).get("status"),
                                "signal": observed.get("dyldBootstrap", {}).get("signal"),
                                "detail": observed.get("dyldBootstrap", {}).get("detail"),
                                "frameDiagnostics": observed.get("frameDiagnostics")}
                            break
                    except (RuntimeError, OSError, ValueError, subprocess.TimeoutExpired):
                        pass
                time.sleep(1)
            (out / "before.log").write_text(logs)
            write(out / "events-before.json", events)
            # Verify the selected resource variant before interpreting pixels.
            if not events:
                raise RuntimeError("no matching probe events; app selection/startup is unverified")
            # The final report can precede ArkUI's 500 ms visibility poll.
            # Give the host a bounded grace period, then refresh both evidence
            # and screenshot instead of classifying the preceding log snapshot.
            if frame_marker not in logs:
                grace = time.monotonic() + 3
                while time.monotonic() < grace:
                    logs = self.h("shell", "hilog", "-x", "-T", TAGS)
                    if frame_marker in logs: break
                    time.sleep(.25)
                events = events_from(logs, case)
                (out / "before.log").write_text(logs)
                write(out / "events-before.json", events)
            visible = frame_marker in logs
            result["hostFrameVisible"] = visible
            before_gate = capture_readiness(case, events, visible)
            result["captureGate"] = {"before":before_gate}
            captured = self.shot(out / "before.jpeg", before_gate)
            if not captured:
                result["render"] = {"status":"not-tested", "reason":"guest/display not ready; screenshot skipped"}
            name = case.split(".")[-1]
            if name in INTERACTIVE:
                target = next((e for e in reversed(events) if e["event"] == "target" and e.get("name") == "primary"), None)
                geometry = next((e for e in reversed(events) if e["event"] == "geometry"), None)
                if not captured or not target or not geometry:
                    result["touch"] = {"status": "blocked", "reason": "no visible guest frame or missing target/window geometry"}
                else:
                    from PIL import Image
                    size = Image.open(out / "before.jpeg").size
                    width, height = geometry["window"]
                    sx, sy = size[0] / width, size[1] / height
                    x, y, w, h = target["rect"]
                    if name in ("slider", "scroll"):
                        start = (x + w * (.2 if name == "slider" else .5), y + h * (.5 if name == "slider" else .8))
                        end = (x + w * (.8 if name == "slider" else .5), y + h * (.5 if name == "slider" else .2))
                        action = ["swipe", str(round(start[0]*sx)), str(round(start[1]*sy)), str(round(end[0]*sx)), str(round(end[1]*sy)), "1000"]
                    else:
                        px = x + w * (.9 if name == "toggle" else .5)
                        py = y + h * (.2 if name in ("table", "list") else .5)
                        action = ["click", str(round(px*sx)), str(round(py*sy))]
                    self.h("shell", "uitest", "uiInput", *action, log=out / "input.log")
                    if name == "textfield":
                        self.h("shell", "uitest", "uiInput", "text", "Probe123", log=out / "text-input.log")
                    time.sleep(4)
                    after_logs = self.h("shell", "hilog", "-x", "-T", TAGS)
                    (out / "after.log").write_text(after_logs)
                    after_events = events_from(after_logs, case)
                    write(out / "events-after.json", after_events)
                    after_gate = capture_readiness(case, after_events, frame_marker in after_logs)
                    result["captureGate"]["after"] = after_gate
                    after_captured = self.shot(out / "after.jpeg", after_gate)
                    callbacks_before = max((e.get("callbacks", 0) for e in events), default=0)
                    callbacks_after = max((e.get("callbacks", 0) for e in after_events), default=0)
                    host_events = [line for line in after_logs.splitlines() if "Touch event:" in line or "dispatchTouchEvent" in line or "ontouch:" in line.lower()]
                    # Pixel changes alone can be an unrelated first-frame arrival.
                    # Both a genuine component callback and changed content are required.
                    roi = component_box(events, size, "state")
                    changed = changed_fraction(out / "before.jpeg", out / "after.jpeg", roi) if roi and after_captured else None
                    expected_event = {"button":"buttonAction", "switch":"valueChanged", "toggle":"valueChanged",
                        "slider":"valueChanged", "textfield":"textChanged", "scroll":"didScroll",
                        "table":"rowSelected", "list":"rowSelected", "navigation":"navigationArrived",
                        "counter":"counterIncremented", "weather":"weatherFetched"}[name]
                    before_sequence = max((e.get("sequence", 0) for e in events), default=0)
                    delivered = [e for e in after_events if e.get("sequence", 0) > before_sequence and e.get("event") == expected_event]
                    callback = callbacks_after > callbacks_before and bool(delivered)
                    runtime_ended = any("g_activeProcess=(nil)" in line for line in host_events)
                    result["touch"] = {"status": touch_status(callback, host_events),
                        "input": action, "expectedCallback": expected_event, "deliveredCallbacks": delivered, "callbackBefore": callbacks_before, "callbackAfter": callbacks_after,
                        "stateIndicatorChangedFraction": changed, "stateIndicatorROI": roi, "hostEventLog": host_events,
                        "postTouchUpdate": "observed" if callback and changed is not None and changed > .01 else "unverified",
                        "sharedRuntimeFinding": "guest execution had ended before Harmony touch ingress" if runtime_ended else "guestTouchQueue currently has enqueue/clear only; no UIKit consumer"}
            else:
                result["touch"] = {"status": "not-applicable", "reason": "static rendering fixture"}
            result["render"] = features(case, out / "before.jpeg", events, self.ocr) if captured else {
                "status":"not-tested", "reason":"guest/display not ready; screenshot skipped"}
            # Collection can diagnose crashes; a nonzero result still leaves artifacts.
            report_path = out / "report/device-compat-report.json"
            if report_path.exists(): report_path.unlink()
            process = subprocess.run(self.cli + ["debug", result["bundleId"], "collect", "--device", self.device,
                "--output", str(out / "report"), "--timeout", "15", "--no-screenshot"], capture_output=True, text=True, timeout=90)
            (out / "collect.log").write_text(process.stdout + process.stderr)
            result["collectionExitCode"] = process.returncode
            report_path = out / "report/device-compat-report.json"
            if report_path.exists():
                report = json.loads(report_path.read_text())
                result["runtime"] = {"status": report.get("dyldBootstrap", {}).get("status"),
                    "signal": report.get("dyldBootstrap", {}).get("signal"),
                    "scene": report.get("dyldBootstrap", {}).get("scene"), "frameDiagnostics": report.get("frameDiagnostics")}
                result["reportMatchesCase"] = report_is_current(report, result["bundleId"], start_ms)
                if not result["reportMatchesCase"]:
                    result["runtime"] = {"status":"stale-or-wrong-guest-report", "signal":None}
            result["completed"] = True
        except Exception as error:
            result["error"] = str(error)
            try:
                (out / "failure.log").write_text(self.h("shell", "hilog", "-x", "-T", TAGS))
                result["failureScreenshotSkipped"] = "failure diagnostics contain logs only"
            except Exception as diagnostic_error:
                result["diagnosticError"] = str(diagnostic_error)
        write(out / "result.json", result)
        return result


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("cases", nargs="*")
    parser.add_argument("--device", required=True)
    parser.add_argument("--output", type=Path, default=ROOT / "artifacts/component-matrix/guest")
    parser.add_argument("--timeout", type=float, default=65)
    parser.add_argument("--reuse-host", action="store_true", help="first fixture also reuses an already installed identical executable")
    args = parser.parse_args()
    cases = args.cases or CASES
    if any(c not in CASES for c in cases): parser.error("unknown component case")
    if len(set(cases)) != len(cases): parser.error("duplicate component case")
    if not 0 < args.timeout <= 180: parser.error("--timeout must be in (0, 180]")
    args.output = args.output.absolute()
    args.output.mkdir(parents=True, exist_ok=True)
    runner = Runner(args.device, args.output, args.timeout)
    command(["xcrun", "swiftc", ROOT / "probes/ComponentMatrix/Tools/ocr.swift", "-o", runner.ocr], timeout=120)
    results = []
    try:
        for index, case in enumerate(cases):
            print(f"[{index+1}/{len(cases)}] {case}", flush=True)
            result = runner.run_one(case, args.reuse_host or index > 0)
            results.append(result)
            write(args.output / "summary.json", {"schemaVersion": 1, "updatedUTC": datetime.now(timezone.utc).isoformat(),
                "requestedCases": cases, "results": results,
                "unrunCases": cases[index+1:], "nativeReference": "not-run", "scope": "component feature checks, not native equivalence"})
            print(json.dumps({"caseId":case, "render":result["render"].get("status"), "touch":result["touch"].get("status"), "error":result.get("error")}), flush=True)
    finally:
        try:
            runner.h("shell", "aa", "force-stop", HOST, log=args.output / "teardown.log")
        except Exception as error:
            write(args.output / "teardown-error.json", {"error":str(error)})
    # Unverified/blocked cases never produce a green batch exit.
    if any(r.get("error") or r["render"].get("status") != "feature-check-pass" or
           r["touch"].get("status") not in ("not-applicable", "callback-observed") or
           (r["touch"].get("status") == "callback-observed" and r["touch"].get("postTouchUpdate") != "observed") or
           r.get("collectionExitCode") != 0 or r.get("reportMatchesCase") is not True for r in results):
        return 1
    return 0


if __name__ == "__main__":
    sys.exit(main())

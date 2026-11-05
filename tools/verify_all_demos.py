#!/usr/bin/env python3
"""Automated end-to-end verification of ContentMatrix A/B/C and ComponentMatrix."""

import json
import os
from pathlib import Path
import shutil
import subprocess
import sys
import time
from PIL import Image

ROOT = Path(__file__).resolve().parents[1]
DEVICE = "10.0.0.140:37269"
OUT = ROOT / "artifacts/verification"
OUT.mkdir(parents=True, exist_ok=True)


def log(msg):
    print(f"[{time.strftime('%H:%M:%S')}] {msg}", flush=True)


def hdc(*args, timeout=30):
    cmd = ["hdc", "-t", DEVICE] + list(args)
    res = subprocess.run(cmd, capture_output=True, text=True, timeout=timeout)
    return res.stdout + res.stderr


def stop_host():
    hdc("shell", "aa", "force-stop", "fun.oboard.hamintosh")
    time.sleep(1)


def take_screenshot(local_path):
    remote = "/data/local/tmp/verify_snap.jpeg"
    hdc("shell", "snapshot_display", "-f", remote)
    if local_path.exists():
        local_path.unlink()
    hdc("file", "recv", remote, str(local_path))
    hdc("shell", "rm", "-f", remote)
    return local_path.exists() and local_path.stat().st_size > 1000


def is_red_frame(image_path):
    try:
        im = Image.open(image_path)
        pixels = list(im.getdata())
        reds = [p for p in pixels if p[0] > 190 and p[1] < 100 and p[2] < 100]
        return len(reds) / len(pixels) > 0.3
    except Exception:
        return False


def run_content_matrix(variant):
    ipa_path = ROOT / f"artifacts/swiftui-content-matrix/native/device-ipa/ContentMatrix{variant.upper()}.ipa"
    bundle_id = f"org.harmonios.contentmatrix.{variant.lower()}"
    log(f"--- Testing ContentMatrix {variant.upper()} ---")

    stop_host()

    log(f"Installing {ipa_path.name}...")
    t_start = time.time()
    res = subprocess.run(
        ["harmonios", "install", str(ipa_path), "--device", DEVICE],
        capture_output=True, text=True, timeout=300
    )
    if res.returncode != 0:
        log(f"Install failed: {res.stderr}")
        return {"case": f"ContentMatrix{variant.upper()}", "status": "FAIL", "reason": "install-failed"}

    install_time = time.time() - t_start
    log(f"Installed in {install_time:.1f}s. Launching {bundle_id}...")

    t_launch = time.time()
    res = subprocess.run(
        ["harmonios", "run", bundle_id, "--fast", "--device", DEVICE],
        capture_output=True, text=True, timeout=60
    )
    if res.returncode != 0:
        log(f"Launch failed: {res.stderr}")
        return {"case": f"ContentMatrix{variant.upper()}", "status": "FAIL", "reason": "launch-failed"}

    # Poll for frame
    snap = OUT / f"ContentMatrix{variant.upper()}.jpeg"
    rendered = False
    start_time = 0
    for attempt in range(50):
        time.sleep(1)
        elapsed = time.time() - t_launch
        if take_screenshot(snap):
            if is_red_frame(snap):
                log(f"==> ContentMatrix {variant.upper()} rendered red frame in {elapsed:.1f}s!")
                rendered = True
                start_time = elapsed
                break
        log(f"  [{elapsed:.1f}s] waiting for frame...")

    if not rendered:
        return {"case": f"ContentMatrix{variant.upper()}", "status": "FAIL", "reason": "timeout >60s", "screenshot": str(snap)}

    return {"case": f"ContentMatrix{variant.upper()}", "status": "PASS", "startupTime": f"{start_time:.1f}s", "screenshot": str(snap)}


def run_component_matrix():
    log("--- Testing ComponentMatrix (all UIKit & SwiftUI demos) ---")
    stop_host()

    log("Compiling ComponentMatrix fixtures...")
    subprocess.run([sys.executable, str(ROOT / "probes/ComponentMatrix/build.py")], check=True)

    manifest_path = ROOT / "artifacts/component-matrix/device/builds.json"
    manifest = json.loads(manifest_path.read_text())

    first_app = manifest["builds"][0]["app"]
    log(f"Performing initial host installation with {first_app}...")
    t_start = time.time()
    subprocess.run(
        ["harmonios", "install", first_app, "--device", DEVICE, "--output", str(OUT / "cm_install")],
        check=True, timeout=300
    )
    log(f"Host installed in {time.time() - t_start:.1f}s.")

    # Push all other apps using guest-only
    for build in manifest["builds"]:
        case_id = build["caseId"]
        app_path = build["app"]
        log(f"Staging guest bundle {Path(app_path).name} for {case_id}...")
        subprocess.run(
            ["harmonios", "install", app_path, "--device", DEVICE, "--guest-only",
             "--output", str(OUT / "cm_stage" / case_id)],
            check=True, timeout=60
        )

    results = []
    # Test key cases spanning rendering, font, touch, counter, and weather
    test_cases = [
        "uikit.color",
        "uikit.text",
        "uikit.counter",
        "uikit.weather",
        "swiftui.color",
        "swiftui.text",
        "swiftui.counter",
        "swiftui.weather"
    ]

    for case_id in test_cases:
        log(f"Running component: {case_id}...")
        case_out = OUT / case_id
        case_out.mkdir(parents=True, exist_ok=True)
        res = subprocess.run(
            [sys.executable, str(ROOT / "probes/ComponentMatrix/run.py"),
             "--device", DEVICE, "--output", str(case_out), "--reuse-host", case_id],
            capture_output=True, text=True, timeout=90
        )
        report_file = case_out / case_id / "result.json"
        if report_file.exists():
            rdata = json.loads(report_file.read_text())
            r_status = rdata.get("render", {}).get("status", "unknown")
            t_status = rdata.get("touch", {}).get("status", "n/a")
            log(f"  -> {case_id}: render={r_status}, touch={t_status}")
            passed = r_status == "passed" and (t_status in ("callback-observed", "not-applicable"))
            results.append({
                "case": case_id,
                "status": "PASS" if passed else "WARN",
                "render": r_status,
                "touch": t_status,
                "screenshot": str(case_out / case_id / "before.jpeg")
            })
        else:
            log(f"  -> {case_id}: execution error: {res.stderr[-300:]}")
            results.append({"case": case_id, "status": "FAIL", "reason": "no-result"})

    return results


def main():
    log("=== Starting Comprehensive Demo Verification ===")
    summary = []

    # 1. Content Matrix A
    res_a = run_content_matrix("A")
    summary.append(res_a)

    # 2. Content Matrix B
    res_b = run_content_matrix("B")
    summary.append(res_b)

    # 3. Content Matrix C
    res_c = run_content_matrix("C")
    summary.append(res_c)

    # 4. Component Matrix
    cm_results = run_component_matrix()
    summary.extend(cm_results)

    log("\n" + "="*70)
    log("                  FINAL VERIFICATION SUMMARY")
    log("="*70)
    print(f"{'Case / App':<30} | {'Status':<8} | {'Details'}")
    print("-" * 70)
    all_passed = True
    for item in summary:
        cname = item["case"]
        status = item["status"]
        if status != "PASS":
            all_passed = False
        detail = item.get("startupTime") or item.get("render") or item.get("reason") or ""
        if "touch" in item and item["touch"] != "n/a":
            detail += f", touch: {item['touch']}"
        print(f"{cname:<30} | {status:<8} | {detail}")
    print("-" * 70)
    print(f"Overall Result: {'ALL PASS ✅' if all_passed else 'ATTENTION NEEDED ⚠️'}\n")


if __name__ == "__main__":
    main()

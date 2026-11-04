"""Readiness evidence required before any component screenshot is requested."""
import math

FRAME_SOURCES = {"apple-transaction", "guest-layer-snapshot"}


def valid_guest_frame(report):
    frames = (report or {}).get("frameDiagnostics", {}).get("recentFrames", [])
    return any(f.get("source") in FRAME_SOURCES and f.get("nonBlackPixels", 0) > 0
               and f.get("nonTransparentPixels", 0) > 0 for f in frames)


def capture_readiness(case, events, visible):
    own = [e for e in events if e.get("caseId") == case]
    phases = {e.get("event") for e in own}
    started = "applicationDidFinishLaunching" in phases
    presented = bool(phases & {"viewDidAppear", "swiftUIOnAppear"})
    target = any(e.get("event") == "target" and e.get("name") == "primary"
                 and valid_rect(e.get("rect")) for e in own)
    geometry = any(e.get("event") == "geometry" and valid_size(e.get("window")) for e in own)
    reasons = []
    for passed, reason in [(started, "guest launch not confirmed"),
                           (presented, "guest presentation not confirmed"),
                           (target and geometry, "component/window geometry not confirmed"),
                           (visible is True, "valid guest frame not confirmed visible")]:
        if not passed:
            reasons.append(reason)
    return {"ready":not reasons, "guestStarted":started, "guestPresented":presented,
            "componentGeometry":target and geometry, "frameVisible":visible is True,
            "reasons":reasons}


def valid_size(value):
    return isinstance(value, (list, tuple)) and len(value) == 2 and all(
        isinstance(v, (int, float)) and math.isfinite(v) and v > 0 for v in value)


def valid_rect(value):
    return isinstance(value, (list, tuple)) and len(value) == 4 and all(
        isinstance(v, (int, float)) and math.isfinite(v) for v in value) and min(value[2:]) > 0


def stored_capture_readiness(raw, events):
    """Legacy screenshots cannot certify their own readiness through their pixels."""
    gate = capture_readiness(raw["caseId"], events, raw.get("hostFrameVisible"))
    if raw.get("reportMatchesCase") is not True:
        gate["reasons"].append("matching guest report not confirmed")
    if not valid_guest_frame(raw.get("runtime")):
        gate["reasons"].append("valid guest frame missing from report")
    recorded_gate = raw.get("captureGate", {}).get("before", {}).get("ready")
    if recorded_gate is not True:
        gate["reasons"].append(
            "live screenshot gate rejected capture" if recorded_gate is False
            else "capture predates strict guest readiness gate"
        )
    gate["ready"] = not gate["reasons"]
    return gate

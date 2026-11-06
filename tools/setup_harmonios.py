#!/usr/bin/env python3
"""Build and set up the shared Harmonios runtime or ioscache component."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import sys
import time
import traceback
import uuid

from install_guest_hap import (
    BUNDLE,
    CACHE_HSP,
    DEFAULT_DEVICE,
    INSTALL_TIMEOUT,
    RUNTIME_HSP,
    TRANSFER_TIMEOUT,
    StepFailure,
    build_module,
    dump_has_module,
    require_file,
    run_hdc,
    stage_shared_cache_data,
    stage_shared_fonts,
)

ROOT = Path(__file__).resolve().parent.parent


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("component", choices=("runtime", "ioscache"))
    parser.add_argument("--device", default=DEFAULT_DEVICE)
    parser.add_argument("--output", type=Path, help="directory for command logs")
    parser.add_argument(
        "--force",
        action="store_true",
        help="reinstall the HSP even when its module is already present",
    )
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    run_id = f"{time.strftime('%Y%m%d-%H%M%S')}-{os.getpid()}-{uuid.uuid4().hex[:8]}"
    output = (args.output or ROOT / "artifacts/setup" / args.component / run_id).resolve()
    output.mkdir(parents=True, exist_ok=True)
    module = "hmruntime" if args.component == "runtime" else "ioscache"
    hsp = RUNTIME_HSP if args.component == "runtime" else CACHE_HSP
    result: dict[str, object] = {
        "component": args.component,
        "moduleName": module,
        "hsp": str(hsp),
        "reused": False,
        "output": str(output),
    }

    try:
        build_log = output / f"build-{module}.log"
        build_module(module, "assembleHsp", build_log)
        require_file(hsp, f"{args.component} HSP", build_log)

        dump_log = output / "module-dump.log"
        dumped = run_hdc(
            args.device,
            ["shell", "bm", "dump", "-n", BUNDLE],
            dump_log,
        )
        present = dump_has_module(dumped.stdout + dumped.stderr, module)
        reused = present and not args.force
        result["reused"] = reused

        if reused:
            print(f"[setup] reusing installed {module} HSP", file=sys.stderr, flush=True)
        else:
            remote = f"/data/local/tmp/harmonios-setup-{uuid.uuid4().hex}-{hsp.name}"
            send_args = ["file", "send"]
            if args.component == "ioscache":
                send_args.append("-z")
            send_args.extend([str(hsp), remote])
            run_hdc(
                args.device,
                send_args,
                output / "send-hsp.log",
                timeout=TRANSFER_TIMEOUT,
            )
            run_hdc(
                args.device,
                ["shell", "bm", "install", "-r", "-p", remote],
                output / "install.log",
                timeout=INSTALL_TIMEOUT,
                success_marker="install bundle successfully",
            )
            run_hdc(
                args.device,
                ["shell", "rm", "-f", remote],
                output / "cleanup.log",
            )

        if args.component == "runtime":
            result["fontsStaged"] = stage_shared_fonts(args.device, output)
        else:
            result["cacheDataReused"] = stage_shared_cache_data(args.device, output)

        result["ok"] = True
        print(json.dumps(result, ensure_ascii=False, sort_keys=True))
        return 0
    except Exception as error:
        log = error.log if isinstance(error, StepFailure) else output / "failure.log"
        if not isinstance(error, StepFailure):
            try:
                log.write_text(traceback.format_exc(), encoding="utf-8")
            except OSError:
                pass
            error = StepFailure(str(error), log)
        result.update({"ok": False, "error": str(error), "log": str(log)})
        print(json.dumps(result, ensure_ascii=False, sort_keys=True))
        return 1


if __name__ == "__main__":
    raise SystemExit(main())

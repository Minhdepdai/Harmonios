#!/usr/bin/env python3
"""Build, install, and optionally launch one independent guest HAP."""

from __future__ import annotations

import argparse
import json
import os
from pathlib import Path
import re
import shlex
import subprocess
import sys
import time
import traceback
import uuid

ROOT = Path(__file__).resolve().parent.parent
HVIGOR = Path("/Applications/DevEco-Studio.app/Contents/tools/hvigor/bin/hvigorw")
BUNDLE = "fun.oboard.hamintosh"
DEFAULT_DEVICE = "10.0.0.140:37269"
DEFAULT_TARGET = ROOT / "harmonios/src/main/resources/rawfile/target"
RUNTIME_HSP = ROOT / "hmruntime/build/default/outputs/default/hmruntime-default-signed.hsp"
CACHE_HSP = ROOT / "ioscache/build/default/outputs/default/ioscache-default-signed.hsp"
CACHE_DATA = ROOT / "artifacts/ios27-data/cache-data.pack"
CACHE_DATA_MANIFEST = ROOT / "artifacts/ios27-data/cache-data.pack.json"
IOS_RUNTIME_ROOT = Path("/Library/Developer/CoreSimulator/Volumes/iOS_24A434/Library/Developer/CoreSimulator/Profiles/Runtimes/iOS 27.0.simruntime/Contents/Resources/RuntimeRoot")
SHARED_FONT_FILES = [
    "System/Library/PrivateFrameworks/FontServices.framework/CorePrivate/PingFangUI.ttc",
    "System/Library/Fonts/Core/SFUI.ttf",
    "System/Library/Fonts/CoreAddition/AppleColorEmoji-160px.ttc",
]
LAUNCHER_HAP = ROOT / "harmonios/build/default/outputs/default/harmonios-default-signed.hap"
BUILD_TIMEOUT = 3600
TRANSFER_TIMEOUT = 3600
INSTALL_TIMEOUT = 600
DEVICE_TIMEOUT = 60


class StepFailure(RuntimeError):
    """A failure with a persisted diagnostic log."""

    def __init__(self, message: str, log: Path):
        self.log = log
        super().__init__(f"{message}; log: {log}")


def _text(value: str | bytes | None) -> str:
    if value is None:
        return ""
    if isinstance(value, bytes):
        return value.decode("utf-8", errors="replace")
    return value


def _write_log(
    path: Path,
    command: list[str],
    cwd: Path,
    status: str,
    stdout: str = "",
    stderr: str = "",
) -> None:
    path.parent.mkdir(parents=True, exist_ok=True)
    path.write_text(
        f"$ {shlex.join(command)}\ncwd: {cwd}\nstatus: {status}\n"
        f"--- stdout ---\n{stdout}\n--- stderr ---\n{stderr}\n",
        encoding="utf-8",
    )


def run_step(
    command: list[str],
    log: Path,
    *,
    cwd: Path = ROOT,
    timeout: int = DEVICE_TIMEOUT,
) -> subprocess.CompletedProcess[str]:
    """Run a command without a shell and always persist its diagnostics."""
    print(f"[install-guest] {log.stem} (log: {log})", file=sys.stderr, flush=True)
    try:
        process = subprocess.run(
            command,
            cwd=cwd,
            capture_output=True,
            text=True,
            timeout=timeout,
            check=False,
        )
    except subprocess.TimeoutExpired as error:
        _write_log(
            log,
            command,
            cwd,
            f"timeout after {timeout} seconds",
            _text(error.stdout),
            _text(error.stderr),
        )
        raise StepFailure(f"command timed out after {timeout} seconds", log) from error
    except OSError as error:
        _write_log(log, command, cwd, "spawn failed", stderr=str(error))
        raise StepFailure(f"could not execute {command[0]}: {error}", log) from error

    _write_log(log, command, cwd, str(process.returncode), process.stdout, process.stderr)
    if process.returncode != 0:
        raise StepFailure(f"command exited with status {process.returncode}", log)
    return process


def run_hdc(
    device: str,
    args: list[str],
    log: Path,
    *,
    timeout: int = DEVICE_TIMEOUT,
    success_marker: str | None = None,
) -> subprocess.CompletedProcess[str]:
    process = run_step(["hdc", "-t", device, *args], log, timeout=timeout)
    output = process.stdout + process.stderr
    if "[Fail]" in output or "Permission denied" in output:
        raise StepFailure("HDC rejected the command", log)
    if success_marker and success_marker.lower() not in output.lower():
        raise StepFailure(f"device response did not contain {success_marker!r}", log)
    return process


def build_module(module: str, task: str, log: Path) -> None:
    run_step(
        [
            str(HVIGOR),
            task,
            "-p",
            "buildMode=debug",
            "--mode",
            "module",
            "-p",
            "product=default",
            "-p",
            f"module={module}@default",
            "--no-daemon",
        ],
        log,
        timeout=BUILD_TIMEOUT,
    )


def require_file(path: Path, description: str, log: Path) -> None:
    if not path.is_file():
        raise StepFailure(f"{description} was not produced: {path}", log)


def ensure_local_dependencies() -> None:
    links = [
        (ROOT / "harmonios", "ioscache", "../../ioscache"),
        (ROOT / "harmonios", "hmruntime", "../../hmruntime"),
        (ROOT / "harmonios", "libhm_load_probe.so", "../src/main/cpp/types/libhm_load_probe"),
        (ROOT / "hmruntime", "ioscache", "../../ioscache"),
    ]
    for module, name, target in links:
        directory = module / "oh_modules"
        directory.mkdir(parents=True, exist_ok=True)
        path = directory / name
        if not path.exists() and not path.is_symlink():
            path.symlink_to(target, target_is_directory=True)


def dump_has_module(output: str, module: str) -> bool:
    names = re.search(r'"moduleNames"\s*:\s*\[(.*?)\]', output, flags=re.S)
    if names:
        return re.search(rf'"{re.escape(module)}"', names.group(1)) is not None
    return re.search(rf"(?<![A-Za-z0-9_]){re.escape(module)}(?![A-Za-z0-9_])", output) is not None


def device_file_exists(device: str, remote: str, log: Path) -> bool:
    try:
        run_hdc(device, ["shell", "-b", BUNDLE, "ls", remote], log)
        return True
    except StepFailure:
        return False


def stage_shared_cache_data(device: str, output: Path) -> bool:
    """Stage the multi-GB deferred data once in ApplicationContext.filesDir."""
    remote = "data/storage/el2/base/files/sysroot/cache-data.pack"
    if device_file_exists(device, remote, output / "cache-data-check.log"):
        return True
    require_file(CACHE_DATA, "deferred cache data", output / "cache-data-check.log")
    require_file(CACHE_DATA_MANIFEST, "deferred cache data manifest", output / "cache-data-check.log")
    run_hdc(device, ["shell", "-b", BUNDLE, "mkdir", "-p",
        "data/storage/el2/base/files/sysroot"], output / "cache-data-mkdir.log")
    for source, target, role in [
        (CACHE_DATA, remote, "cache-data"),
        (CACHE_DATA_MANIFEST, f"{remote}.json", "cache-data-manifest"),
    ]:
        run_hdc(device, ["file", "send", "-b", BUNDLE, "-z", str(source), target],
            output / f"stage-{role}.log", timeout=TRANSFER_TIMEOUT)
    return False


def stage_shared_fonts(device: str, output: Path) -> int:
    """Stage system fonts once, without embedding them in each guest HAP."""
    staged = 0
    for index, relative in enumerate(SHARED_FONT_FILES):
        source = IOS_RUNTIME_ROOT / relative
        remote = f"data/storage/el2/base/files/sysroot/{relative}"
        if device_file_exists(device, remote, output / f"font-{index}-check.log"):
            continue
        require_file(source, "iOS system font", output / f"font-{index}-check.log")
        parent = remote.rsplit("/", 1)[0]
        run_hdc(device, ["shell", "-b", BUNDLE, "mkdir", "-p", parent],
            output / f"font-{index}-mkdir.log")
        run_hdc(device, ["file", "send", "-b", BUNDLE, "-z", str(source), remote],
            output / f"font-{index}-send.log", timeout=TRANSFER_TIMEOUT)
        staged += 1
    return staged


def parse_args(argv: list[str] | None = None) -> argparse.Namespace:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("--device", default=DEFAULT_DEVICE)
    parser.add_argument("--launch", action="store_true", help="start GuestAbility after installation")
    parser.add_argument("--launcher", action="store_true", help="also build and install harmonios")
    parser.add_argument("--force-cache", action="store_true", help="reinstall the existing ioscache HSP")
    parser.add_argument("--output", type=Path, help="directory for command logs")
    parser.add_argument("--target", type=Path, default=DEFAULT_TARGET, help="staged target directory")
    return parser.parse_args(argv)


def main(argv: list[str] | None = None) -> int:
    args = parse_args(argv)
    run_id = f"{time.strftime('%Y%m%d-%H%M%S')}-{os.getpid()}-{uuid.uuid4().hex[:8]}"
    output = (args.output or ROOT / "artifacts/guest-install" / run_id).resolve()
    target = args.target.resolve()
    output.mkdir(parents=True, exist_ok=True)

    result: dict[str, object] = {
        "moduleName": None,
        "abilityName": None,
        "hostBundle": BUNDLE,
        "hap": None,
        "runtimeHsp": str(RUNTIME_HSP),
        "cacheReused": False,
        "cacheDataReused": False,
        "launch": False,
        "output": str(output),
    }

    try:
        ensure_local_dependencies()
        create_log = output / "create.log"
        created = run_step(
            [sys.executable, str(ROOT / "tools/create_guest_hap.py"), "--target", str(target)],
            create_log,
            timeout=BUILD_TIMEOUT,
        )
        try:
            creation = json.loads(created.stdout)
            module = creation["moduleName"]
        except (json.JSONDecodeError, KeyError, TypeError) as error:
            raise StepFailure("create_guest_hap.py returned invalid metadata", create_log) from error
        if not isinstance(module, str) or not re.fullmatch(r"guest_[a-z0-9_]{1,48}", module):
            raise StepFailure(f"unsafe generated module name: {module!r}", create_log)

        hap = ROOT / f"apps/{module}/build/default/outputs/default/{module}-default-signed.hap"
        result["moduleName"] = module
        result["abilityName"] = creation["metadata"]["abilityName"]
        result["hap"] = str(hap)

        runtime_log = output / "build-hmruntime.log"
        build_module("hmruntime", "assembleHsp", runtime_log)
        require_file(RUNTIME_HSP, "runtime HSP", runtime_log)

        guest_log = output / f"build-{module}.log"
        build_module(module, "assembleHap", guest_log)
        require_file(hap, "guest HAP", guest_log)

        if args.launcher:
            launcher_log = output / "build-harmonios.log"
            build_module("harmonios", "assembleHap", launcher_log)
            require_file(LAUNCHER_HAP, "launcher HAP", launcher_log)

        dump_log = output / "cache-dump.log"
        dumped = run_hdc(
            args.device,
            ["shell", "bm", "dump", "-n", BUNDLE],
            dump_log,
        )
        cache_present = dump_has_module(dumped.stdout + dumped.stderr, "ioscache")
        cache_reused = cache_present and not args.force_cache
        result["cacheReused"] = cache_reused
        if cache_reused:
            print("[install-guest] reusing installed ioscache HSP", file=sys.stderr, flush=True)
        else:
            require_file(CACHE_HSP, "ioscache HSP", dump_log)

        packages: list[tuple[Path, str]] = [(hap, "guest"), (RUNTIME_HSP, "runtime")]
        if not cache_reused:
            packages.append((CACHE_HSP, "cache"))
        if args.launcher:
            packages.append((LAUNCHER_HAP, "launcher"))

        remote_packages: list[str] = []
        remote_token = uuid.uuid4().hex
        for local, role in packages:
            remote = f"/data/local/tmp/harmonios-{remote_token}-{role}-{local.name}"
            send_args = ["file", "send"]
            if role == "cache":
                send_args.append("-z")
            send_args.extend([str(local), remote])
            run_hdc(
                args.device,
                send_args,
                output / f"send-{role}.log",
                timeout=TRANSFER_TIMEOUT,
            )
            remote_packages.append(remote)

        install_log = output / "install.log"
        run_hdc(
            args.device,
            ["shell", "bm", "install", "-r", "-p", *remote_packages],
            install_log,
            timeout=INSTALL_TIMEOUT,
            success_marker="install bundle successfully",
        )

        # Do not leave a new copy of the multi-gigabyte cache in temporary storage.
        run_hdc(
            args.device,
            ["shell", "rm", "-f", *remote_packages],
            output / "cleanup.log",
        )

        result["cacheDataReused"] = stage_shared_cache_data(args.device, output)
        result["fontsStaged"] = stage_shared_fonts(args.device, output)

        if args.launch:
            # Phone UIAbilities share one process even when they live in
            # different feature HAPs. Only one guest may own the native runtime.
            run_hdc(args.device, ["shell", "aa", "force-stop", BUNDLE],
                output / "force-stop.log", success_marker="force stop process successfully")
            run_hdc(
                args.device,
                ["shell", "aa", "start", "-b", BUNDLE, "-m", module, "-a", str(result["abilityName"])],
                output / "launch.log",
                success_marker="start ability successfully",
            )
            result["launch"] = True

        result["reportPath"] = f"data/storage/el2/base/haps/{module}/files/compat-report.json"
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

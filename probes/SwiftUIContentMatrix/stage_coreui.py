#!/usr/bin/env python3
"""Package iOS 27 CoreUI color data; never copy an Apple executable."""
import argparse
import hashlib
import json
import pathlib
import plistlib
import shutil


def main():
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("runtime_root", type=pathlib.Path)
    parser.add_argument("--output", type=pathlib.Path,
                        default=pathlib.Path("harmonios/src/main/resources/rawfile/sysroot"))
    args = parser.parse_args()
    root = args.runtime_root.resolve(strict=True)
    version = plistlib.loads((root / "System/Library/CoreServices/SystemVersion.plist").read_bytes())
    if str(version.get("ProductVersion", "")).split(".")[0] != "27":
        parser.error("expected an iOS 27 runtime root")
    relative = pathlib.Path("System/Library/PrivateFrameworks/CoreUI.framework")
    framework = root / relative
    info = plistlib.loads((framework / "Info.plist").read_bytes())
    if info.get("CFBundleIdentifier") != "com.apple.CoreUI":
        parser.error("source does not contain the CoreUI framework metadata")
    resources = [framework / "Info.plist", framework / "DesignLibrary-iOS.bundle/Info.plist"]
    repositories = framework / "DesignLibrary-iOS.bundle/iOSRepositories"
    for required in ("LightStandard.car", "DarkStandard.car"):
        if not (repositories / required).is_file():
            parser.error(f"missing iOS color catalog: {required}")
    resources += sorted(repositories.glob("*.car"))
    manifest_path = args.output / "manifest.json"
    manifest = json.loads(manifest_path.read_text()) if manifest_path.exists() else {"files": []}
    files = set(manifest["files"])
    records = []
    for source in resources:
        source.resolve(strict=True).relative_to(root)
        data = source.read_bytes()
        # Reject Mach-O/fat/ELF input even if it was renamed as resource data.
        if data[:4] in (b"\xcf\xfa\xed\xfe", b"\xfe\xed\xfa\xcf", b"\xca\xfe\xba\xbe", b"\xbe\xba\xfe\xca", b"\x7fELF"):
            parser.error(f"executable input is forbidden: {source}")
        path = source.relative_to(root)
        target = args.output / path
        target.parent.mkdir(parents=True, exist_ok=True)
        shutil.copy2(source, target)
        files.add(path.as_posix())
        records.append({"path": path.as_posix(), "bytes": len(data),
                        "sha256": hashlib.sha256(data).hexdigest()})
    manifest["files"] = sorted(files)
    manifest["coreUIResources"] = {
        "source": str(root), "version": version.get("ProductVersion"),
        "build": version.get("ProductBuildVersion"),
        "supportedPlatforms": info.get("CFBundleSupportedPlatforms"),
        "frameworkVersion": info.get("CFBundleVersion"), "files": records,
    }
    manifest_path.write_text(json.dumps(manifest, indent=2) + "\n")
    print(f"Packaged {len(records)} CoreUI data files ({sum(r['bytes'] for r in records)} bytes)")


if __name__ == "__main__":
    main()

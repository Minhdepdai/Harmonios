#!/usr/bin/env python3
"""Build a reusable Android Split APK containing lib/arm64-v8a/libhm_ioscache.so.

Install once alongside base app-debug.apk:
    adb install-multiple -r android/app/build/outputs/apk/debug/app-debug.apk artifacts/android-ioscache-split.apk

Subsequent base-only updates (keeps the 2.3 GB ioscache split installed):
    adb install-multiple -r -p org.harmonios.android android/app/build/outputs/apk/debug/app-debug.apk
"""
import os
import shutil
import subprocess
import sys
import tempfile
import zipfile
from pathlib import Path

ROOT = Path(__file__).resolve().parents[2]
IOSCACHE_SO = ROOT / "artifacts" / "ios27-aot" / "libhm_ioscache.so"
OUT_APK = ROOT / "artifacts" / "android-ioscache-split.apk"
SDK = Path(os.environ.get("ANDROID_HOME", Path.home() / "Library/Android/sdk"))
BUILD_TOOLS = sorted((SDK / "build-tools").iterdir())[-1]
AAPT2 = BUILD_TOOLS / "aapt2"
ZIPALIGN = BUILD_TOOLS / "zipalign"
APKSIGNER = BUILD_TOOLS / "apksigner"
ANDROID_JAR = SDK / "platforms" / "android-36" / "android.jar"
DEBUG_KEYSTORE = Path.home() / ".android" / "debug.keystore"


def main() -> int:
    if not IOSCACHE_SO.exists():
        print(f"Missing {IOSCACHE_SO}", file=sys.stderr)
        return 1
    if not DEBUG_KEYSTORE.exists():
        print(f"Missing {DEBUG_KEYSTORE} (run a debug Gradle build first)", file=sys.stderr)
        return 1

    with tempfile.TemporaryDirectory(prefix="hm-ioscache-split-") as tmpdir:
        tmp = Path(tmpdir)
        manifest = tmp / "AndroidManifest.xml"
        manifest.write_text(
            '<?xml version="1.0" encoding="utf-8"?>\n'
            '<manifest xmlns:android="http://schemas.android.com/apk/res/android"\n'
            '    package="org.harmonios.android"\n'
            '    split="ioscache"\n'
            '    android:versionCode="1"\n'
            '    android:versionName="0.1.0">\n'
            '    <uses-sdk android:minSdkVersion="31" android:targetSdkVersion="36" />\n'
            '    <application android:hasCode="false" android:extractNativeLibs="true" />\n'
            '</manifest>\n',
            encoding="utf-8",
        )
        base_apk = tmp / "manifest.apk"
        subprocess.run(
            [
                str(AAPT2), "link",
                "-o", str(base_apk),
                "-I", str(ANDROID_JAR),
                "--manifest", str(manifest),
                "--min-sdk-version", "31",
                "--target-sdk-version", "36",
                "--version-code", "1",
                "--version-name", "0.1.0",
            ],
            check=True,
        )

        unsigned_apk = tmp / "unsigned.apk"
        aligned_apk = tmp / "aligned.apk"
        shutil.copyfile(base_apk, unsigned_apk)
        # Android apksigner/PackageManager rejects ZIP64 LFH sentinels (0xFFFFFFFF),
        # while 2.31 GiB fits cleanly inside an unsigned 32-bit ZIP32 entry (< 4 GiB).
        zipfile.ZIP64_LIMIT = 0xFFFFFFFE
        print(f"Packing {IOSCACHE_SO} ({IOSCACHE_SO.stat().st_size / (1024**3):.2f} GiB) uncompressed (ZIP32)...")
        with zipfile.ZipFile(unsigned_apk, "a", compression=zipfile.ZIP_STORED, allowZip64=False) as zf:
            zf.write(IOSCACHE_SO, "lib/arm64-v8a/libhm_ioscache.so")

        print("Aligning split APK (16KB page alignment)...")
        subprocess.run(
            [str(ZIPALIGN), "-f", "-P", "16", "4", str(unsigned_apk), str(aligned_apk)],
            check=True,
        )

        print(f"Signing {OUT_APK} with debug keystore...")
        OUT_APK.parent.mkdir(parents=True, exist_ok=True)
        subprocess.run(
            [
                str(APKSIGNER), "sign",
                "--ks", str(DEBUG_KEYSTORE),
                "--ks-pass", "pass:android",
                "--key-pass", "pass:android",
                "--ks-key-alias", "androiddebugkey",
                "--v1-signing-enabled", "false",
                "--v2-signing-enabled", "true",
                "--v3-signing-enabled", "true",
                "--out", str(OUT_APK),
                str(aligned_apk),
            ],
            check=True,
        )
        print(f"Built {OUT_APK} ({OUT_APK.stat().st_size / (1024**3):.2f} GiB)")
    return 0


if __name__ == "__main__":
    raise SystemExit(main())

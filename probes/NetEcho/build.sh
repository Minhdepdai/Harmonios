#!/bin/bash
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORKSPACE=$(cd "$SCRIPT_DIR/../.." && pwd)
ARTIFACT_ROOT="$SCRIPT_DIR/artifact"
APP="$ARTIFACT_ROOT/NetEcho.app"
PACKAGE="$ARTIFACT_ROOT/package"
SDK_PATH=$(xcrun --sdk iphoneos --show-sdk-path)
TARGET=arm64-apple-ios27.0
BUNDLE=org.harmonios.net.echo
IDENTITY=${CODE_SIGN_IDENTITY:-F6DAB165255781A27F0377ACA75933AFAD6296F9}
PROFILE=${PROVISIONING_PROFILE:-$HOME/Library/Developer/Xcode/UserData/Provisioning\ Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision}
HOST=${NET_ECHO_HOST:-10.0.0.2}
PORT=${NET_ECHO_PORT:-51097}

case "$ARTIFACT_ROOT" in "$WORKSPACE"/probes/NetEcho/artifact) ;; *) echo "Unsafe artifact path" >&2; exit 2 ;; esac
rm -rf "$ARTIFACT_ROOT"
mkdir -p "$APP" "$PACKAGE/Payload" "$ARTIFACT_ROOT/signing"

xcrun --sdk iphoneos clang \
  -target "$TARGET" \
  -isysroot "$SDK_PATH" \
  -fdata-sections -ffunction-sections -Wall -Wextra -Werror \
  -DNET_ECHO_HOST="\"$HOST\"" -DNET_ECHO_PORT="$PORT" \
  "$SCRIPT_DIR/NetEcho.c" \
  -Wl,-dead_strip \
  -o "$APP/NetEcho"

cat > "$APP/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>NetEcho</string>
  <key>CFBundleIdentifier</key><string>$BUNDLE</string>
  <key>CFBundleName</key><string>NetEcho</string>
  <key>CFBundleDisplayName</key><string>NetEcho</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>MinimumOSVersion</key><string>27.0</string>
  <key>DTSDKName</key><string>iphoneos27.0</string>
  <key>DTPlatformName</key><string>iphoneos</string>
  <key>DTPlatformVersion</key><string>27.0</string>
  <key>CFBundleSupportedPlatforms</key><array><string>iPhoneOS</string></array>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>UIDeviceFamily</key><array><integer>1</integer></array>
  <key>UIRequiredDeviceCapabilities</key><array><string>arm64</string></array>
  <key>UILaunchScreen</key><dict/>
</dict></plist>
PLIST
plutil -lint "$APP/Info.plist"

security cms -D -i "$PROFILE" -o "$ARTIFACT_ROOT/signing/profile.plist"
plutil -convert xml1 "$ARTIFACT_ROOT/signing/profile.plist"
TEAM=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.developer.team-identifier' "$ARTIFACT_ROOT/signing/profile.plist")
APPLICATION_IDENTIFIER=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:application-identifier' "$ARTIFACT_ROOT/signing/profile.plist")
if [[ "$APPLICATION_IDENTIFIER" == "$TEAM.*" ]]; then
  APPLICATION_IDENTIFIER="$TEAM.$BUNDLE"
elif [[ "$APPLICATION_IDENTIFIER" != "$TEAM.$BUNDLE" ]]; then
  echo "Profile application identifier mismatch" >&2
  exit 2
fi
cp "$PROFILE" "$APP/embedded.mobileprovision"
cat > "$ARTIFACT_ROOT/signing/entitlements.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>get-task-allow</key><true/>
  <key>application-identifier</key><string>$APPLICATION_IDENTIFIER</string>
  <key>com.apple.developer.team-identifier</key><string>$TEAM</string>
</dict></plist>
PLIST
codesign --force --sign "$IDENTITY" --entitlements "$ARTIFACT_ROOT/signing/entitlements.plist" --timestamp=none "$APP"
codesign --verify --strict --verbose=2 "$APP"

ditto "$APP" "$PACKAGE/Payload/NetEcho.app"
(cd "$PACKAGE" && ditto -c -k --norsrc --noextattr --noqtn --keepParent Payload "$ARTIFACT_ROOT/NetEcho.ipa")

printf 'Built %s\n' "$ARTIFACT_ROOT/NetEcho.ipa"
printf 'Endpoint %s:%s; bundle %s\n' "$HOST" "$PORT" "$BUNDLE"

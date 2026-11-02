#!/bin/bash
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORKSPACE=$(cd "$SCRIPT_DIR/../.." && pwd)
ARTIFACT_ROOT="$WORKSPACE/artifacts/darwin-scheduling"
REQUEST=${1:-all}
SDK_PATH=$(xcrun --sdk iphoneos --show-sdk-path)
TARGET=arm64-apple-ios27.0
IDENTITY=${CODE_SIGN_IDENTITY:-F6DAB165255781A27F0377ACA75933AFAD6296F9}
PROFILE=${PROVISIONING_PROFILE:-$HOME/Library/Developer/Xcode/UserData/Provisioning\ Profiles/62c095c5-8e61-4208-a0a8-b799692976be.mobileprovision}

case "$REQUEST" in
  main-async|dispatch-after|cf-timer|kqueue|transaction|vm-map|thread-create|thread-running|requeue|cf-requeue|all) ;;
  *) echo "Usage: $0 [main-async|dispatch-after|cf-timer|kqueue|transaction|vm-map|thread-create|thread-running|requeue|cf-requeue|all]" >&2; exit 2 ;;
esac

build_one() {
  local variant=$1 mode executable bundle build_dir app signing_dir
  case "$variant" in
    main-async) mode=1; executable=SchedulingMainAsync ;;
    dispatch-after) mode=2; executable=SchedulingDispatchAfter ;;
    cf-timer) mode=3; executable=SchedulingCFTimer ;;
    kqueue) mode=4; executable=SchedulingKqueue ;;
    transaction) mode=5; executable=SchedulingTransaction ;;
    vm-map) mode=5; executable=SchedulingVmMap ;;
    thread-create) mode=6; executable=SchedulingThreadCreate ;;
    thread-running) mode=7; executable=SchedulingThreadRunning ;;
    requeue) mode=8; executable=SchedulingRequeue ;;
    cf-requeue) mode=9; executable=SchedulingCFRequeue ;;
  esac
  bundle="org.harmonios.scheduling.${variant//-/.}"
  build_dir="$ARTIFACT_ROOT/build/$variant"
  app="$build_dir/$executable.app"
  signing_dir="$build_dir/signing"
  case "$build_dir" in "$ARTIFACT_ROOT"/build/*) ;; *) echo "Unsafe build path" >&2; return 2 ;; esac
  rm -rf "$build_dir"
  mkdir -p "$app" "$signing_dir" "$ARTIFACT_ROOT/device-ipa"

  if [[ "$variant" == transaction ]]; then
    xcrun --sdk iphoneos swiftc \
      -target "$TARGET" \
      -sdk "$SDK_PATH" \
      "$SCRIPT_DIR/TransactionProbe.swift" \
      -framework QuartzCore -framework Foundation \
      -o "$app/$executable"
  else
    xcrun --sdk iphoneos clang \
      -target "$TARGET" \
      -isysroot "$SDK_PATH" \
      -fdata-sections -ffunction-sections \
      -DPROBE_MODE="$mode" \
      "$SCRIPT_DIR/SchedulingProbe.c" \
      -framework CoreFoundation \
      -o "$app/$executable"
  fi

  cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>CFBundleExecutable</key><string>$executable</string>
  <key>CFBundleIdentifier</key><string>$bundle</string>
  <key>CFBundleName</key><string>$executable</string>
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
  plutil -lint "$app/Info.plist"

  security cms -D -i "$PROFILE" -o "$signing_dir/profile.plist"
  plutil -convert xml1 "$signing_dir/profile.plist"
  local team application_identifier
  team=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.developer.team-identifier' "$signing_dir/profile.plist")
  application_identifier=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:application-identifier' "$signing_dir/profile.plist")
  if [[ "$application_identifier" == "$team.*" ]]; then
    application_identifier="$team.$bundle"
  elif [[ "$application_identifier" != "$team.$bundle" ]]; then
    echo "Profile application identifier mismatch: $application_identifier vs $team.$bundle" >&2
    return 2
  fi
  [[ $(/usr/libexec/PlistBuddy -c 'Print :Entitlements:get-task-allow' "$signing_dir/profile.plist") == true ]]
  cp "$PROFILE" "$app/embedded.mobileprovision"
  cat > "$signing_dir/entitlements.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0"><dict>
  <key>get-task-allow</key><true/>
  <key>application-identifier</key><string>$application_identifier</string>
  <key>com.apple.developer.team-identifier</key><string>$team</string>
</dict></plist>
PLIST
  codesign --force --sign "$IDENTITY" --entitlements "$signing_dir/entitlements.plist" --timestamp=none "$app"
  codesign --verify --strict --verbose=2 "$app"
  mkdir -p "$build_dir/package/Payload"
  ditto "$app" "$build_dir/package/Payload/$executable.app"
  (cd "$build_dir/package" && ditto -c -k --norsrc --noextattr --noqtn --keepParent Payload "$ARTIFACT_ROOT/device-ipa/$executable.ipa")
  echo "Built $ARTIFACT_ROOT/device-ipa/$executable.ipa"
}

case "$REQUEST" in
  all) for variant in main-async dispatch-after cf-timer kqueue transaction vm-map thread-create thread-running requeue cf-requeue; do build_one "$variant"; done ;;
  *) build_one "$REQUEST" ;;
esac

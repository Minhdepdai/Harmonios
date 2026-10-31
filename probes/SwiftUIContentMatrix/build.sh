#!/bin/bash
set -euo pipefail

SCRIPT_DIR=$(cd "$(dirname "${BASH_SOURCE[0]}")" && pwd)
WORKSPACE=$(cd "$SCRIPT_DIR/../.." && pwd)
ARTIFACT_ROOT="$WORKSPACE/artifacts/swiftui-content-matrix/native"
REQUEST=${1:-all}
PLATFORM=${2:-simulator}

case "$REQUEST" in
  A|a|B|b|C|c|all) ;;
  *) echo "Usage: $0 {A|B|C|all} [simulator|device]" >&2; exit 2 ;;
esac
case "$PLATFORM" in
  simulator|device) ;;
  *) echo "Platform must be simulator or device." >&2; exit 2 ;;
esac

if [[ "$PLATFORM" == simulator ]]; then
  SDK=iphonesimulator
  TARGET=arm64-apple-ios27.0-simulator
  SUPPORTED_PLATFORM=iPhoneSimulator
else
  SDK=iphoneos
  TARGET=arm64-apple-ios27.0
  SUPPORTED_PLATFORM=iPhoneOS
fi
SDK_PATH=$(xcrun --sdk "$SDK" --show-sdk-path)
mkdir -p "$ARTIFACT_ROOT/build" "$ARTIFACT_ROOT/device-ipa"

build_one() {
  local variant=$1
  local lower bundle executable app build_dir source scene_delegate
  local -a sources
  lower=$(printf '%s' "$variant" | tr 'A-Z' 'a-z')
  bundle="org.harmonios.contentmatrix.$lower"
  executable="ContentMatrix$variant"
  build_dir="$ARTIFACT_ROOT/build/$variant"
  app="$build_dir/$executable.app"
  source="$SCRIPT_DIR/Sources/$variant.swift"
  sources=("$SCRIPT_DIR/Shared/ContentDiagnostics.swift")
  if [[ "$variant" == C ]]; then
    scene_delegate="SwiftUI.AppSceneDelegate"
  else
    scene_delegate="ContentMatrix${variant}SceneDelegate"
    sources+=("$SCRIPT_DIR/Shared/ProbeViewController.swift")
  fi
  sources+=("$source")

  case "$build_dir" in "$ARTIFACT_ROOT"/build/[ABC]) ;; *) echo "Unsafe build path: $build_dir" >&2; exit 2 ;; esac
  [[ -f "$source" ]] || { echo "Missing source: $source" >&2; return 1; }
  rm -rf "$build_dir"
  mkdir -p "$app"

  echo "[build $variant/$PLATFORM] target=$TARGET sdk=$SDK_PATH"
  # All application source is compiled directly from Shared plus exactly one
  # independent entry point. No native/runtime/cache source is involved.
  xcrun --sdk "$SDK" swiftc \
    -parse-as-library \
    -target "$TARGET" \
    -sdk "$SDK_PATH" \
    -module-name "$executable" \
    "${sources[@]}" \
    -o "$app/$executable"

  cat > "$app/Info.plist" <<PLIST
<?xml version="1.0" encoding="UTF-8"?>
<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">
<plist version="1.0">
<dict>
  <key>CFBundleDevelopmentRegion</key><string>en</string>
  <key>CFBundleExecutable</key><string>$executable</string>
  <key>CFBundleIdentifier</key><string>$bundle</string>
  <key>CFBundleInfoDictionaryVersion</key><string>6.0</string>
  <key>CFBundleName</key><string>$executable</string>
  <key>CFBundlePackageType</key><string>APPL</string>
  <key>CFBundleShortVersionString</key><string>1.0</string>
  <key>CFBundleVersion</key><string>1</string>
  <key>DTPlatformName</key><string>$SDK</string>
  <key>DTPlatformVersion</key><string>27.0</string>
  <key>DTSDKName</key><string>${SDK}27.0</string>
  <key>LSRequiresIPhoneOS</key><true/>
  <key>MinimumOSVersion</key><string>27.0</string>
  <key>CFBundleSupportedPlatforms</key><array><string>$SUPPORTED_PLATFORM</string></array>
  <key>UIDeviceFamily</key><array><integer>1</integer></array>
  <key>UIRequiredDeviceCapabilities</key><array><string>arm64</string></array>
  <key>UIApplicationSceneManifest</key>
  <dict>
    <key>UIApplicationSupportsMultipleScenes</key><false/>
    <key>UISceneConfigurations</key>
    <dict>
      <key>UIWindowSceneSessionRoleApplication</key>
      <array><dict>
        <key>UISceneConfigurationName</key><string>Default Configuration</string>
        <key>UISceneDelegateClassName</key><string>$scene_delegate</string>
      </dict></array>
    </dict>
  </dict>
  <key>UILaunchScreen</key><dict/>
</dict>
</plist>
PLIST
  plutil -lint "$app/Info.plist"

  if [[ "$PLATFORM" == device ]]; then
    # Harmony's loader requires a real LC_CODE_SIGNATURE and entitlements. The
    # default is ad-hoc signing with get-task-allow; development signing can be
    # selected with CODE_SIGN_IDENTITY and PROVISIONING_PROFILE.
    local identity=${CODE_SIGN_IDENTITY:--}
    local signing_dir="$build_dir/signing"
    local decoded="$signing_dir/profile.plist"
    local application_identifier="" team_identifier=""
    mkdir -p "$signing_dir"
    if [[ -n "${PROVISIONING_PROFILE:-}" ]]; then
      [[ -f "$PROVISIONING_PROFILE" ]] || { echo "Profile not found: $PROVISIONING_PROFILE" >&2; return 1; }
      security cms -D -i "$PROVISIONING_PROFILE" -o "$decoded"
      plutil -convert xml1 "$decoded"
      application_identifier=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:application-identifier' "$decoded")
      team_identifier=$(/usr/libexec/PlistBuddy -c 'Print :Entitlements:com.apple.developer.team-identifier' "$decoded")
      [[ $(/usr/libexec/PlistBuddy -c 'Print :Entitlements:get-task-allow' "$decoded") == true ]] || { echo "Profile does not allow get-task-allow." >&2; return 1; }
      if [[ "$application_identifier" == "$team_identifier.*" ]]; then
        application_identifier="$team_identifier.$bundle"
      elif [[ "$application_identifier" != "$team_identifier.$bundle" ]]; then
        echo "Profile application identifier $application_identifier does not match $team_identifier.$bundle" >&2
        return 1
      fi
      cp "$PROVISIONING_PROFILE" "$app/embedded.mobileprovision"
    fi
    {
      echo '<?xml version="1.0" encoding="UTF-8"?>'
      echo '<!DOCTYPE plist PUBLIC "-//Apple//DTD PLIST 1.0//EN" "http://www.apple.com/DTDs/PropertyList-1.0.dtd">'
      echo '<plist version="1.0"><dict>'
      echo '<key>get-task-allow</key><true/>'
      if [[ -n "$application_identifier" ]]; then
        printf '<key>application-identifier</key><string>%s</string>\n' "$application_identifier"
        printf '<key>com.apple.developer.team-identifier</key><string>%s</string>\n' "$team_identifier"
      fi
      echo '</dict></plist>'
    } > "$signing_dir/entitlements.plist"
    codesign --force --sign "$identity" --entitlements "$signing_dir/entitlements.plist" --timestamp=none "$app"
    codesign --verify --strict --verbose=2 "$app"
    codesign -d --entitlements :- --xml "$app" > "$build_dir/signed-entitlements.plist"
    /usr/bin/file "$app/$executable" > "$build_dir/macho.txt"
    /usr/bin/nm -u "$app/$executable" > "$build_dir/undefined-symbols.txt" || true

    local package_dir="$build_dir/package"
    local ipa="$ARTIFACT_ROOT/device-ipa/$executable.ipa"
    mkdir -p "$package_dir/Payload"
    ditto "$app" "$package_dir/Payload/$executable.app"
    rm -f "$ipa"
    (cd "$package_dir" && ditto -c -k --norsrc --noextattr --noqtn --keepParent Payload "$ipa")
    echo "[build $variant/device] signed IPA: $ipa"
  else
    echo "[build $variant/simulator] app: $app"
  fi
}

case "$REQUEST" in
  all) build_one A; build_one B; build_one C ;;
  A|a) build_one A ;;
  B|b) build_one B ;;
  C|c) build_one C ;;
esac

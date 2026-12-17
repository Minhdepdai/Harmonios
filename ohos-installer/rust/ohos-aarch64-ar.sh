#!/usr/bin/env bash
set -euo pipefail
OHOS_SDK="${OHOS_NDK_HOME:-/Applications/DevEco-Studio.app/Contents/sdk/default/openharmony}"
exec "$OHOS_SDK/native/llvm/bin/llvm-ar" "$@"

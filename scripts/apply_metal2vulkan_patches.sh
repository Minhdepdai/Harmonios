#!/usr/bin/env bash
set -euo pipefail
ROOT="$(cd "$(dirname "$0")/.." && pwd)"
M2V="$ROOT/external_refs/metal2vulkan"
for p in "$ROOT"/patches/metal2vulkan/*.patch; do
  [ -f "$p" ] || continue
  if git -C "$M2V" apply --reverse --check "$p" >/dev/null 2>&1; then
    echo "already applied: $(basename "$p")"
  else
    git -C "$M2V" apply "$p"
    echo "applied: $(basename "$p")"
  fi
done

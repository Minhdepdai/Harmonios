#!/bin/sh
set -eu
ROOT=$(CDPATH= cd -- "$(dirname -- "$0")/.." && pwd)
# Keep one cache for the active checkout; host packers do not need DWARF.
export CARGO_TARGET_DIR="$ROOT/artifacts/host-tools-target"
export CARGO_PROFILE_DEV_DEBUG=0
cargo build --locked --manifest-path "$ROOT/tools/converter/Cargo.toml"
mkdir -p "$ROOT/artifacts/bin"
cp "$CARGO_TARGET_DIR/debug/harmonios" "$ROOT/artifacts/bin/harmonios.next"
mv "$ROOT/artifacts/bin/harmonios.next" "$ROOT/artifacts/bin/harmonios"

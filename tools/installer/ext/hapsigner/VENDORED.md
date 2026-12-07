# Vendored hapsigner-rs

- Upstream: https://github.com/harmony-contrib/hapsigner-rs (MIT, see LICENSE)
- Commit: 3cc0e212af61fdcfa005c445ae7ea82df2c9f5a1 (2026-11-16), crate version 0.2.0
- Local changes: relaxed `time = "=0.3.44"` to `"0.3.44"` so it resolves together with
  `plist 1.10` (requires `time >= 0.3.47`) used by `harmonios-runtime`; removed the
  `[profile.release]` table (ignored for non-root packages). Tests, fixtures and docs
  were not copied.

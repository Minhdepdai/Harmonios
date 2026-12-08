# Vendored aea-tools

- Upstream: https://github.com/GavBog/aea-tools (MIT OR Apache-2.0)
- Crate version: 0.1.1
- Local changes:
  - Removed the `[workspace]` table (`members = ["examples/*"]`) since only the library crate is vendored.
  - Fixed `AeaReader::cluster_count()` to divide `raw_size` (decompressed length) instead of `container_size` (compressed length), which previously truncated compressed archives at `ceil(container_size / cluster_size) * cluster_size` (e.g. 2304 MiB on iOS 27.0 SystemOS) and panicked in `AeaStream`.
  - Extended LZFSE segment detection to cover all `bvx2`/`bvx1`/`bvxn`/`bvx-` block magics and replaced unchecked slice indexing in `AeaStream` with a bounds error.

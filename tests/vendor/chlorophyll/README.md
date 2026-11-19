# Chlorophyll CoreAnimation scenes

Pinned upstream: `ry-diffusion/Chlorophyll` at
`787338fc7c297f54e2000bca02f4fa36f1154c5a`.
Original paths, URLs, hashes and local adaptation are in `source-manifest.json`.
Keep the MIT license, original SPDX notice and upstream NOTICE alongside this file.

Only the original `main` is guarded by `CHLOROPHYLL_SCENES_ONLY`. Scene construction
and the PPM writer are unchanged. Harmonios' adapter selects native Apple Metal or
the production `hm_ca_renderer_render_layer` path instead of BGMTL registration.
No freedreno, kernel, AIR frontend or Apple firmware files are included.

Run from the repository root on macOS:

```sh
python3 tools/run_chlorophyll_ca_compare.py --output /absolute/new/output-directory
```

The output directory must be new. The script keeps commands, exit codes, source
hashes, upstream revision, build logs, PPM captures and raw pixel differences.
It reuses `artifacts/host-tools-target`, with a 9 GiB starting-space guard including
the project's 8 GiB reserve. It does not install or restart anything on the phone.
Successful runs remove their host executables after recording hashes; use
`--keep-binaries` to retain them for debugging. Failed captures retain the binary.

`--trace-descriptors` logs real facade pipeline/pass descriptors and supplied
function constants, delegating calls unchanged. Mapping diagnostics compile only
with `HM_CA_CONSTANT_AUDIT`; normal host and phone builds omit them.
`--direct-render` uses the upstream one-shot CARenderer sequence with the same
facade device. `--explicit-context` binds a CAContext in that sequence (including
the native reference); these controls distinguish setup from bridge behavior.

`captured` means only that rendering returned and produced nonzero bytes. It is
not a correctness verdict. The CPU `renderInContext:` output does not implement
all private filters; compare native Metal with the facade, not just with CPU.
The upstream 200 ms native readback delay remains a diagnostic precaution, not
a performance measurement or proof of synchronization. Scene 2's original
CATextLayer orientation is deliberately unchanged in both paths. Missing optional
effect classes are explicit skips; all seven scenes still need pixel review.
These macOS results do not establish Harmony device, Toggle or Liquid Glass
acceptance. Differences across repeated runs must also be investigated.

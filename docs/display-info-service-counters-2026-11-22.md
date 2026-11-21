# 2026-11-22: CoreAnimation service counters on device

Continued the same Toggle goal. Added bounded per-process counts to the
existing guest state snapshot instead of mirroring guest stderr through the
signal path. The counts report matching 0x9d28 requests received by
`CoreAnimationRenderService`, valid DisplayInfo replies prepared, replies
successfully queued, and matching local replies successfully copied to the
guest receive buffer. Counters are observational and do not change request,
reply, scheduling, or rendering behavior.

## Build and device result

The signed `hmruntime@default` HSP is in
`artifacts/navigation-20261122/fbs-mode-reverse/display-info-service-counters/`
with SHA-256
`721b469d15ef945c4c2f4f1819e9b851ef29fe21f31c6d44f1de88ce21b5812b`.
It used the existing Cargo target and cache; no guest HAP, sysroot, or large
cache was rebuilt. The phone was intentionally force-stopped to replace only
the HSP, then the original installed Toggle guest was started with `--fast`.

Cold start PID 46463 produced a real first frame. Before input, the existing
`ManagedGuestState` snapshots showed the four counters at 8/8/8/8. One isolated
short tap at the calibrated Toggle point reached native `valueChanged(true)`.
The 12-second acceptance window found no later presented frame; frame sequence
4 is from before that callback, and the SwiftUI state swatch remained entirely
red. The touch queue drained and scene generations were balanced at 3/3.

After the tap, the counters were 9/9/9/9. This proves one additional 0x9d28
request entered the CoreAnimation service, the service generated a valid
DisplayInfo reply, the reply entered the local Mach queue, and the guest copied
that reply out. The counters do **not** prove QuartzCore decoded or accepted
the fields. The animated Toggle still failed to update.

Evidence: `display-info-service-counters/cold/`,
`display-info-service-counters/tap/result.json`, and
`display-info-service-counters/state-after-tap.log`. Two focused Rust tests pass:
`render_server_delivers_host_display_info` verifies the 9d28 OOL reply and all
four counter stages; `core_animation_transport_accepts_async_and_rejects_unknown_sync`
guards existing transport behavior. One initial test invocation used `--exact`
without the module-qualified test name and therefore ran zero tests; it was
rerun with the filter above and passed.

## Next diagnostic

The transport hypothesis is resolved for this PID. Next inspect the reply as
QuartzCore consumes it: whether the CADisplay mode collection contains a valid
mode, what mode width/height/refresh and timing getters return, and which
descriptor or field validation rejects it. Compare the live values to the
already captured mode and 24-byte rate records before changing the reply again.
Keep the original animation-enabled Toggle and require a callback-after frame
as the first functional gate.

Disk remained about 76 GiB free, above the 9 GiB build start threshold and 8 GiB
hard floor. The diagnostic HSP remains installed in a live host PID; preserve
that process until its current state and logs have been collected. Do not clean
the worktree or rebuild the cache.

## QuartzCore mode decoding and native scene configuration

The old diagnostic host PID 46463 was still live with 9/9/9/9 and frame 4;
its state was saved before replacement. All subsequent paths below are under
`artifacts/navigation-20261122/fbs-mode-reverse/`. Each build replaced only
`hmruntime@default` and reused the installed Toggle guest and cache.

- `display-mode-consumption/`, PID 50480: QuartzCore listed display ID 1,
  but current and preferred modes were 0x0 at 0 Hz and available modes was
  empty. The service counters showed 12/12/12/12 after the getter reads.
  The original cache shard links were broken; small disassembly windows
  were instead read from the existing `libhm_ioscache.so` with
  `harmonios cache-disassemble`, without copying the file.
- `display-mode-update/`, PID 57321: an explicit `-[CADisplay update]`
  returned; the available-mode list remained empty and rate 0 Hz.
- `display-rate-length/`, PID 59522: the client check at `0x1845ba558`
  compared descriptor length at message offset 88 with its inline copy at
  offset 312 for this string layout. The fourth OOL descriptor was 24 bytes
  while the inline copy was zero. Both now derive from the same 24-byte
  rate record. The focused Rust IPC test passed, and on device current,
  preferred and available modes all read back as 1272x2860 at 60 Hz. FBS
  still rejected the native configuration because its scale was 2.0 vs.
  the host's 3.5. The first animated short tap produced a callback, then
  timed out waiting for a new frame.
- `display-native-scale/`, PID 61651: FBS's mode override and copy methods
  held onto the real CADisplay and adopted scale 3.5. Passing logical bounds
  to `nativeBounds:` divided them by 3.5 a second time, so the debug build
  rejected the resulting 103.837x233.469 bounds. No tap was tested.
- `display-native-pixel-bounds/`, PID 63161: passing native pixel bounds
  produced the expected 363.429x817.143 logical bounds, scale 3.5, and a
  non-null CADisplay. The screen reported that it shared the configuration,
  and the window had matching geometry. Cold first frame passed. The first
  isolated tap produced `valueChanged(true)`, consumed scene events 3/3 and
  drained touches, but frame 4 was still the last frame after the 12-second
  gate and the state swatch was red. The verifier stopped on the first
  failure, so this is not a ten-toggle result. See `display-mode.log` and
  `tap/result.json` in the candidate directory.

The final candidate HSP SHA-256 is
`bcca0fb72818230ef92d322ff37fb7a44f86cff86e04320bed8d06a81b11fd40`.
PID 63161 was left running. The rate-length fix and native configuration
candidate remain in the worktree along with the temporary getter probe;
no other staged edits were changed. In this build a usable native display
mode and the geometry override are insufficient to animate the Toggle.
Next compare actual scheduler timing inputs against the old zero-tick
trace. `timingsControl` itself just returns an embedded object's address;
its existence is not proof of live timing samples. No full acceptance or
same-package Navigation/Counter retest was performed on this build. The
subsequent tick, update phase, and same-package regression evidence is in
`toggle-update-phases-2026-11-22.md`.

Space remained about 76 GiB free; no cache repack or additional Cargo
target was needed.

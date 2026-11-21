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

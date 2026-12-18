# 2026-11-22: QuartzCore DisplayInfo wire observation

Continued on `main` using the same Toggle guest (`f866fea868a53cf5a46d6a25e277abbe`)
and Harmony device `10.0.0.140:37269`. The signed input runtime and all experiment
outputs are under `artifacts/navigation-20261122/fbs-mode-reverse/`.

## Request proof

One low-overhead log was added after the existing Darwin Mach-send path copied
the guest's outgoing message. It is limited to the matching Apple cache UUID and
messages 0x9d27..0x9d29; it does not edit the guest message. Candidate HSP
`display-info-wire-observation/hmruntime-default-signed.hsp`, SHA-256
`87dd0670cc48f478ce619645399229f54724094e775299dfabcc11aa8e8b7d7a`.

On cold launch, host PID 35370 emitted these outgoing 36-byte requests to remote
port 0x403 with reply port 0xa03:

- 0x9d27, selector 0
- 0x9d28, selector 1, repeated eight times during launch and display setup
- 0x9d29, also repeated

After one isolated Toggle tap, another 0x9d27 was sent, followed by another
0x9d28. The event handler still returned `valueChanged(true)`, the touch queue
drained, and no callback-after frame was presented within 12 seconds. See
`display-info-wire-observation/wire-before-tap.log`, `wire-after-tap.log`,
and `tap/result.json`.

The logged Darwin syscall return is zero. This proves that the guest issued the
message and the compatibility syscall accepted the send. It does not prove that
the CoreAnimation service handler processed the request or that QuartzCore
consumed its reply. The corresponding runtime console lines were not present in
the collected device logs, so the service/reply portion remains unresolved.

## Diagnostic limitation and restore

A second candidate mirrored `CoreAnimation ...` guest-console lines to hilog.
That candidate crashed before its first frame (PID 40406, SIGSEGV); preserve its
failure at `display-info-wire-observation/cold-v3/`. The extra mirroring was
removed from source and must not be retained as a renderer fix or used to infer
that DisplayInfo itself crashes.

The phone was force-stopped intentionally and the previously signed
`tsd-source-aligned` HSP was reinstalled using `hdc install -r`. The successful
install receipt is `display-info-wire-observation/restore-install.log`; the
host was left stopped. No guest IPA, sysroot, cache, or build target was rebuilt.
Available disk space was about 77 GiB throughout, above the 9 GiB build start
threshold and 8 GiB hard floor.

Next, prove whether 0x9d28 reached `CoreAnimationRenderService::handle_mach`
and whether a reply was queued and copied out. Add a bounded service-side
structured diagnostic with a matching guest identity, or expose a test-only
counter through the existing report path; keep the request bytes and reply ABI
unchanged. Do not infer service receipt from the sender's successful Mach call.

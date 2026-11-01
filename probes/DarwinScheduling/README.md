# Independent Darwin scheduling probes

These are small, standalone arm64 iOS executables. They do not create UIKit scenes, nest `dispatch_main`, use `siglongjmp`, reset private queue state, or fake timers. The final callback writes the result and exits the standalone process; the outer Harmonios watchdog is only a backstop.

## Build

```sh
./probes/DarwinScheduling/build.sh all
```

Outputs under `artifacts/darwin-scheduling/device-ipa/`:

- `SchedulingMainAsync.ipa`: six main→main callbacks (plus worker→main when worker creation is supported), checking FIFO, callback entry, and normal return.
- `SchedulingDispatchAfter.ipa`: four `dispatch_after_f` callbacks at increasing deadlines.
- `SchedulingCFTimer.ipa`: a repeating `CFRunLoopTimer`, invalidation, and a separately cancelled timer.
- `SchedulingKqueue.ipa`: bare `EVFILT_TIMER`, one-shot drain, reset and deletion.
- `SchedulingTransaction.ipa`: an animation-free explicit `CATransaction`, separately recording `caTransactionCompletion` and `caTransactionCompletionAsync`.

The signing inputs default to the existing local development identity/profile and can be overridden with `CODE_SIGN_IDENTITY` and `PROVISIONING_PROFILE`.

## Run on the physical iPhone

```sh
xcrun devicectl device install app --device 00008120-000118802693C01E \
  artifacts/darwin-scheduling/build/main-async/SchedulingMainAsync.app
xcrun devicectl --timeout 20 device process launch \
  --device 00008120-000118802693C01E \
  --terminate-existing --console org.harmonios.scheduling.main.async
```

## Run on Harmony

```sh
harmonios install artifacts/darwin-scheduling/device-ipa/SchedulingMainAsync.ipa \
  --device 10.0.0.140:37269 --no-launch
harmonios run-device --device 10.0.0.140:37269 --no-clean \
  --ability HarmoniosSpecifiedAbility --timeout 30 \
  --output artifacts/darwin-scheduling/guest/main-async
```

Use the corresponding app path, bundle ID and output directory for the other variants. Evidence is emitted as `SCHEDULING_PROBE_JSON` lines.

## Current P1 result

- iPhone: all six main→main callbacks execute and return in FIFO order, ending in `pass`.
- Harmony guest: the same six callbacks execute and return in FIFO order, ending in `pass` (`guest/main-async-2`). `pthread_create` fails separately and is not mislabeled as a main-queue delivery failure.
- The final standalone-process `exit` is followed by the outer diagnostic timeout in the guest; the completed callback sequence, not timeout alone, determines P1.

## Current P2 result

- iPhone: `commit-before`, `commit-after`, `caTransactionCompletion`, `caTransactionCompletionAsync`, `pass`.
- Harmony guest: the same ordered evidence and `pass` (`guest/transaction`). Completion entry and subsequent async entry are independently proven.

No runtime, cache, SwiftUI demo, or Render Server protocol changes are part of this probe.

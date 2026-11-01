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
- `SchedulingVmMap.ipa`: a direct anonymous `mach_vm_map` request and its returned address.
- `SchedulingThreadCreate.ipa`: MIG 3411 `thread_create` followed by MIG 3600 `thread_terminate`, validating the non-running thread resource and MOVE_SEND lifecycle without claiming guest execution.
- `SchedulingThreadRunning.ipa`: MIG 3412 with a validated ARM64 entry and a guarded fault after entry, used to verify native dynamic-thread entry and cleanup without claiming normal pthread return.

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

## Current P3 result

- iPhone native: bare `EVFILT_TIMER` returns one expiry (`filter=-7, data=1`), then one-shot drain and deletion return zero.
- Harmony guest with the new ordinary kqueue core: `guest/kqueue-new-core-3` produces the same sequence. `kqueue()` and 32-byte `kevent` syscall 363 are implemented; 369/kevent64 is not claimed.
- Other filters, calendar absolute deadlines and the final Harmony reactor/backend remain separate work. The core uses real process-clock deadlines and balanced gate hooks, not fabricated expiry.

## Current thread-resource result

- Harmony guest: `thread_create` returns `result=0, thread=3331`, then `thread_terminate` returns `result=0` (`guest/thread-resource`).
- This milestone covers a send-only, initially non-running thread object, registered-name validation, MOVE_SEND consumption, copied-right preservation, terminated-state replies and copyout rollback. It does **not** claim `thread_create_running`, `pthread_create`, dynamic guest execution, timer expiry or SwiftUI rendering.
## Current dynamic-thread result and boundary

- MIG 3412 accepts a validated ARM64 state, publishes a real start record, and the native runner consumes it. `guest/thread-running-raw-data` records `Dynamic entry pc=...1e0` and a guarded exit at `...1f8`.
- BSD 360 now constructs the `_pthread_start` state, initializes the actual kport byte offset (`tsd_offset + machSelfOffset`), and restores guest `tpidr_el0` around execution. The actual worker reaches libdispatch but stops at `Voucher resurrection`; worker→main delivery is not accepted yet.
- This milestone does not claim complete `pthread_create`, normal worker exit, dispatch_after_f, or SwiftUI rendering. Voucher lifecycle remains an explicit blocker.
- P1/P2 did not require runtime changes. These milestones change only Darwin/MIG runtime and independent probe code; no SwiftUI demo or Render Server protocol is changed.

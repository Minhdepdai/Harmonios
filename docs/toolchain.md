# Unified Harmonios toolchain

`tools/converter/src/main.rs` is the entry point for the Rust `harmonios` CLI.
`src/toolkit/` implements the host tools. CMake invokes the same CLI with Cargo;
there is no Python subprocess in the native build or device-run path.

当前 SwiftUI 探针、真机验收、恢复和缓存清理流程见
[SwiftUI 工具链与可复现迭代流程](swiftui-iteration-workflow.md)。

```sh
cargo install --path tools/converter --locked
harmonios install '/path/to/App.ipa'       # .app directories also supported
harmonios run org.example.App
harmonios debug org.example.App
```

`install` prepares, incrementally builds, signs and installs the actual native
App target. It now stops after installation by default; `--launch` also launches
and collects a run. `--no-launch` remains accepted. Local imported copies and
bundle identifiers are recorded under `artifacts/cli/`; `harmonios apps` lists
these records. They are workspace registrations, not a device inventory. A
failed deployment is recorded with `installed=false` so it can be retried.

`run BUNDLE_ID` selects the cached App, incrementally rebuilds/signs/installs the
host and launches `HarmoniosSpecifiedAbility`, then returns immediately.
`debug BUNDLE_ID` follows the same path and waits for the diagnostic report,
saving frame statistics and a screenshot only after the report confirms that
the selected guest executed and produced a valid guest frame. Normal device
runs reuse an identical cache HSP instead of transferring it again. All three commands accept
`--device ID`, `--bundle HOST_BUNDLE`, `--output DIR` and `--timeout SECONDS`.
The positional bundle ID is the **guest** CFBundleIdentifier; `--bundle` selects
the Harmony host (default `fun.oboard.hamintosh`). Explicit guest selection wins
over old guest-only markers.

For repeated runs on the **same device with the same signed host**, use
`harmonios run org.example.App --fast` or `harmonios debug org.example.App --fast`.
This explicitly skips building and installing. It checks the locally staged
App identity but cannot detect a separately replaced host installation. Omit
`--fast` after changing native code, devices, or host installations.
`--rebuild` explicitly selects the normal incremental deployment path.
`install --guest-only` retains the advanced sandbox transfer path and requires
an already compatible host; it does not rebuild the signed native App code.

```sh
harmonios debug org.example.App collect     # collect without restarting
harmonios debug org.example.App logs        # snapshot runtime HiLog
harmonios debug org.example.App status      # host PID; not a rendering verdict
harmonios debug org.example.App threads     # thread/block-channel information
harmonios debug org.example.App memory      # host memory usage
harmonios debug org.example.App crashes     # latest three host crash records
harmonios debug org.example.App screenshot
harmonios debug org.example.App frames      # latest local frame diagnostics
harmonios debug org.example.App report      # latest local full report
harmonios debug org.example.App analyze     # existing fault analysis
harmonios debug org.example.App stop        # stop the shared Harmony host
```

Output defaults to `artifacts/debug/BUNDLE_ID/TIMESTAMP-PID/`. `report`, `frames`
and `analyze` work offline; use `--output DIR` to select an older evidence folder.
Fault analysis falls back to the report's raw registers/status/frame evidence
when the original cache needed for symbolication is unavailable, and explicitly
records the symbolication error. Captured guest signals or scene faults make
`debug` return a nonzero exit code after saving the report.
Other diagnostics address the shared host and do not assert that the requested
guest is currently active. The default debug output and incomplete-run evidence
are preserved even when collection times out. A report containing a runtime
fault or diagnostic timeout is evidence, not an assertion that the App passed;
inspect its status, signal and actual frame pixels.

`convert` produces audited AOT source artifacts; those sources still require
compilation and HAP signing before execution. Advanced `run-device` and
`collect-device` remain available for low-level automation.

## App command validation (2026-11-04)

The installed CLI was exercised on Harmony device `10.0.0.140:37269`:

- B `.ipa` installation stops without launching and reuses the installed cache
  HSP; `debug B --fast` produces the same real red-frame hash as the clean run.
- C `.app` installation, `run C --fast`, then `debug C collect` produce a
  report for C and a verified JPEG screenshot, without a second launch.
- `status`, `threads`, `memory`, `crashes`, `logs`, `screenshot`, local `frames`,
  `report` and fallback `analyze` were exercised. Read-only commands remain
  available while an app build/run holds the selection lock.
- Report collection waits past reports belonging to other guests. Missing
  arguments, conflicting options, unsafe IDs and captured faults have focused
  regression coverage. Screenshots reject stale/missing/incomplete JPEG files.

The converter suite passes 48 tests; an additional focused collection-filter
regression passes after that run. Four Mac renderer window/scale cases pass.
These checks establish tooling behavior and first-frame evidence, not full
SwiftUI lifecycle, touch, subsequent frames or performance acceptance.

## Commands

| Command | Replaces the former tool |
| --- | --- |
| `prepare-ipa IPA` | `prepare_ipa.py` |
| `pack-macho IMAGE OUTPUT [--role target\|bootstrap\|dyld]` | `pack_macho.py` |
| `pack-probe IMAGE ASSEMBLY` | `pack_probe.py` |
| `pack-darwin-probe OUTPUT` | `pack_darwin_probe.py` |
| `make-bootstrap-fixture OUTPUT --clang CLANG --objcopy OBJCOPY` | `make_bootstrap_fixture.py` |
| `prepare-bootstrap DYLD CACHE OUTPUT` | `prepare_bootstrap.py` |
| `pack-objc-trampolines IMAGE OUTPUT [--pools 8]` | `pack_objc_trampolines.py` |
| `pack-objc-trampolines IMAGE --verify-elf ELF` | Trampoline ELF byte/permission verification |
| `pack-cache CACHE OUTPUT --pages CONFIG [--clang CLANG] [--full]` | `pack_cache.py` |
| `pack-cache-data CACHE OUTPUT` | `pack_cache_data.py` |
| `audit-libsystem-shim CACHE PACKAGE_JSON OUTPUT` | `audit_libsystem_shim.py` |
| `build` / `sign` | Signed HSP and HAP build via Hvigor |
| `run-device [--device ID] [--output DIRECTORY]` | `run_device.py`, including cache HSP reuse |
| `collect-device [--device ID] [--output DIRECTORY]` | `collect_device.py` |
| `repeat-run-acceptance [--runs 3]` | `repeat_run_acceptance.py` |
| `analyze-device-fault REPORT` | `analyze_device_fault.py` |
| `analyze-workqueue-report REPORT` | `analyze_workqueue_report.py` |
| `stage-sysroot SOURCE [--output OUTPUT]` | `stage_sysroot.py` |
| `stage-system-resources SOURCE PATH... [--output OUTPUT]` | `stage_system_resources.py` |
| `fetch-zip-member URL MEMBER OUTPUT [--workers 16]` | Both ZIP range download tools |
| `extract-sysroot ARCHIVE OUTPUT --ipsw IPSW --pem-db DB` | `extract_sysroot.py` |
| `extract-bootstrap ARCHIVE OUTPUT --ipsw IPSW --cache CACHE` | `extract_bootstrap.py` |
| `cache-info CACHE` | Direct use of the runtime cache parser |
| `dump-backboard-headers CACHE OUTPUT --ipsw IPSW` | Dump actual BackBoard interfaces with cache provenance |
| `cache-read CACHE VM_ADDRESS SIZE OUTPUT` | Bounded reads for cache disassembly |
| `cache-address CACHE ADDRESS [--runtime-base BASE]` | Resolve a preferred or runtime address to its image, section and nearest function start |
| `cache-objc-class CACHE CLASSREF_VM_ADDRESS` | Follow cache rebases to identify an Objective-C class reference |
| `render-probe` | `render_probe.py` |

`fetch-zip-member-aria2` is an alias using the same Rust parallel range downloader;
`--connections` aliases `--workers`. The downloader uses curl for HTTP transport,
validates Content-Range and ETag, checkpoints completed blocks after syncing data,
and verifies the expanded size and CRC32 before publishing a member. It handles
stored and deflated ZIP64 members. Extraction requires a completed verified download.

Device runs support `--skip-build`, `--skip-install`, `--no-launch`, `--clean`,
`--no-clean`, `--force-cache-hsp`, `--repack-cache`, `--no-repack-cache`,
`--repack-cache-data`, `--no-stage-cache-data`, `--bundle`, `--ability`, and
`--timeout`. `--clean` is explicit; normal runs use incremental builds.
An advisory workspace lock serializes Rust device runs. Incomplete runs preserve
logs and process observations; screenshot capture is skipped without confirmed
guest frame evidence.
`--no-compress-transfer` disables HDC compression for transport diagnostics.
Large files sent to `/data/local/tmp` use 64 MiB streams, device-side assembly
and a full SHA-256 check before publishing the completed transfer.

Legacy Python tool and test scripts have been removed. Production build, device
runs, renderer regression tests and native test drivers use the Rust CLI and
Cargo integration tests.

## Conversion-time ABI plan

`pack-macho` generates `abi-plan.json` alongside the assembly, linker script and
C++ header. App data offsets come from actual Mach-O segments and chained fixups.
Protocol, nominal-type, conformance and requirement imports are resolved through
bounded export tries and declared reexports. Local nominal descriptors must be
listed by `__swift5_types`, reside in immutable metadata, and match their saved
headers. No fixed data interval from a previous App authorizes a new pointer.

The converter records SwiftCore's original AUTDA/check sequences and binds them
to the selected cache UUID. The native bridge validates those instructions, the
exact slot and target, the metadata category's discriminator, and local headers
before signing a temporary register and retrying Apple's original AUTDA. App GOT
slots retain the representation produced by dyld. This remains a bounded ABI
bridge rather than a complete ARM64-to-ARM64e compiler.

For App code that loads a value-witness pointer and immediately forms its layout
address (`metadata[-1] + 64`), conversion audits the exact instruction pair and
replaces the ADD with a declared bridge trap in the signed ELF. The bridge
authenticates the pointer against its metadata slot before adding the offset.
The loader compares the full mapped code against an expected shadow image;
the source IPA and runtime executable pages are never rewritten.

The metadata relationships follow Swift's
[ABI metadata definitions](https://github.com/swiftlang/swift/blob/main/include/swift/ABI/Metadata.h)
and [relative-pointer layout](https://github.com/swiftlang/swift/blob/main/include/swift/Basic/RelativePointer.h).

## Verification on 2026-10-28

- Rebuilt cache: 287 ranges, 655,589,376 selected bytes and 3,509 patch records.
  Every range's offset, size, permission and packed SHA-256 matches the existing
  package. The linked ELF passes load-permission, span, header-table and byte checks.
  Its full SHA-256 is
  `71703b07272cd29691a4cde11c149eab8a50b703995d9a2fd26686debba2be82`.
- Rebuilt data pack: 2,329,690,112 bytes, 3,428 mappings, SHA-256
  `25f72fcd350990fed1d224aba58c50503a4175fb9a78cc120277ef9892537149`;
  byte identity matches the existing package's SHA-256.
- Rust tests cover slot bounds beyond the old App layout, invalid metadata binds,
  export trie errors, RX mapping boundaries, report chunks, and a real local
  HTTP-range/deflate/CRC download round trip.
- The new Gallery IPA has entered its App code and UIKit's idle receive loop on
  device. The `challenge-demo-rust-live-context` run recorded 710,887 traps, two
  converted layout-address bridges, and a diagnostic timeout with signal zero.
  It produced zero guest frames; scene connection and real rendering still
  require further runtime work.

Local evidence is in `artifacts/rust-cache-validation/`,
`artifacts/rust-data-validation/`, and `artifacts/challenge-demo-rust-*/`.

## Real rendering and input work, 2026-10-28

Use `harmonios run-device --ability HarmoniosSpecifiedAbility --output DIR` for
the full-screen guest surface. AppRunner guards against duplicate launches on
surface reconstruction. Both runtime windows request foreground keep-screen-on;
the CLI validates ability launch success and bounds each HDC command.

`CALayer.renderInContext:` output now has `guest-layer-snapshot` provenance,
separate from an Apple transaction. Frame records count visible non-black and
non-transparent pixels, excluding row padding. The former one-frame black result
is not a Gallery rendering success: `artifacts/gallery-render-fullscreen/` has
zero visible pixels and no root view controller.

The IPC path now delivers a combined send/receive reply during that same trap,
instead of leaving it queued for a later wait on the reused thread port. The
captured notification-center bootstrap request verifies exactly one copyout and
no residual reply. Bootstrap replies use a proper complex Mach body, received
send-right descriptor, requested audit trailer, bootstrap sender identity and
the recipient PID/exec-count fields checked by the original libxpc. Recipient
identity matches TASK_AUDIT_TOKEN. Ordinary local replies retain their own sender
identity. Scalar untimed receives release the guest execution gate while waiting
for a reply, and shutdown interrupts the wait with balanced gate hooks.

Scene delivery excludes successful RPC receives and admits the observed empty
message/auxiliary vector receive at the CoreFoundation loop. A scene fault ends
the guest attempt and preserves the actual signal, stage, registers and bounded
stack evidence; it no longer continues to submit an empty window.

`artifacts/gallery-render-blocking-reply/device-compat-report.json` has passed the
previous libdispatch reply-port/receive-timeout failures and reached a new
BackBoardServices assertion at cache offset `0xa1030d8`, stage 24. Disassembly
identifies `BKSHIDEventDeliveryManager.m:170`: its
`clientConnectionForServiceWithName:` lookup for `BKHIDEventDeliveryManager`
returns nil. The next implementation step is a real local HID delivery connection
and scene context. Real Gallery pixels and touch responses remain unverified.

Checks are recorded in `artifacts/gallery-ipc-runtime-tests.log`,
`artifacts/gallery-ipc-runtime-clippy.log` and `artifacts/rust-toolchain-tests.log`.
Native tests cover frame transparency/padding and RPC-versus-idle receive routing.

For device logs, pass the cache base from the same process to `cache-address` as `--runtime-base`. Function starts are boundaries, not symbol names; an address outside any image has no image field. `cache-objc-class` accepts a preferred cache address of a class-reference slot and reads version-5 slide chains; it is intended for cache class references with read-only class metadata.

Automatic diagnostic screenshots require an executed guest and a valid guest
frame. Incomplete runs preserve logs/process state without taking a startup
screenshot. `--no-screenshot` disables automatic capture for `run-device`,
`collect-device`, and app-oriented install/run/debug workflows; component
probes use it because they apply their own stricter presentation/display gate.
Explicit `debug BUNDLE screenshot` remains a manual screen-capture command.

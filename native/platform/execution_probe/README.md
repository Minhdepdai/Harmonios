# Execution probe internals

`../execution_probe.h` is the public interface. `../execution_probe.cpp`
prepares the cached dyld launch and exposes the standalone probe entry points.
The files in this directory are independent translation units registered in
`harmonios/src/main/cpp/CMakeLists.txt`.

| File | Responsibility |
| --- | --- |
| `execute.cpp` | Signal guard installation, execution setup and teardown |
| `state.cpp`, `internal.h` | Shared probe state, diagnostic records and internal contracts |
| `darwin_dispatch.cpp` | Trap decoding, syscall dispatch and scheduling decisions |
| `syscall.cpp` | Direct syscall and BSD/Mach ABI entry points |
| `signal.cpp` | Fault capture and Objective-C/Swift pointer adaptations |
| `audit.cpp` | Bounded trap, XPC, kevent and console evidence |
| `result.cpp` | Frame milestones and diagnostic result serialization |
| `workers.cpp`, `workers.h` | Guest workqueue and dynamic thread lifecycles |
| `input.cpp` | Safe-area updates, bounded touch queue and cancellation |
| `render_server.cpp`, `render_server.h` | CoreAnimation server bootstrap and gate addresses |
| `scene.cpp` | Application, scene-session and window discovery/connection |
| `scene_runtime.cpp` | Objective-C symbol lookup, workspace blocks, HID and exception hooks |
| `scene_render.cpp` | Window geometry, view/layer inspection and rendering snapshots |
| `scene_guard.cpp` | Guarded scene/renderer entry points and last renderer report |
| `scene.h` | Shared PAC-aware Objective-C calls and scene phase declarations |

## Invariants

- `Execute` serializes probe sessions with `probeMutex`. On ARM64, root and
  worker traps share `guestGate`; wait hooks release and reacquire that gate.
- Thread-local fault, trap and scene evidence must remain thread-local. The
  shared application-entry witnesses remain atomic and process-wide.
- Signal handling uses the original fixed-size diagnostic storage and jump
  guards. Keep allocation and report formatting outside the signal path.
- Original App execution, scene creation and valid frame generation are
  separate observations. A partial or faulted snapshot must not establish a
  valid-frame claim.
- Preserve the `__aarch64__` and `HM_HAS_AOT_TARGET` boundaries. Generated AOT
  metadata is included only by the translation units that consume it.

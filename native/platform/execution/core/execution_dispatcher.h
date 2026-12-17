#pragma once

#include "code_registry.h"
#include "cpu_context.h"
#include <csignal>
#include <cstdint>

extern "C" {
// Userspace trampoline targeted by SIGSEGV/SIGBUS signal pivot (signal_pivot.S).
void hm_exec_enter_from_signal(void);

// C++ entry called by hm_exec_enter_from_signal on the dedicated Interpreter Stack.
[[noreturn]] void hm_exec_dispatch_entry(hm::exec::InterpFrame *frame);

// Full architectural context restore back to native code (context_switch.S).
[[noreturn]] void hm_exec_resume_context(const hm::exec::CpuContext *ctx,
                                         uint32_t transferKind);

// Direct Native Call Bridge for AbiFunctionCall (native_call.S).
void hm_exec_call_native(hm::exec::CpuContext *ctx, uint64_t target);
}

namespace hm::exec {

// Pluggable execution engine callback invoked on the dedicated Interpreter Stack
// after a signal pivot. Implementations execute guest instructions until control
// must transfer back to native code, then populate `frame.ctx` (including target
// `frame.ctx.pc`) and `frame.resumeKind` before returning.
using ExecutionHandler = void (*)(InterpFrame &frame);

void SetExecutionHandler(ExecutionHandler handler) noexcept;
ExecutionHandler GetExecutionHandler() noexcept;

// Minimal, async-signal-safe SIGSEGV/SIGBUS handler hook.
//
// Validates:
//   1. Access-error instruction-fetch fault (SEGV_ACCERR / BUS_ADRERR)
//   2. si_addr == pc
//   3. pc matches `registry.LookupLockFree(pc)`
//   4. Pre-allocated per-thread Interpreter Stack is ready and nesting < kMaxNestingDepth
//
// If all hold, extracts essential GPR + FPSIMD state into the pre-allocated TLS
// InterpFrame, redirects ucontext to `hm_exec_enter_from_signal` on the
// dedicated Interpreter Stack, and returns true so the caller can return
// immediately from the signal handler.
bool TryPivotFromSignal(int sig, const siginfo_t *info, void *ucontextVoid,
                        const InterpretedCodeRegistry &registry,
                        void *sessionContext = nullptr) noexcept;

// High-frequency native ABI call bridge wrapper (executes `target` on Guest SP).
void CallNativeDirect(CpuContext &ctx, uint64_t target) noexcept;

} // namespace hm::exec

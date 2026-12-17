#include "execution_dispatcher.h"
#include <atomic>
#include <cstring>
#include <sys/mman.h>
#if defined(__APPLE__)
#include <sys/ucontext.h>
#else
#include <ucontext.h>
#endif

#if defined(__linux__) && defined(__aarch64__) && !defined(__MUSL__)
#include <asm/sigcontext.h>
#endif
#if defined(__linux__) && defined(__aarch64__) && !defined(FPSIMD_MAGIC)
#define FPSIMD_MAGIC 0x46508001U
#endif

namespace hm::exec {

namespace {
std::atomic<ExecutionHandler> gExecutionHandler {nullptr};

thread_local ThreadExecState gThreadExecState;

#if defined(__aarch64__) || defined(_M_ARM64)

bool IsInstructionFetchAccessFault(int sig, const siginfo_t *info) noexcept
{
    if (!info) return false;
#if defined(__APPLE__)
    // On Darwin arm64, executing a PROT_READ (non-exec) page delivers SIGBUS
    // (with si_code == BUS_ADRALN/BUS_ADRERR/0 depending on XNU build) or SIGSEGV.
    return sig == SIGBUS || sig == SIGSEGV;
#else
    return sig == SIGSEGV && info->si_code == SEGV_ACCERR;
#endif
}

uintptr_t ExtractPcFromUcontext(const ucontext_t *uc) noexcept
{
#if defined(__APPLE__)
    return static_cast<uintptr_t>(uc->uc_mcontext->__ss.__pc);
#elif defined(__linux__)
    return static_cast<uintptr_t>(uc->uc_mcontext.pc);
#else
    (void)uc;
    return 0;
#endif
}

void ExtractCpuContextFromUcontext(const ucontext_t *uc, CpuContext &out) noexcept
{
#if defined(__APPLE__)
    const auto &ss = uc->uc_mcontext->__ss;
    for (int i = 0; i < 29; ++i) {
        out.x[i] = ss.__x[i];
    }
    out.x[29] = ss.__fp;
    out.x[30] = ss.__lr;
    out.sp = ss.__sp;
    out.pc = ss.__pc;
    out.pstate = static_cast<uint64_t>(ss.__cpsr);

    const auto &ns = uc->uc_mcontext->__ns;
    out.fpsr = ns.__fpsr;
    out.fpcr = ns.__fpcr;
    for (int i = 0; i < 32; ++i) {
        std::memcpy(&out.v[i], &ns.__v[i], sizeof(Vec128));
    }
#elif defined(__linux__)
    const auto &mc = uc->uc_mcontext;
    for (int i = 0; i < 31; ++i) {
        out.x[i] = mc.regs[i];
    }
    out.sp = mc.sp;
    out.pc = mc.pc;
    out.pstate = mc.pstate;
    out.fpcr = 0;
    out.fpsr = 0;
    std::memset(out.v, 0, sizeof(out.v));

    // Walk the AArch64 __reserved record list to extract only FPSIMD_MAGIC
    // instead of copying the entire 4096-byte extended signal context.
    const uint8_t *cursor = reinterpret_cast<const uint8_t *>(mc.__reserved);
    const uint8_t *end = cursor + sizeof(mc.__reserved);
    while (cursor + sizeof(_aarch64_ctx) <= end) {
        _aarch64_ctx hdr {};
        std::memcpy(&hdr, cursor, sizeof(hdr));
        if (hdr.magic == 0 || hdr.size < sizeof(_aarch64_ctx) || cursor + hdr.size > end) {
            break;
        }
        if (hdr.magic == FPSIMD_MAGIC && hdr.size >= sizeof(fpsimd_context)) {
            fpsimd_context fp {};
            std::memcpy(&fp, cursor, sizeof(fp));
            out.fpsr = fp.fpsr;
            out.fpcr = fp.fpcr;
            static_assert(sizeof(fp.vregs) == sizeof(out.v), "vregs size mismatch");
            std::memcpy(out.v, fp.vregs, sizeof(out.v));
            break;
        }
        cursor += hdr.size;
    }
#else
    (void)uc;
    out = CpuContext {};
#endif
}

void ApplyPivotToUcontext(ucontext_t *uc, uintptr_t entryPc,
                          uintptr_t interpStackTop, uintptr_t framePtr) noexcept
{
#if defined(__APPLE__)
    auto &ss = uc->uc_mcontext->__ss;
    ss.__x[0] = static_cast<uint64_t>(framePtr);
    ss.__sp = static_cast<uint64_t>(interpStackTop);
    ss.__pc = static_cast<uint64_t>(entryPc);
#elif defined(__linux__)
    auto &mc = uc->uc_mcontext;
    mc.regs[0] = static_cast<uint64_t>(framePtr);
    mc.sp = static_cast<uint64_t>(interpStackTop);
    mc.pc = static_cast<uint64_t>(entryPc);
#else
    (void)uc; (void)entryPc; (void)interpStackTop; (void)framePtr;
#endif
}

#endif // __aarch64__

} // namespace

ThreadExecState::~ThreadExecState()
{
    if (interpStackStorage && interpStackBytes) {
        munmap(interpStackStorage, interpStackBytes);
        interpStackStorage = nullptr;
        interpStackBytes = 0;
    }
}

bool ThreadExecState::EnsureStackAllocated() noexcept
{
    if (interpStackStorage != nullptr) {
        return true;
    }
    void *mem = mmap(nullptr, kInterpTotalStackBytes, PROT_READ | PROT_WRITE,
                     MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    if (mem == MAP_FAILED) {
        return false;
    }
    interpStackStorage = static_cast<uint8_t *>(mem);
    interpStackBytes = kInterpTotalStackBytes;
    return true;
}

uintptr_t ThreadExecState::StackBaseForDepth(uint32_t depth) const noexcept
{
    if (!interpStackStorage || depth >= kMaxNestingDepth) return 0;
    return reinterpret_cast<uintptr_t>(interpStackStorage) +
           static_cast<uintptr_t>(depth) * kInterpFrameStackBytes;
}

uintptr_t ThreadExecState::StackTopForDepth(uint32_t depth) const noexcept
{
    const uintptr_t base = StackBaseForDepth(depth);
    if (!base) return 0;
    return (base + kInterpFrameStackBytes - 16U) & ~uintptr_t(15U);
}

ThreadExecState &CurrentThreadExecState() noexcept
{
    return gThreadExecState;
}

bool PrepareCurrentThreadExecState() noexcept
{
    return gThreadExecState.EnsureStackAllocated();
}

void SetExecutionHandler(ExecutionHandler handler) noexcept
{
    gExecutionHandler.store(handler, std::memory_order_release);
}

ExecutionHandler GetExecutionHandler() noexcept
{
    return gExecutionHandler.load(std::memory_order_acquire);
}

bool TryPivotFromSignal(int sig, const siginfo_t *info, void *ucontextVoid,
                        const InterpretedCodeRegistry &registry,
                        void *sessionContext) noexcept
{
#if defined(__aarch64__) || defined(_M_ARM64)
    if (!ucontextVoid || !IsInstructionFetchAccessFault(sig, info)) {
        return false;
    }
    auto *uc = static_cast<ucontext_t *>(ucontextVoid);
    const uintptr_t pc = ExtractPcFromUcontext(uc);
    const uintptr_t faultAddr = reinterpret_cast<uintptr_t>(info->si_addr);
    if (pc == 0 || (pc & 3U) != 0 || faultAddr != pc) {
        return false;
    }
    if (!registry.ContainsLockFree(pc)) {
        return false;
    }
    ThreadExecState &tls = gThreadExecState;
    if (!tls.interpStackStorage) {
        return false;
    }
    const uint32_t depth = tls.nestingDepth.load(std::memory_order_relaxed);
    if (depth >= kMaxNestingDepth) {
        return false;
    }

    InterpFrame &frame = tls.frames[depth];
    ExtractCpuContextFromUcontext(uc, frame.ctx);
    frame.depth = depth;
    frame.active = 1;
    frame.entryPc = pc;
    frame.interpStackBase = tls.StackBaseForDepth(depth);
    frame.interpStackTop = tls.StackTopForDepth(depth);
    frame.resumeKind = TransferKind::FunctionReturn;
    frame.inGuestMemAccess = 0;
    frame.guestMemFaultPc = 0;
    frame.sessionContext = sessionContext;

    tls.nestingDepth.store(depth + 1, std::memory_order_release);
    tls.pivotEntries.fetch_add(1, std::memory_order_relaxed);

    ApplyPivotToUcontext(
        uc,
        reinterpret_cast<uintptr_t>(&hm_exec_enter_from_signal),
        frame.interpStackTop,
        reinterpret_cast<uintptr_t>(&frame));
    return true;
#else
    (void)sig; (void)info; (void)ucontextVoid; (void)registry; (void)sessionContext;
    return false;
#endif
}

void CallNativeDirect(CpuContext &ctx, uint64_t target) noexcept
{
#if defined(__aarch64__) || defined(_M_ARM64)
    gThreadExecState.directNativeCalls.fetch_add(1, std::memory_order_relaxed);
    hm_exec_call_native(&ctx, target);
#else
    (void)ctx; (void)target;
#endif
}

} // namespace hm::exec

extern "C" [[noreturn]] void hm_exec_dispatch_entry(hm::exec::InterpFrame *frame)
{
    using namespace hm::exec;
    ThreadExecState &tls = CurrentThreadExecState();
    const auto handler = GetExecutionHandler();
    if (handler && frame) {
        handler(*frame);
    } else if (frame) {
        // Default fallback if no interpreter handler is installed: return to LR.
        frame->ctx.pc = frame->ctx.x[30];
        frame->resumeKind = TransferKind::FunctionReturn;
    }

    // Snapshot final CpuContext onto the current Interpreter Stack BEFORE
    // releasing the TLS InterpFrame slot so a subsequent fault-return on the
    // same thread can safely reuse this depth slot without clobbering exitCtx.
    CpuContext exitCtx {};
    TransferKind kind = TransferKind::FunctionReturn;
    if (frame) {
        exitCtx = frame->ctx;
        kind = frame->resumeKind;
        frame->active = 0;
        const uint32_t curDepth = tls.nestingDepth.load(std::memory_order_relaxed);
        if (curDepth > 0) {
            tls.nestingDepth.store(curDepth - 1, std::memory_order_release);
        }
    }
    tls.nativeTransfers.fetch_add(1, std::memory_order_relaxed);
    hm_exec_resume_context(&exitCtx, static_cast<uint32_t>(kind));
}

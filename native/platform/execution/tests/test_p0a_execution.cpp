#include "../core/code_registry.h"
#include "../core/cpu_context.h"
#include "../core/execution_dispatcher.h"
#include "../core/guest_semantics.h"

#include <cassert>
#include <csignal>
#include <cstdint>
#include <cstdio>
#include <cstring>
#include <sys/mman.h>
#include <unistd.h>

using namespace hm::exec;

namespace {

InterpretedCodeRegistry gRegistry;
uint8_t *gFakeCodePage = nullptr;
size_t gPageSize = 0;

// Offsets inside the PROT_READ (non-executable!) page representing distinct
// "interpreted functions" and resume PCs.
constexpr uintptr_t kPcBasicEntry        = 0x0100;
constexpr uintptr_t kPcFaultCallEntry    = 0x0200;
constexpr uintptr_t kPcFaultCallAfterBl  = 0x0204;
constexpr uintptr_t kPcNestLevel0        = 0x0300;
constexpr uintptr_t kPcNestLevel1        = 0x0340;
constexpr uintptr_t kPcNestLevel2        = 0x0380;
constexpr uintptr_t kPcArbBranchEntry    = 0x0400;

void TestSignalHandler(int sig, siginfo_t *info, void *ucontext)
{
    if (TryPivotFromSignal(sig, info, ucontext, gRegistry, nullptr)) {
        return;
    }
    std::fprintf(stderr, "FATAL: unexpected unhandled signal %d at si_addr=%p\n",
                 sig, info ? info->si_addr : nullptr);
    std::_Exit(128 + sig);
}

void InstallTestSignalHandlers()
{
    struct sigaction sa {};
    sa.sa_sigaction = TestSignalHandler;
    sigemptyset(&sa.sa_mask);
    sa.sa_flags = SA_SIGINFO | SA_NODEFER;
    assert(sigaction(SIGSEGV, &sa, nullptr) == 0);
    assert(sigaction(SIGBUS, &sa, nullptr) == 0);
}

// Native helper targets called by the interpreter during tests.
extern "C" __attribute__((noinline))
uint64_t NativeAdd(uint64_t a, uint64_t b)
{
    return a + b;
}

struct BigResult {
    uint64_t a;
    uint64_t b;
    uint64_t c;
    uint64_t d;
};

extern "C" __attribute__((noinline))
BigResult NativeBigAbiTarget(uint64_t a0, uint64_t a1, uint64_t a2, uint64_t a3,
                             uint64_t a4, uint64_t a5, uint64_t a6, uint64_t a7,
                             uint64_t stackArg8, uint64_t stackArg9,
                             double d0, double d1)
{
    BigResult r {};
    r.a = a0 + a1 + a2 + a3;
    r.b = a4 + a5 + a6 + a7;
    r.c = stackArg8 * 10 + stackArg9;
    r.d = static_cast<uint64_t>(d0 * 100.0 + d1);
    return r;
}

// Reentrant native functions that deliberately allocate and scribble 4 KiB on
// the Guest Stack to prove the Interpreter Stack is 100% isolated.
using FnU64 = uint64_t (*)(uint64_t);

extern "C" __attribute__((noinline))
uint64_t NativeLevelE(uint64_t x)
{
    volatile uint8_t scribble[4096];
    for (size_t i = 0; i < sizeof(scribble); ++i) {
        scribble[i] = 0x55;
    }
    auto interpLevel2 = reinterpret_cast<FnU64>(gFakeCodePage + kPcNestLevel2);
    const uint64_t r = interpLevel2(x + 1000);
    // Verify our own Guest Stack frame remained intact across Interp F.
    for (size_t i = 0; i < sizeof(scribble); i += 64) {
        assert(scribble[i] == 0x55);
    }
    return r + 5;
}

extern "C" __attribute__((noinline))
uint64_t NativeLevelC(uint64_t x)
{
    volatile uint8_t scribble[4096];
    for (size_t i = 0; i < sizeof(scribble); ++i) {
        scribble[i] = 0xAA;
    }
    auto interpLevel1 = reinterpret_cast<FnU64>(gFakeCodePage + kPcNestLevel1);
    const uint64_t r = interpLevel1(x + 100);
    // Verify our own Guest Stack frame remained intact across Interp D -> Native E -> Interp F.
    for (size_t i = 0; i < sizeof(scribble); i += 64) {
        assert(scribble[i] == 0xAA);
    }
    return r + 3;
}

// ArbitraryBranch target that reads x16, x17, and NZCV directly via inline ASM.
struct ArbBranchObserved {
    uint64_t x16;
    uint64_t x17;
    uint64_t nzcv;
    uint64_t x0;
};
ArbBranchObserved gArbObserved {};

extern "C" __attribute__((naked, noinline))
void NativeArbBranchTarget(void)
{
    asm volatile(
        // Save x16, x17, x0, nzcv into gArbObserved via x1 (caller passes &gArbObserved in x1).
        "mrs x2, nzcv\n"
        "str x16, [x1, #0]\n"
        "str x17, [x1, #8]\n"
        "str x2,  [x1, #16]\n"
        "str x0,  [x1, #24]\n"
        "ret\n"
    );
}

// Saved return LR across the Fault-Return test (stored per-test on Interpreter side).
uint64_t gSavedFaultCallOrigLr = 0;

void P0aTestExecutionHandler(InterpFrame &frame)
{
    // Verify we are running on the dedicated Interpreter Stack, NOT on Guest SP.
    uintptr_t localVarAddr = reinterpret_cast<uintptr_t>(&localVarAddr);
    assert(localVarAddr >= frame.interpStackBase && localVarAddr <= frame.interpStackTop);
    assert(frame.ctx.sp < frame.interpStackBase || frame.ctx.sp > frame.interpStackTop);

    const uintptr_t rel = frame.entryPc - reinterpret_cast<uintptr_t>(gFakeCodePage);
    if (rel == kPcBasicEntry) {
        // Basic Pivot + Full Context Roundtrip test.
        assert(frame.ctx.x[0] == 0x1111222233334444ULL);
        assert(frame.ctx.x[1] == 0x5555666677778888ULL);
        double d0 = 0.0;
        std::memcpy(&d0, &frame.ctx.v[0].lo, sizeof(double));
        assert(d0 == 3.25);

        // Return x0 = x0 ^ x1, and v0.lo = 7.5.
        frame.ctx.x[0] = frame.ctx.x[0] ^ frame.ctx.x[1];
        double outD0 = 7.5;
        std::memcpy(&frame.ctx.v[0].lo, &outD0, sizeof(double));
        frame.ctx.pc = frame.ctx.x[30];
        frame.resumeKind = TransferKind::FunctionReturn;
        return;
    }

    if (rel == kPcFaultCallEntry) {
        // Mode A: Context Resume + Fault Return!
        // Save original native LR, set guest LR = kPcFaultCallAfterBl (PROT_READ!),
        // and resume into NativeAdd(x0, x1).
        gSavedFaultCallOrigLr = frame.ctx.x[30];
        frame.ctx.x[30] = reinterpret_cast<uintptr_t>(gFakeCodePage + kPcFaultCallAfterBl);
        frame.ctx.pc = reinterpret_cast<uintptr_t>(&NativeAdd);
        frame.resumeKind = TransferKind::AbiFunctionCall;
        return;
    }

    if (rel == kPcFaultCallAfterBl) {
        // NativeAdd returned via RET to kPcFaultCallAfterBl -> triggered 2nd fault!
        assert(frame.ctx.x[0] == 123);
        frame.ctx.x[0] = frame.ctx.x[0] + 1; // 124
        frame.ctx.pc = gSavedFaultCallOrigLr;
        frame.resumeKind = TransferKind::FunctionReturn;
        return;
    }

    if (rel == kPcNestLevel0) {
        assert(frame.depth == 0);
        // Keep local data on the Interpreter Stack across nested calls.
        volatile uint64_t guard0 = 0xDEADBEEF00000000ULL + frame.ctx.x[0];
        // Call NativeLevelC directly on Guest SP via Direct Native Call Bridge.
        CallNativeDirect(frame.ctx, reinterpret_cast<uintptr_t>(&NativeLevelC));
        assert(guard0 == 0xDEADBEEF00000000ULL + 10);
        frame.ctx.x[0] += 1;
        frame.ctx.pc = frame.ctx.x[30];
        frame.resumeKind = TransferKind::FunctionReturn;
        return;
    }

    if (rel == kPcNestLevel1) {
        assert(frame.depth == 1);
        volatile uint64_t guard1 = 0xCAFEBABE00000000ULL + frame.ctx.x[0];
        CallNativeDirect(frame.ctx, reinterpret_cast<uintptr_t>(&NativeLevelE));
        assert(guard1 == 0xCAFEBABE00000000ULL + 110);
        frame.ctx.x[0] += 2;
        frame.ctx.pc = frame.ctx.x[30];
        frame.resumeKind = TransferKind::FunctionReturn;
        return;
    }

    if (rel == kPcNestLevel2) {
        assert(frame.depth == 2);
        // Deepest interpreted level: x0 == 1110 -> return 1110 * 2 = 2220.
        assert(frame.ctx.x[0] == 1110);
        frame.ctx.x[0] = frame.ctx.x[0] * 2;
        frame.ctx.pc = frame.ctx.x[30];
        frame.resumeKind = TransferKind::FunctionReturn;
        return;
    }

    if (rel == kPcArbBranchEntry) {
        // Test ArbitraryBranch zero-clobber path (x17 == target_pc) + NZCV preservation.
        const uintptr_t target = reinterpret_cast<uintptr_t>(&NativeArbBranchTarget);
        frame.ctx.x[0] = 0xABCD1234ULL;
        frame.ctx.x[1] = reinterpret_cast<uintptr_t>(&gArbObserved);
        frame.ctx.x[16] = 0x1616161616161616ULL;
        frame.ctx.x[17] = target;
        frame.ctx.pstate = (0xAULL << 28); // N=1, Z=0, C=1, V=0
        frame.ctx.pc = target;
        frame.resumeKind = TransferKind::ArbitraryBranch;
        return;
    }

    std::fprintf(stderr, "FATAL: unexpected interpreted PC rel=0x%lx\n",
                 static_cast<unsigned long>(rel));
    std::_Exit(99);
}

void TestCodeRegistry()
{
    InterpretedCodeRegistry reg;
    assert(reg.Count() == 0);
    assert(!reg.ContainsLockFree(0x10000));

    // Register out of order; binary search must still work.
    assert(reg.Register(0x20000, 0x24000, 10, 0));
    assert(reg.Register(0x10000, 0x14000, 11, 0x1000));
    assert(reg.Register(0x30000, 0x38000, 12, 0));
    assert(reg.Count() == 3);

    // Reject overlapping and unaligned regions.
    assert(!reg.Register(0x12000, 0x16000));
    assert(!reg.Register(0x40002, 0x44000));
    assert(!reg.Register(0x50000, 0x50000));

    InterpretedCodeRegion hit {};
    assert(reg.LookupLockFree(0x10000, &hit) && hit.sourceFd == 11 && hit.fileOffset == 0x1000);
    assert(reg.LookupLockFree(0x13ffc, &hit) && hit.start == 0x10000);
    assert(!reg.LookupLockFree(0x14000)); // exclusive end
    assert(reg.LookupLockFree(0x20000));
    assert(reg.LookupLockFree(0x37ffc));

    const uint64_t epBefore = reg.CurrentEpoch();
    assert(reg.Unregister(0x20000, 0x24000));
    assert(reg.CurrentEpoch() > epBefore);
    assert(!reg.LookupLockFree(0x20000));
    assert(reg.Count() == 2);

    reg.Clear();
    assert(reg.Count() == 0);
    std::printf("[PASS] TestCodeRegistry\n");
}

void TestGuestSemantics()
{
    // EL0 user pointers have bit 55 == 0; PAC bits live in [63:56] and [54:48].
    assert(GuestExecutionSemantics::StripInstructionPac(0x8001000180001234ULL) == 0x0000000180001234ULL);
    assert(GuestExecutionSemantics::StripDataPac(0x7f7f000123456789ULL) == 0x0000000123456789ULL);
    // Non-EL0 (bit 55 == 1) pointers are preserved unchanged.
    assert(GuestExecutionSemantics::StripDataPac(0xffff800012345678ULL) == 0xffff800012345678ULL);

    CpuContext ctx {};
    ctx.x[18] = 0x000000016f004000ULL;
    assert(GuestExecutionSemantics::ReadGuestTpidrroEl0(ctx) == 0x000000016f004000ULL);

    GuestExecutionSemantics::SetSyscallHook([](CpuContext &c, void *) -> bool {
        c.x[0] = c.x[16] + 1;
        return true;
    });
    ctx.x[16] = 20; // getpid
    assert(GuestExecutionSemantics::DispatchDarwinSyscall(ctx, nullptr));
    assert(ctx.x[0] == 21);
    GuestExecutionSemantics::SetSyscallHook(nullptr);
    std::printf("[PASS] TestGuestSemantics\n");
}

void TestBasicSignalPivot()
{
    using BasicFn = uint64_t (*)(uint64_t, uint64_t, double);
    auto fn = reinterpret_cast<BasicFn>(gFakeCodePage + kPcBasicEntry);
    const uint64_t r = fn(0x1111222233334444ULL, 0x5555666677778888ULL, 3.25);
    assert(r == (0x1111222233334444ULL ^ 0x5555666677778888ULL));
    assert(CurrentThreadExecState().nestingDepth.load() == 0);
    std::printf("[PASS] TestBasicSignalPivot (real hardware PROT_READ fetch fault)\n");
}

void TestContextResumeAndFaultReturn()
{
    using AddFn = uint64_t (*)(uint64_t, uint64_t);
    auto fn = reinterpret_cast<AddFn>(gFakeCodePage + kPcFaultCallEntry);
    const uint64_t beforePivots = CurrentThreadExecState().pivotEntries.load();
    const uint64_t r = fn(100, 23);
    assert(r == 124);
    // Must have pivoted TWICE: once on entry, once on RET fault-return!
    assert(CurrentThreadExecState().pivotEntries.load() - beforePivots == 2);
    assert(CurrentThreadExecState().nestingDepth.load() == 0);
    std::printf("[PASS] TestContextResumeAndFaultReturn (authentic guest LR + fault return)\n");
}

void TestDirectNativeCallBridgeAbi()
{
    // Allocate an independent Guest Stack buffer to prove CallNativeDirect uses
    // ctx.sp authentically for stack arguments and x8 indirect struct return.
    alignas(16) uint8_t guestStackBuf[8192] {};
    BigResult resultSlot {};

    // Place 9th and 10th integer arguments on the Guest Stack at [sp + 0] and [sp + 8].
    uint64_t guestSp = reinterpret_cast<uintptr_t>(guestStackBuf + sizeof(guestStackBuf) - 64);
    guestSp &= ~uint64_t(15);
    uint64_t arg8 = 77;
    uint64_t arg9 = 9;
    std::memcpy(reinterpret_cast<void *>(guestSp + 0), &arg8, 8);
    std::memcpy(reinterpret_cast<void *>(guestSp + 8), &arg9, 8);

    CpuContext ctx {};
    ctx.sp = guestSp;
    ctx.x[0] = 1; ctx.x[1] = 2; ctx.x[2] = 3; ctx.x[3] = 4;
    ctx.x[4] = 10; ctx.x[5] = 20; ctx.x[6] = 30; ctx.x[7] = 40;
    ctx.x[8] = reinterpret_cast<uintptr_t>(&resultSlot); // ARM64 indirect struct return
    ctx.x[28] = 0x2828282828282828ULL; // Must remain untouched in ctx!
    double d0 = 12.34, d1 = 56.0;
    std::memcpy(&ctx.v[0].lo, &d0, 8);
    std::memcpy(&ctx.v[1].lo, &d1, 8);

    CallNativeDirect(ctx, reinterpret_cast<uintptr_t>(&NativeBigAbiTarget));

    assert(resultSlot.a == 10);
    assert(resultSlot.b == 100);
    assert(resultSlot.c == 779);
    assert(resultSlot.d == 1290);
    assert(ctx.x[28] == 0x2828282828282828ULL);
    assert(ctx.sp == guestSp);
    std::printf("[PASS] TestDirectNativeCallBridgeAbi (stack args + FP + x8 struct return)\n");
}

void TestDeepReentrantNestingAndStackIsolation()
{
    auto entry = reinterpret_cast<FnU64>(gFakeCodePage + kPcNestLevel0);
    // Expected chain:
    //   Native A calls Interp B(10)
    //     -> Native C(10) scribbles 4 KiB 0xAA, calls Interp D(110)
    //       -> Native E(110) scribbles 4 KiB 0x55, calls Interp F(1110)
    //         -> returns 2220
    //       -> Native E returns 2220 + 5 = 2225
    //     -> Interp D returns 2225 + 2 = 2227
    //     -> Native C returns 2227 + 3 = 2230
    //   -> Interp B returns 2230 + 1 = 2231
    const uint64_t r = entry(10);
    assert(r == 2231);
    assert(CurrentThreadExecState().nestingDepth.load() == 0);
    std::printf("[PASS] TestDeepReentrantNestingAndStackIsolation (6-hop Native<->Interp nesting)\n");
}

void TestArbitraryBranchZeroClobber()
{
    std::memset(&gArbObserved, 0, sizeof(gArbObserved));
    using VoidFn = void (*)(void);
    auto fn = reinterpret_cast<VoidFn>(gFakeCodePage + kPcArbBranchEntry);
    fn();
    assert(gArbObserved.x16 == 0x1616161616161616ULL);
    assert(gArbObserved.x17 == reinterpret_cast<uintptr_t>(&NativeArbBranchTarget));
    assert(gArbObserved.nzcv == (0xAULL << 28));
    assert(gArbObserved.x0 == 0xABCD1234ULL);
    assert(CurrentThreadExecState().nestingDepth.load() == 0);
    std::printf("[PASS] TestArbitraryBranchZeroClobber (x16, x17, NZCV intact)\n");
}

} // namespace

int main()
{
    gPageSize = static_cast<size_t>(sysconf(_SC_PAGESIZE));
    void *mem = mmap(nullptr, gPageSize, PROT_READ | PROT_WRITE,
                     MAP_PRIVATE | MAP_ANONYMOUS, -1, 0);
    assert(mem != MAP_FAILED);
    // Fill with non-zero bytes and drop PROT_WRITE (keep strictly PROT_READ, NO PROT_EXEC!).
    std::memset(mem, 0x00, gPageSize);
    assert(mprotect(mem, gPageSize, PROT_READ) == 0);
    gFakeCodePage = static_cast<uint8_t *>(mem);

    assert(PrepareCurrentThreadExecState());
    assert(gRegistry.Register(
        reinterpret_cast<uintptr_t>(gFakeCodePage),
        reinterpret_cast<uintptr_t>(gFakeCodePage + gPageSize)));
    SetExecutionHandler(&P0aTestExecutionHandler);
    InstallTestSignalHandlers();

    TestCodeRegistry();
    TestGuestSemantics();
    TestBasicSignalPivot();
    TestContextResumeAndFaultReturn();
    TestDirectNativeCallBridgeAbi();
    TestDeepReentrantNestingAndStackIsolation();
    TestArbitraryBranchZeroClobber();

    const auto &tls = CurrentThreadExecState();
    std::printf("ALL P0-A EXECUTION ENGINE TESTS PASSED (pivots=%llu, transfers=%llu, directCalls=%llu)\n",
                static_cast<unsigned long long>(tls.pivotEntries.load()),
                static_cast<unsigned long long>(tls.nativeTransfers.load()),
                static_cast<unsigned long long>(tls.directNativeCalls.load()));

    gRegistry.Clear();
    munmap(gFakeCodePage, gPageSize);
    return 0;
}

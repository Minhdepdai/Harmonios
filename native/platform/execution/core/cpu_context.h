#pragma once

#include <array>
#include <atomic>
#include <cstddef>
#include <cstdint>

namespace hm::exec {

// Explicit control-flow transfer classification between Interpreter and Native.
// Ordinary ABI calls and returns may use AAPCS64 IP0/IP1 (x16/x17) as scratch,
// whereas arbitrary branches must preserve full machine state where possible.
enum class TransferKind : uint8_t {
    AbiFunctionCall = 0, // BL / BLR / BLRAA / BLRAB
    ArbitraryBranch = 1, // B / BR / BRAA / BRAB
    FunctionReturn = 2,  // RET / RETAA / RETAB
    ExceptionResume = 3, // Unwind / exception / signal resume
};

// 128-bit SIMD/FP register slot (v0..v31), 16-byte aligned for LDP/STP qN.
struct alignas(16) Vec128 {
    uint64_t lo = 0;
    uint64_t hi = 0;
};

// Architectural ARM64 EL0 machine state shared across signal pivot,
// interpreter execution, and native transfer bridges.
//
// Offsets are ABI-locked to bridge/*.S assembly routines; static_asserts below
// enforce exact layout at compile time.
struct alignas(16) CpuContext {
    uint64_t x[31] {};    // offset 0x000: x0..x30 (x29=FP, x30=LR)
    uint64_t sp = 0;      // offset 0x0f8: Guest SP (never mixed with interp stack)
    uint64_t pc = 0;      // offset 0x100: Current or target PC
    uint64_t pstate = 0;  // offset 0x108: NZCV + processor state bits
    uint32_t fpcr = 0;    // offset 0x110: Floating-point Control Register
    uint32_t fpsr = 0;    // offset 0x114: Floating-point Status Register
    uint64_t reserved = 0;// offset 0x118: Pad to 16-byte boundary before v[]
    Vec128 v[32] {};      // offset 0x120: v0..v31 (512 bytes, ends at 0x320)
};

static_assert(offsetof(CpuContext, x) == 0x000, "CpuContext::x offset mismatch");
static_assert(offsetof(CpuContext, sp) == 0x0f8, "CpuContext::sp offset mismatch");
static_assert(offsetof(CpuContext, pc) == 0x100, "CpuContext::pc offset mismatch");
static_assert(offsetof(CpuContext, pstate) == 0x108, "CpuContext::pstate offset mismatch");
static_assert(offsetof(CpuContext, fpcr) == 0x110, "CpuContext::fpcr offset mismatch");
static_assert(offsetof(CpuContext, fpsr) == 0x114, "CpuContext::fpsr offset mismatch");
static_assert(offsetof(CpuContext, v) == 0x120, "CpuContext::v offset mismatch");
static_assert(sizeof(CpuContext) == 0x320, "CpuContext size mismatch");

// Maximum supported Native <-> Interpreter reentrant nesting depth per thread.
inline constexpr size_t kMaxNestingDepth = 32;

// Per-nesting-level dedicated interpreter stack slice (64 KiB per frame,
// 2 MiB total contiguous reservation per thread when initialized).
// Guest SP is strictly never used to store interpreter frames or C++ locals.
inline constexpr size_t kInterpFrameStackBytes = 64ULL * 1024ULL;
inline constexpr size_t kInterpTotalStackBytes = kMaxNestingDepth * kInterpFrameStackBytes;

struct InterpFrame {
    CpuContext ctx {};
    uint32_t depth = 0;
    uint32_t active = 0;
    uint64_t entryPc = 0;
    uint64_t interpStackBase = 0;
    uint64_t interpStackTop = 0;
    TransferKind resumeKind = TransferKind::FunctionReturn;
    uint8_t inGuestMemAccess = 0;
    uint8_t pad[6] {};
    uint64_t guestMemFaultPc = 0;
    void *sessionContext = nullptr;
};

// Pre-allocated per-thread execution state.
// Signal handlers ONLY read/write pre-allocated slots here (zero malloc, zero
// locks, zero guest-stack touching).
struct ThreadExecState {
    uint8_t *interpStackStorage = nullptr;
    size_t interpStackBytes = 0;
    std::atomic<uint32_t> nestingDepth {0};
    std::atomic<uint64_t> pivotEntries {0};
    std::atomic<uint64_t> nativeTransfers {0};
    std::atomic<uint64_t> directNativeCalls {0};
    std::array<InterpFrame, kMaxNestingDepth> frames {};

    ThreadExecState() = default;
    ~ThreadExecState();
    ThreadExecState(const ThreadExecState &) = delete;
    ThreadExecState &operator=(const ThreadExecState &) = delete;

    // Ensures the thread-local interpreter stack is allocated (called outside
    // signal context before enabling execution on a thread).
    bool EnsureStackAllocated() noexcept;

    // Returns 16-byte aligned top-of-stack for nesting level `depth`.
    uintptr_t StackTopForDepth(uint32_t depth) const noexcept;
    uintptr_t StackBaseForDepth(uint32_t depth) const noexcept;
};

// Access the current thread's pre-allocated execution state.
// `PrepareCurrentThreadExecState()` must be called in normal context before
// any signal pivot can occur on that thread.
ThreadExecState &CurrentThreadExecState() noexcept;
bool PrepareCurrentThreadExecState() noexcept;

} // namespace hm::exec

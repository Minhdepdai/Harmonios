#pragma once

#include <cstddef>
#include <cstdint>
#include <cstring>

// LC_MAIN entry instructions for which Harmonios has an exact native replay.
// Any other prologue must remain uninstrumented rather than being guessed.
constexpr uint32_t HM_ENTRY_PROLOGUE_STP_X29_X30_16 = 0xa9bf7bfdU;
constexpr uint32_t HM_ENTRY_PROLOGUE_STP_X20_X19_32 = 0xa9be4ff4U;

enum HmEntryReplayKind : uint32_t {
    HM_ENTRY_REPLAY_NONE = 0,
    HM_ENTRY_REPLAY_STP_X29_X30_16 = 1,
    HM_ENTRY_REPLAY_STP_X20_X19_32 = 2,
    HM_ENTRY_REPLAY_BRANCH_NEXT = 3,
    HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE = 4,
};

constexpr uint32_t HmEntryReplayKindForInstruction(uint32_t instruction)
{
    return instruction == HM_ENTRY_PROLOGUE_STP_X29_X30_16 ? HM_ENTRY_REPLAY_STP_X29_X30_16 :
        instruction == HM_ENTRY_PROLOGUE_STP_X20_X19_32 ? HM_ENTRY_REPLAY_STP_X20_X19_32 :
        instruction == 0x14000001U ? HM_ENTRY_REPLAY_BRANCH_NEXT :
        (instruction & 0xff8003ffU) == 0xd10003ffU ? HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE :
        HM_ENTRY_REPLAY_NONE;
}

constexpr bool HmEntryPrologueSupported(uint32_t instruction)
{
    return HmEntryReplayKindForInstruction(instruction) != HM_ENTRY_REPLAY_NONE;
}

template <typename RegT>
inline bool HmReplayEntryPrologue(uint32_t kind, RegT &stackPointer,
    RegT *registers, size_t registerCount, uint32_t originalInstruction = 0)
{
    if (!registers || registerCount < 30) return false;
    if (kind == HM_ENTRY_REPLAY_BRANCH_NEXT)
        return originalInstruction == 0x14000001U;
    if (kind == HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE) {
        if (HmEntryReplayKindForInstruction(originalInstruction) != kind) return false;
        const uint64_t immediate = (originalInstruction >> 10) & 0xfff;
        const uint64_t adjustment = immediate << ((originalInstruction & (1U << 22)) ? 12 : 0);
        // SUB (not SUBS) changes only SP. No stack store, GPR or NZCV update.
        stackPointer -= adjustment;
        return true;
    }
    uint64_t saved[2];
    if (kind == HM_ENTRY_REPLAY_STP_X29_X30_16) {
        stackPointer -= 16;
        saved[0] = static_cast<uint64_t>(registers[29]);
        saved[1] = static_cast<uint64_t>(registers[30]);
    } else if (kind == HM_ENTRY_REPLAY_STP_X20_X19_32) {
        stackPointer -= 32;
        saved[0] = static_cast<uint64_t>(registers[20]);
        saved[1] = static_cast<uint64_t>(registers[19]);
    } else {
        return false;
    }
    std::memcpy(reinterpret_cast<void *>(static_cast<uintptr_t>(stackPointer)), saved, sizeof(saved));
    return true;
}

template <typename RegT>
inline bool HmReplayEntryPrologue(uint32_t, RegT &, std::nullptr_t, size_t, uint32_t = 0)
{
    return false;
}

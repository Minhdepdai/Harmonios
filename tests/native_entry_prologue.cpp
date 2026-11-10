#include "entry_prologue.h"

#include <cstdint>
#include <cstdio>

namespace {
bool check(uint32_t kind, size_t adjustment, size_t firstRegister, size_t secondRegister)
{
    uint64_t registers[32] {};
    for (size_t i = 0; i < 32; ++i) registers[i] = 0x1000 + i;
    uint64_t original[32];
    std::memcpy(original, registers, sizeof(original));
    uint64_t stack[64];
    for (size_t i = 0; i < 64; ++i) stack[i] = 0xfeedface;
    uint64_t stackPointer = reinterpret_cast<uint64_t>(stack + 48);
    if (!HmReplayEntryPrologue(kind, stackPointer, registers, 32)) {
        std::fprintf(stderr, "replay rejected\n");
        return false;
    }
    const auto expected = reinterpret_cast<uint64_t>(stack + 48) - adjustment;
    if (stackPointer != expected) {
        std::fprintf(stderr, "sp mismatch actual=%llx expected=%llx\n",
            (unsigned long long)stackPointer, (unsigned long long)expected);
        return false;
    }
    if (stackPointer != reinterpret_cast<uint64_t>(stack + 48 - adjustment / 8)) return false;
    if (stack[48 - adjustment / 8] != original[firstRegister] ||
        stack[48 - adjustment / 8 + 1] != original[secondRegister]) {
        std::fprintf(stderr, "pair mismatch got=%llx,%llx expected=%llx,%llx\n",
            (unsigned long long)stack[48 - adjustment / 8],
            (unsigned long long)stack[48 - adjustment / 8 + 1],
            (unsigned long long)original[firstRegister],
            (unsigned long long)original[secondRegister]);
        return false;
    }
    for (size_t i = 0; i < 32; ++i) {
        if (registers[i] != original[i]) return false;
    }
    // The exact 16-byte pair store must not touch any other stack slot.
    for (size_t i = 0; i < 64; ++i) {
        const auto first = 48 - adjustment / 8;
        if (i != first && i != first + 1 && stack[i] != 0xfeedface) {
            std::fprintf(stderr, "unexpected stack write index=%zu value=%llx\n", i,
                (unsigned long long)stack[i]);
            return false;
        }
    }
    return true;
}
}

int main()
{
    if (!HmEntryPrologueSupported(HM_ENTRY_PROLOGUE_STP_X29_X30_16) ||
        !HmEntryPrologueSupported(HM_ENTRY_PROLOGUE_STP_X20_X19_32) ||
        HmEntryPrologueSupported(0xa9bd7bfdU) ||
        HmEntryReplayKindForInstruction(HM_ENTRY_PROLOGUE_STP_X29_X30_16) != HM_ENTRY_REPLAY_STP_X29_X30_16 ||
        HmEntryReplayKindForInstruction(HM_ENTRY_PROLOGUE_STP_X20_X19_32) != HM_ENTRY_REPLAY_STP_X20_X19_32 ||
        HmEntryReplayKindForInstruction(0xa9bd7bfdU) != HM_ENTRY_REPLAY_NONE ||
        !check(HM_ENTRY_REPLAY_STP_X29_X30_16, 16, 29, 30) ||
        !check(HM_ENTRY_REPLAY_STP_X20_X19_32, 32, 20, 19)) {
        return 1;
    }
    uint64_t registers[32] {};
    for (size_t i = 0; i < 32; ++i) registers[i] = 0xabc000 + i;
    uint64_t stackPointer = 0;
    if (!HmEntryPrologueSupported(HM_ENTRY_BRANCH_NEXT) ||
        HmEntryReplayKindForInstruction(HM_ENTRY_BRANCH_NEXT) != HM_ENTRY_REPLAY_BRANCH_NEXT ||
        !HmReplayEntryPrologue(HM_ENTRY_REPLAY_BRANCH_NEXT, stackPointer, registers, 32) ||
        stackPointer != 0) {
        return 3;
    }
    for (size_t i = 0; i < 32; ++i) {
        if (registers[i] != 0xabc000 + i) return 4;
    }
    if (HmReplayEntryPrologue(HM_ENTRY_REPLAY_NONE, stackPointer, registers, 32) ||
        HmReplayEntryPrologue(HM_ENTRY_REPLAY_STP_X29_X30_16, stackPointer, nullptr, 32) ||
        HmReplayEntryPrologue(HM_ENTRY_REPLAY_STP_X29_X30_16, stackPointer, registers, 29)) {
        return 2;
    }
    std::puts("Entry prologues: exact 16/32-byte replay and rejection boundaries passed");
    return 0;
}

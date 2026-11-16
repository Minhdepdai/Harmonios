#include "entry_prologue.h"

#include <cstdint>
#include <cstdio>
#include <initializer_list>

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
    uint64_t stackPointer = 0;
    if (HmReplayEntryPrologue(HM_ENTRY_REPLAY_NONE, stackPointer, registers, 32) ||
        HmReplayEntryPrologue(HM_ENTRY_REPLAY_STP_X29_X30_16, stackPointer, nullptr, 32) ||
        HmReplayEntryPrologue(HM_ENTRY_REPLAY_STP_X29_X30_16, stackPointer, registers, 29)) {
        return 2;
    }
    uint64_t memory[64];for(auto &word:memory)word=0xfeedface;
    uint64_t unchanged[32];for(size_t i=0;i<32;++i)unchanged[i]=0x100+i;
    for(unsigned shifted=0;shifted<2;++shifted)for(unsigned immediate=0;immediate<4096;++immediate) {
        const uint32_t instruction=0xd10003ffU|(shifted<<22)|(immediate<<10);
        uint64_t regs[32];std::memcpy(regs,unchanged,sizeof(regs));
        const auto original=reinterpret_cast<uint64_t>(memory+48);auto sp=original;
        if(HmEntryReplayKindForInstruction(instruction)!=HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE||
           !HmReplayEntryPrologue(HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE,sp,regs,32,instruction)||
           sp!=original-(uint64_t(immediate)<<(shifted?12:0))||std::memcmp(regs,unchanged,sizeof(regs)))return 3;
        for(auto word:memory)if(word!=0xfeedface)return 4;
    }
    for(uint32_t instruction:{0xd101001fU,0xd10103e0U,0xf10103ffU,0x910103ffU}) {
        auto sp=reinterpret_cast<uint64_t>(memory+48);const auto original=sp;
        if(HmEntryPrologueSupported(instruction)||HmReplayEntryPrologue(HM_ENTRY_REPLAY_SUB_SP_IMMEDIATE,sp,unchanged,32,instruction)||sp!=original)return 5;
    }
    auto branchSp=reinterpret_cast<uint64_t>(memory+48);const auto branchOriginal=branchSp;
    if(HmEntryReplayKindForInstruction(0x14000001)!=HM_ENTRY_REPLAY_BRANCH_NEXT||
       !HmReplayEntryPrologue(HM_ENTRY_REPLAY_BRANCH_NEXT,branchSp,unchanged,32,0x14000001)||branchSp!=branchOriginal||
       HmReplayEntryPrologue(HM_ENTRY_REPLAY_BRANCH_NEXT,branchSp,unchanged,32,0x14000002))return 6;
    std::puts("Entry prologues: exact 16/32-byte replay and rejection boundaries passed");
    return 0;
}

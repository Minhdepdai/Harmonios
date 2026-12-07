#pragma once

#include "../../scene.h"
#include "../../session_state.h"
#include "../../internal.h"
#include "../../../guest_registry.h"

#include <cstdint>
#include <string>

namespace hm::probe::kits {

struct GuestBlockLiteral {
    void *isa;
    int32_t flags;
    int32_t reserved;
    void *invoke;
    void *descriptor;
};

std::string GuestStringToUtf8(const GuestSceneCalls &calls, void *nsStr);
void *Utf8ToGuestString(const GuestSceneCalls &calls, const char *str);
void *CreateGuestNSError(const GuestSceneCalls &calls, const char *domain, int64_t code);
void *CreateGuestEmptyArray(const GuestSceneCalls &calls);

void *SwizzleInstanceMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *newImp);
void *SwizzleClassMethod(GuestSceneCalls &calls, void *cls, const char *selName, void *newImp);

void InvokeVoidBlock(void *block);
void InvokeBlockVoidPtr(void *block, void *arg1);
void InvokeBlockTwoPtrs(void *block, void *arg1, void *arg2);
void InvokeBlockBoolPtr(void *block, bool arg1, void *arg2);
void InvokeBlockInt64Ptr(void *block, int64_t arg1, void *arg2);
void InvokeBlockInt64(void *block, int64_t arg1);
void InvokeBlockThreePtrs(void *block, void *arg1, void *arg2, void *arg3);

void CallNSObjectDealloc(void *self);
void HookNoopVoid(void *, void *);
void HookNoopArg(void *, void *, void *);
bool HookReturnFalse(void *, void *);

} // namespace hm::probe::kits
